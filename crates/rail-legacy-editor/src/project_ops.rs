//! Project tools: several scenes open as tabs, project settings
//! (`project.rail`), and Run / Export buttons that call cargo / `rail` in the
//! background and stream their output to the console.

use crate::{Editor, Snapshot};
use rail_assets::{parse_ron, to_ron, Value};
use rail_math::Vec3;
use rail_scene::SceneDoc;
use rail_ui::widgets::{Rect, THEME_DIM, THEME_TEXT};
use rail_ui::Canvas;
use std::io::{BufRead, BufReader};
use std::path::PathBuf;
use std::process::{Command, Stdio};
use std::sync::{Arc, Mutex};

/// A scene open in a background tab.
pub struct Parked {
    pub path: PathBuf,
    pub name: String,
    snap: Snapshot,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    dirty: bool,
    cam: (f32, f32, f32, Vec3),
}

/// Editable `project.rail` settings.
#[derive(Clone, Debug, PartialEq)]
pub struct ProjectSettings {
    pub name: String,
    pub main_scene: String,
    pub window: (f32, f32),
    pub clear_color: u32,
    pub fog: (f32, f32),
}

impl ProjectSettings {
    pub fn from_value(v: &Value) -> Option<Self> {
        if v.name() != Some("Project") {
            return None;
        }
        let w = v.get("window").and_then(|w| w.floats::<2>()).unwrap_or([1920.0, 1080.0]);
        let f = v.get("fog").and_then(|w| w.floats::<2>()).unwrap_or([40.0, 90.0]);
        Some(Self {
            name: v.get("name").and_then(|s| s.as_str()).unwrap_or("Rail project").into(),
            main_scene: v.get("main_scene").and_then(|s| s.as_str()).unwrap_or("scenes/main.rscn").into(),
            window: (w[0], w[1]),
            clear_color: v.get("clear_color").and_then(|c| c.as_u32()).unwrap_or(0x202830),
            fog: (f[0], f[1]),
        })
    }

    pub fn to_ron(&self) -> String {
        let v = Value::st(
            "Project",
            vec![
                ("name", Value::str(&self.name)),
                ("main_scene", Value::str(&self.main_scene)),
                ("window", Value::tup(&[self.window.0.round(), self.window.1.round()])),
                ("clear_color", Value::num(self.clear_color)),
                ("fog", Value::tup(&[self.fog.0, self.fog.1])),
            ],
        );
        format!("// Rail project settings (saved by the editor).\n{}", to_ron(&v))
    }
}

/// Output of a background command, read by the editor each frame.
pub type Output = Arc<Mutex<Vec<String>>>;

/// Run `program args` in `dir`, streaming stdout + stderr lines into `out`.
pub fn spawn(program: &str, args: &[&str], dir: PathBuf, out: Output) -> Result<(), String> {
    let mut child = Command::new(program).args(args).current_dir(&dir).stdout(Stdio::piped()).stderr(Stdio::piped()).spawn().map_err(|e| format!("cannot start {program}: {e}"))?;
    let pipe = |r: Box<dyn std::io::Read + Send>, out: Output| {
        std::thread::spawn(move || {
            for line in BufReader::new(r).lines().map_while(Result::ok) {
                if let Ok(mut o) = out.lock() {
                    o.push(line);
                }
            }
        })
    };
    let a = child.stdout.take().map(|s| pipe(Box::new(s), out.clone()));
    let b = child.stderr.take().map(|s| pipe(Box::new(s), out.clone()));
    let label = format!("{program} {}", args.join(" "));
    std::thread::spawn(move || {
        let status = child.wait();
        if let Some(t) = a {
            let _ = t.join();
        }
        if let Some(t) = b {
            let _ = t.join();
        }
        if let Ok(mut o) = out.lock() {
            o.push(match status {
                Ok(s) if s.success() => format!("{label}: done"),
                Ok(s) => format!("ERROR {label}: exit {s}"),
                Err(e) => format!("ERROR {label}: {e}"),
            });
        }
    });
    Ok(())
}

impl Editor {
    pub(crate) fn load_project_settings(&mut self) {
        let p = self.base.join("project.rail");
        self.project = std::fs::read_to_string(&p).ok().and_then(|s| parse_ron(&s).ok()).and_then(|v| ProjectSettings::from_value(&v));
    }

    pub fn save_project_settings(&mut self) -> Result<(), String> {
        let s = self.project.as_ref().ok_or("no project.rail in this folder")?;
        let p = self.base.join("project.rail");
        std::fs::write(&p, s.to_ron()).map_err(|e| format!("{}: {e}", p.display()))?;
        self.console.push("saved project.rail".into());
        Ok(())
    }

    fn park_current(&mut self) -> Parked {
        Parked {
            path: self.path.clone(),
            name: self.name.clone(),
            snap: self.snapshot(),
            undo: std::mem::take(&mut self.undo),
            redo: std::mem::take(&mut self.redo),
            dirty: self.dirty,
            cam: self.cam,
        }
    }

    fn unpark(&mut self, p: Parked) {
        self.path = p.path;
        self.name = p.name;
        self.restore(&p.snap);
        self.undo = p.undo;
        self.redo = p.redo;
        self.dirty = p.dirty;
        self.cam = p.cam;
        self.paint_node = None;
        self.code = None;
    }

    /// Open a scene in a new tab (or switch to it if it is open).
    pub fn open_scene(&mut self, rel: &str) -> Result<(), String> {
        if self.play != crate::PlayState::Edit {
            return Err("stop the game first".into());
        }
        let path = self.base.join(rel);
        let same = |a: &PathBuf| a.canonicalize().ok() == path.canonicalize().ok();
        if same(&self.path) {
            return Ok(());
        }
        if let Some(i) = self.tabs.iter().position(|t| same(&t.path)) {
            self.switch_tab(i);
            return Ok(());
        }
        let doc = SceneDoc::load(&path.to_string_lossy(), &mut self.lib.bind(&mut self.meshes))?;
        let parked = self.park_current();
        self.tabs.push(parked);
        self.path = path;
        self.name = doc.name.clone();
        self.restore(&Snapshot { prefab: doc.prefab.clone(), data: doc.data.clone(), selected: None });
        self.undo.clear();
        self.redo.clear();
        self.dirty = false;
        self.cam = (0.7, -0.45, 16.0, Vec3::ZERO);
        self.console.push(format!("opened {rel}"));
        Ok(())
    }

    /// Bring background tab `i` to the front.
    pub fn switch_tab(&mut self, i: usize) {
        if i >= self.tabs.len() || self.play != crate::PlayState::Edit {
            return;
        }
        let cur = self.park_current();
        let next = std::mem::replace(&mut self.tabs[i], cur);
        self.unpark(next);
    }

    /// Close the current tab (asks for a second click when unsaved).
    pub fn close_tab(&mut self) -> bool {
        if self.tabs.is_empty() || self.play != crate::PlayState::Edit {
            return false;
        }
        if self.dirty && !self.close_armed {
            self.close_armed = true;
            self.console.push("unsaved changes: click x again to discard".into());
            return false;
        }
        self.close_armed = false;
        let next = self.tabs.remove(0);
        self.unpark(next);
        true
    }

    /// Scene tabs above the viewport (shown when more than one is open).
    pub(crate) fn tab_bar(&mut self, c: &mut Canvas) {
        if self.tabs.is_empty() {
            return;
        }
        let vp = self.lay.viewport;
        c.fill_rect(vp.x, vp.y, vp.w, 10, 0x22262c);
        let mut x = vp.x + 2;
        let cur = format!("{}{}", self.name, if self.dirty { "*" } else { "" });
        let w = Canvas::text_width(&cur, 1) + 8;
        self.ui.button(c, 8000, Rect::new(x, vp.y + 1, w, 8), &cur, true);
        x += w + 2;
        if self.ui.button(c, 8001, Rect::new(x, vp.y + 1, 8, 8), "X", false) {
            self.close_tab();
        }
        x += 12;
        let mut switch = None;
        for (i, t) in self.tabs.iter().enumerate() {
            let label = format!("{}{}", t.name, if t.dirty { "*" } else { "" });
            let w = Canvas::text_width(&label, 1) + 8;
            if x + w > vp.x + vp.w {
                break;
            }
            if self.ui.button(c, 8010 + i as u32, Rect::new(x, vp.y + 1, w, 8), &label, false) {
                switch = Some(i);
            }
            x += w + 2;
        }
        if let Some(i) = switch {
            self.switch_tab(i);
        }
    }

    /// Run the project (`cargo run --release`) or export it (`rail export`).
    pub fn run_tool(&mut self, export: bool) {
        if !self.base.join("Cargo.toml").is_file() {
            self.console.push("ERROR not a project folder (no Cargo.toml); create one with `rail new`".into());
            return;
        }
        let out = self.tool_out.clone();
        let r = if export { spawn("rail", &["export"], self.base.clone(), out) } else { spawn("cargo", &["run", "--release"], self.base.clone(), out) };
        match r {
            Ok(()) => self.console.push(if export { "export started (rail export)..." } else { "running (cargo run --release)..." }.into()),
            Err(e) => self.console.push(format!("ERROR {e}{}", if export { " - install it with: cargo install --path crates/rail-cli" } else { "" })),
        }
    }

    /// Move background command output into the console.
    pub(crate) fn drain_tool_output(&mut self) {
        if let Ok(mut o) = self.tool_out.try_lock() {
            self.console.append(&mut o);
        }
        if self.console.len() > 500 {
            let extra = self.console.len() - 500;
            self.console.drain(..extra);
        }
    }

    /// PROJECT tab: scenes, settings, run / export.
    pub(crate) fn project_tab(&mut self, c: &mut Canvas) {
        let b = self.lay.bottom;
        let col1 = b.x + 3;
        let mut y = b.y + 11;
        // Scenes in the project: click to open in a tab.
        c.text(col1, y, 1, THEME_DIM, "SCENES (CLICK = OPEN TAB)");
        y += 8;
        let scenes: Vec<String> = self.files.iter().filter(|f| f.ends_with(".rscn")).take(6).cloned().collect();
        let mut open = None;
        for (i, f) in scenes.iter().enumerate() {
            let s: String = f.chars().take(38).collect();
            if self.ui.row(c, 8100 + i as u32, Rect::new(col1, y, 160, 8), 0, &s, false) {
                open = Some(f.clone());
            }
            y += 8;
        }
        if let Some(f) = open {
            if let Err(e) = self.open_scene(&f) {
                self.console.push(format!("ERROR {e}"));
            }
        }
        // Settings.
        let x2 = b.x + 172;
        let fw = (b.w - 176).clamp(60, 220);
        let mut y = b.y + 11;
        let Some(mut p) = self.project.clone() else {
            c.text(x2, y, 1, THEME_DIM, "NO PROJECT.RAIL HERE (CREATE ONE WITH RAIL NEW)");
            return;
        };
        let before = p.clone();
        let label = |c: &mut Canvas, y: i32, l: &str| c.text(x2, y + 1, 1, THEME_DIM, l);
        label(c, y, "NAME");
        if let Some(t) = self.ui.text_field(c, 8200, Rect::new(x2 + 44, y, fw - 44, 8), &p.name) {
            p.name = t;
        }
        y += 9;
        label(c, y, "MAIN");
        if let Some(t) = self.ui.text_field(c, 8201, Rect::new(x2 + 44, y, fw - 44, 8), &p.main_scene) {
            p.main_scene = t;
        }
        y += 9;
        let half = (fw - 4) / 2;
        let mut w = p.window.0;
        let mut h = p.window.1;
        self.ui.drag_f32(c, 8202, Rect::new(x2, y, half, 8), "WIN W", &mut w, 8.0);
        self.ui.drag_f32(c, 8203, Rect::new(x2 + half + 4, y, half, 8), "H", &mut h, 8.0);
        p.window = (w.clamp(320.0, 7680.0), h.clamp(180.0, 4320.0));
        y += 9;
        let mut f0 = p.fog.0;
        let mut f1 = p.fog.1;
        self.ui.drag_f32(c, 8204, Rect::new(x2, y, half, 8), "FOG", &mut f0, 0.5);
        self.ui.drag_f32(c, 8205, Rect::new(x2 + half + 4, y, half, 8), "TO", &mut f1, 0.5);
        p.fog = (f0.max(0.0), f1.max(f0 + 1.0));
        y += 9;
        label(c, y, "CLEAR");
        if let Some(t) = self.ui.text_field(c, 8206, Rect::new(x2 + 44, y, 60, 8), &format!("{:06X}", p.clear_color)) {
            if let Ok(v) = u32::from_str_radix(t.trim().trim_start_matches('#').trim_start_matches("0x"), 16) {
                p.clear_color = v & 0xffffff;
            }
        }
        c.fill_rect(x2 + 108, y, 8, 8, p.clear_color);
        if p != before {
            self.project = Some(p);
            self.project_dirty = true;
        }
        // Buttons.
        let bx = (x2 + fw + 6).min(b.x + b.w - 64);
        let by = b.y + 11;
        let save_label = if self.project_dirty { "SAVE PROJECT*" } else { "SAVE PROJECT" };
        if self.ui.button(c, 8300, Rect::new(bx, by, 60, 9), save_label, false) {
            match self.save_project_settings() {
                Ok(()) => self.project_dirty = false,
                Err(e) => self.console.push(format!("ERROR {e}")),
            }
        }
        if self.ui.button(c, 8301, Rect::new(bx, by + 11, 60, 9), "RUN GAME", false) {
            self.run_tool(false);
        }
        if self.ui.button(c, 8302, Rect::new(bx, by + 22, 60, 9), "EXPORT", false) {
            self.run_tool(true);
        }
        let _ = THEME_TEXT;
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_round_trip_and_spawn_output() {
        let v = parse_ron("Project(name: \"g\", main_scene: \"scenes/main.rscn\", window: (1920, 1080), clear_color: 0x202830, fog: (40, 90))").unwrap();
        let s = ProjectSettings::from_value(&v).unwrap();
        assert_eq!(s.window, (1920.0, 1080.0));
        let back = ProjectSettings::from_value(&parse_ron(&s.to_ron()).unwrap()).unwrap();
        assert_eq!(back, s);
        // Background command output arrives line by line, then a status line.
        let out: Output = Arc::new(Mutex::new(Vec::new()));
        let (prog, args): (&str, Vec<&str>) = if cfg!(windows) { ("cmd", vec!["/C", "echo hello"]) } else { ("sh", vec!["-c", "echo hello"]) };
        spawn(prog, &args, std::env::temp_dir(), out.clone()).unwrap();
        let t0 = std::time::Instant::now();
        loop {
            let o = out.lock().unwrap().clone();
            if o.iter().any(|l| l.ends_with("done")) {
                assert!(o.iter().any(|l| l.trim() == "hello"), "{o:?}");
                break;
            }
            assert!(t0.elapsed().as_secs() < 10, "timeout: {o:?}");
            std::thread::sleep(std::time::Duration::from_millis(10));
        }
        assert!(spawn("definitely-not-a-program-rail", &[], std::env::temp_dir(), out).is_err());
    }
}
