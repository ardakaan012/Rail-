//! Editor tools: command palette (Ctrl+Shift+P), quick open (Ctrl+P),
//! search in all scripts (Ctrl+Shift+F), the documentation browser (F1),
//! undo history, profiler graphs from the running game, autosave with crash
//! recovery, and importing files dropped from the operating system.

use crate::app::{EditorApp, Tool, Workspace};
use crate::dialogs::Then;
use crate::{icons, theme};
use eframe::egui::{self, Key, Modifiers, RichText};
use rail_editor_model::SceneTemplate;
use std::time::{Duration, Instant};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Cmd {
    Save,
    SaveAs,
    NewScene,
    OpenScene,
    Undo,
    Redo,
    Play,
    Pause,
    Stop,
    AddNode,
    Duplicate,
    Delete,
    Focus,
    QuickOpen,
    SearchScripts,
    Docs,
    GettingStarted,
    EditorSettings,
    ProjectSettings,
    History,
    Ws2D,
    Ws3D,
    WsScript,
    ToolSelect,
    ToolMove,
    ToolRotate,
    ToolScale,
    ToggleSnap,
    ProjectList,
    Quit,
}

pub const COMMANDS: &[(Cmd, &str, &str)] = &[
    (Cmd::Save, "Save Scene", "Ctrl+S"),
    (Cmd::SaveAs, "Save Scene As…", "Ctrl+Shift+S"),
    (Cmd::NewScene, "New Scene", "Ctrl+N"),
    (Cmd::OpenScene, "Open Scene…", "Ctrl+O"),
    (Cmd::Undo, "Undo", "Ctrl+Z"),
    (Cmd::Redo, "Redo", "Ctrl+Y"),
    (Cmd::Play, "Run Project", "F5"),
    (Cmd::Pause, "Pause / Resume Game", "F7"),
    (Cmd::Stop, "Stop Game", "F8"),
    (Cmd::AddNode, "Add Child Node…", "Ctrl+A"),
    (Cmd::Duplicate, "Duplicate Selected Node", "Ctrl+D"),
    (Cmd::Delete, "Delete Selected Node", "Delete"),
    (Cmd::Focus, "Focus Selection in Viewport", "F"),
    (Cmd::QuickOpen, "Quick Open File…", "Ctrl+P"),
    (Cmd::SearchScripts, "Search in Scripts…", "Ctrl+Shift+F"),
    (Cmd::Docs, "Documentation", "F1"),
    (Cmd::GettingStarted, "Getting Started Guide", ""),
    (Cmd::EditorSettings, "Editor Settings (Theme, UI Scale)…", ""),
    (Cmd::ProjectSettings, "Project Settings…", ""),
    (Cmd::History, "Show Undo History", ""),
    (Cmd::Ws2D, "Switch to 2D", "Ctrl+F1"),
    (Cmd::Ws3D, "Switch to 3D", "Ctrl+F2"),
    (Cmd::WsScript, "Switch to Script", "Ctrl+F3"),
    (Cmd::ToolSelect, "Select Tool", "Q"),
    (Cmd::ToolMove, "Move Tool", "W"),
    (Cmd::ToolRotate, "Rotate Tool", "E"),
    (Cmd::ToolScale, "Scale Tool", "R"),
    (Cmd::ToggleSnap, "Toggle Snapping", ""),
    (Cmd::ProjectList, "Quit to Project List", ""),
    (Cmd::Quit, "Quit", "Ctrl+Q"),
];

/// Simple fuzzy match: every letter of `q` appears in order. Lower score
/// is better (earlier and more compact matches).
pub fn fuzzy(text: &str, q: &str) -> Option<usize> {
    let t = text.to_lowercase();
    let q = q.to_lowercase();
    if q.trim().is_empty() {
        return Some(0);
    }
    if let Some(i) = t.find(&q) {
        return Some(i);
    }
    let mut pos = 0;
    let mut first = None;
    for c in q.chars().filter(|c| !c.is_whitespace()) {
        let i = t[pos..].find(c)? + pos;
        first.get_or_insert(i);
        pos = i + c.len_utf8();
    }
    Some(100 + pos - first.unwrap_or(0))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Finder {
    Commands,
    Files,
    Search,
}

/// One frame of the running game's statistics.
#[derive(Clone, Copy, Debug, Default)]
pub struct Stat {
    pub frame_ms: f32,
    pub draws: u32,
    /// Objects skipped because they were outside the view.
    pub culled: u32,
    pub nodes: u32,
}

pub struct ToolsState {
    pub finder: Option<Finder>,
    pub query: String,
    pub selected: usize,
    focus: bool,
    /// Search in scripts: (file, line, text).
    pub results: Vec<(String, usize, String)>,
    searched: String,
    pub docs_open: bool,
    pub docs_query: String,
    pub docs_pick: Option<usize>,
    pub stats: Vec<Stat>,
    last_autosave: Instant,
    /// An autosave newer than the scene file was found when opening.
    pub recovery: Option<std::path::PathBuf>,
}

impl Default for ToolsState {
    fn default() -> Self {
        ToolsState { finder: None, query: String::new(), selected: 0, focus: false, results: Vec::new(), searched: String::new(), docs_open: false, docs_query: String::new(), docs_pick: None, stats: Vec::new(), last_autosave: Instant::now(), recovery: None }
    }
}

pub const AUTOSAVE_DIR: &str = ".rail_autosave";
const AUTOSAVE_EVERY: Duration = Duration::from_secs(60);

pub fn run(app: &mut EditorApp, cmd: Cmd) {
    match cmd {
        Cmd::Save => app.save(),
        Cmd::SaveAs => app.dialog = Some(crate::dialogs::Dialog::save_as(app, Then::Nothing)),
        Cmd::NewScene => app.request(Then::NewScene(SceneTemplate::ThreeD)),
        Cmd::OpenScene => app.dialog = Some(crate::dialogs::Dialog::open_scene(app)),
        Cmd::Undo => app.undo(),
        Cmd::Redo => app.redo(),
        Cmd::Play => app.play(),
        Cmd::Pause => app.toggle_pause(),
        Cmd::Stop => app.stop(),
        Cmd::AddNode => app.open_add_dialog(),
        Cmd::Duplicate => app.duplicate_selected(),
        Cmd::Delete => app.delete_selected(),
        Cmd::Focus => {
            if let Some(sel) = app.scene.selected {
                let scene = &app.scene;
                app.view3d.focus(scene, sel);
            }
        }
        Cmd::QuickOpen => open_finder(app, Finder::Files),
        Cmd::SearchScripts => open_finder(app, Finder::Search),
        Cmd::Docs => app.tools.docs_open = true,
        Cmd::GettingStarted => app.help_open = true,
        Cmd::EditorSettings => app.settings_open = true,
        Cmd::ProjectSettings => {
            if let Some(info) = app.project.clone() {
                app.dialog = Some(crate::dialogs::Dialog::ProjectSettings { info, scenes: rail_editor_model::files::scenes(&app.scene.base) });
            }
        }
        Cmd::History => app.bottom_tab = crate::app::BottomTab::History,
        Cmd::Ws2D => app.workspace = Workspace::TwoD,
        Cmd::Ws3D => app.workspace = Workspace::ThreeD,
        Cmd::WsScript => app.workspace = Workspace::Script,
        Cmd::ToolSelect => app.tool = Tool::Select,
        Cmd::ToolMove => app.tool = Tool::Move,
        Cmd::ToolRotate => app.tool = Tool::Rotate,
        Cmd::ToolScale => app.tool = Tool::Scale,
        Cmd::ToggleSnap => app.snap = !app.snap,
        Cmd::ProjectList => app.request(Then::ProjectList),
        Cmd::Quit => app.request(Then::Quit),
    }
}

pub fn open_finder(app: &mut EditorApp, f: Finder) {
    app.tools.finder = Some(f);
    app.tools.query.clear();
    app.tools.selected = 0;
    app.tools.focus = true;
    app.tools.results.clear();
    app.tools.searched.clear();
}

/// Shortcuts for the tools (called every frame).
pub fn shortcuts(app: &mut EditorApp, ctx: &egui::Context) {
    let pressed = |m: Modifiers, k: Key| ctx.input_mut(|i| i.consume_key(m, k));
    if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::P) {
        open_finder(app, Finder::Commands);
    } else if pressed(Modifiers::COMMAND | Modifiers::SHIFT, Key::F) {
        open_finder(app, Finder::Search);
    } else if pressed(Modifiers::COMMAND, Key::P) {
        open_finder(app, Finder::Files);
    }
}

/// The command palette / quick open / search window.
pub fn finder_window(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(kind) = app.tools.finder else { return };
    let (title, hint) = match kind {
        Finder::Commands => (format!("{}  Command Palette", icons::COMMAND), "Type to find a command"),
        Finder::Files => (format!("{}  Quick Open", icons::OPEN), "Type part of a file name"),
        Finder::Search => (format!("{}  Search in Scripts", icons::SEARCH), "Text to find in every .rail file"),
    };
    // Items: (label, detail, action index).
    let q = app.tools.query.clone();
    let items: Vec<(String, String, usize)> = match kind {
        Finder::Commands => {
            let mut v: Vec<(usize, usize)> = COMMANDS.iter().enumerate().filter_map(|(i, c)| fuzzy(c.1, &q).map(|s| (s, i))).collect();
            v.sort();
            v.into_iter().map(|(_, i)| (COMMANDS[i].1.to_string(), COMMANDS[i].2.to_string(), i)).collect()
        }
        Finder::Files => {
            let mut v: Vec<(usize, usize)> = app.files.iter().enumerate().filter(|(_, f)| !f.is_dir()).filter_map(|(i, f)| fuzzy(&f.rel, &q).map(|s| (s, i))).collect();
            v.sort();
            v.into_iter().take(40).map(|(_, i)| (app.files[i].rel.clone(), format!("{:?}", app.files[i].kind), i)).collect()
        }
        Finder::Search => {
            if q.len() >= 2 && q != app.tools.searched {
                app.tools.results.clear();
                for f in app.files.iter().filter(|f| f.rel.ends_with(".rail") && !f.is_dir()) {
                    if let Ok(text) = std::fs::read_to_string(app.scene.base.join(&f.rel)) {
                        for (n, line) in text.lines().enumerate() {
                            if line.to_lowercase().contains(&q.to_lowercase()) {
                                app.tools.results.push((f.rel.clone(), n + 1, line.trim().to_string()));
                            }
                        }
                    }
                }
                app.tools.searched = q.clone();
            }
            app.tools.results.iter().enumerate().take(200).map(|(i, (f, n, l))| (format!("{f}:{n}"), l.clone(), i)).collect()
        }
    };
    let n = items.len();
    let (up, down, enter, esc) = ctx.input_mut(|i| (i.consume_key(Modifiers::NONE, Key::ArrowUp), i.consume_key(Modifiers::NONE, Key::ArrowDown), i.key_pressed(Key::Enter), i.key_pressed(Key::Escape)));
    if n > 0 {
        if up {
            app.tools.selected = (app.tools.selected + n - 1) % n;
        }
        if down {
            app.tools.selected = (app.tools.selected + 1) % n;
        }
    }
    app.tools.selected = app.tools.selected.min(n.saturating_sub(1));
    let mut chosen: Option<usize> = None;
    let mut open = true;
    egui::Window::new(title).id(egui::Id::new("finder")).open(&mut open).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_TOP, egui::vec2(0.0, 60.0)).default_width(520.0).show(ctx, |ui| {
        let r = ui.add(egui::TextEdit::singleline(&mut app.tools.query).hint_text(hint).desired_width(500.0));
        if app.tools.focus {
            r.request_focus();
            app.tools.focus = false;
        }
        if r.changed() {
            app.tools.selected = 0;
        }
        egui::ScrollArea::vertical().max_height(360.0).show(ui, |ui| {
            if n == 0 {
                ui.label(RichText::new(if kind == Finder::Search && q.len() < 2 { "Type at least 2 letters." } else { "Nothing found." }).color(theme::text_dim()));
            }
            for (i, (label, detail, _)) in items.iter().enumerate() {
                let r = ui.horizontal(|ui| {
                    let r = ui.selectable_label(i == app.tools.selected, RichText::new(label).monospace());
                    ui.label(RichText::new(detail).color(theme::text_dim()));
                    r
                });
                if r.inner.clicked() {
                    chosen = Some(i);
                }
                if i == app.tools.selected && (up || down) {
                    r.inner.scroll_to_me(None);
                }
            }
        });
        ui.label(RichText::new("↑ ↓ choose · Enter run · Esc close").small().color(theme::text_dim()));
    });
    if enter && n > 0 {
        chosen = Some(app.tools.selected);
    }
    if esc || !open {
        app.tools.finder = None;
    }
    if let Some(i) = chosen {
        app.tools.finder = None;
        let idx = items[i].2;
        match kind {
            Finder::Commands => run(app, COMMANDS[idx].0),
            Finder::Files => {
                let e = app.files[idx].clone();
                app.open_file(&e);
            }
            Finder::Search => {
                let (file, line, _) = app.tools.results[idx].clone();
                app.open_script(&file);
                if let Some(s) = app.scripts.iter_mut().find(|s| s.rel == file) {
                    s.jump = Some((line, 1));
                }
            }
        }
    }
}

/// Documentation browser (F1): engine API, keywords and node types.
pub fn docs_window(app: &mut EditorApp, ctx: &egui::Context) {
    if !app.tools.docs_open {
        return;
    }
    let mut open = true;
    egui::Window::new(format!("{}  Documentation", icons::HELP)).open(&mut open).default_size([680.0, 460.0]).show(ctx, |ui| {
        ui.horizontal(|ui| {
            ui.label(icons::SEARCH);
            ui.add(egui::TextEdit::singleline(&mut app.tools.docs_query).hint_text("Search the documentation").desired_width(260.0));
            if ui.button(format!("{}  Getting Started", icons::HELP)).on_hover_text("The step-by-step guide for your first scene.").clicked() {
                app.help_open = true;
            }
        });
        ui.separator();
        let q = app.tools.docs_query.to_lowercase();
        let mut entries: Vec<(String, String)> = rail_editor_model::code::DOCS.iter().map(|(n, d)| (n.to_string(), d.to_string())).collect();
        for t in rail_editor_model::ADD_NODE_TYPES {
            entries.push((t.type_name.to_string(), format!("Node type. {}", t.description)));
        }
        let shown: Vec<&(String, String)> = entries.iter().filter(|(n, d)| q.is_empty() || n.to_lowercase().contains(&q) || d.to_lowercase().contains(&q)).collect();
        ui.columns(2, |cols| {
            egui::ScrollArea::vertical().id_salt("docs_list").max_height(380.0).show(&mut cols[0], |ui| {
                for (i, (n, _)) in shown.iter().enumerate() {
                    if ui.selectable_label(app.tools.docs_pick == Some(i), RichText::new(n).monospace()).clicked() {
                        app.tools.docs_pick = Some(i);
                    }
                }
            });
            let pick = app.tools.docs_pick.and_then(|i| shown.get(i)).or(shown.first());
            match pick {
                Some((n, d)) => {
                    cols[1].label(RichText::new(n).family(theme::bold()).size(18.0).color(theme::accent()));
                    cols[1].label(d);
                    cols[1].add_space(8.0);
                    cols[1].label(RichText::new("The full language guide is in docs/RAIL_SCRIPT_V2.md in the engine folder.").color(theme::text_dim()));
                }
                None => {
                    cols[1].label(RichText::new("Nothing matches the search.").color(theme::text_dim()));
                }
            }
        });
    });
    if !open {
        app.tools.docs_open = false;
    }
}

/// Undo History tab: click a step to go back (or forward) to it.
pub fn history_panel(app: &mut EditorApp, ui: &mut egui::Ui) {
    let (undo, redo) = app.scene.history();
    let undo: Vec<String> = undo.iter().map(|s| s.to_string()).collect();
    let redo: Vec<String> = redo.iter().map(|s| s.to_string()).collect();
    let mut jump = None;
    egui::ScrollArea::vertical().auto_shrink([false, false]).stick_to_bottom(true).show(ui, |ui| {
        if ui.selectable_label(undo.is_empty(), "◆  Scene opened").on_hover_text("Go back to how the scene was when it was opened (or as far as the history goes).").clicked() {
            jump = Some(0);
        }
        for (i, l) in undo.iter().enumerate() {
            let current = i + 1 == undo.len();
            if ui.selectable_label(current, format!("{}  {l}", if current { "▶" } else { "•" })).on_hover_text("Click to go back to right after this step.").clicked() {
                jump = Some(i + 1);
            }
        }
        for (i, l) in redo.iter().enumerate() {
            if ui.add(egui::Button::new(RichText::new(format!("○  {l}")).color(theme::text_dim())).frame(false)).on_hover_text("Undone. Click to redo up to this step.").clicked() {
                jump = Some(undo.len() + i + 1);
            }
        }
    });
    if let Some(n) = jump {
        app.scene.jump_to_history(n);
        app.log(format!("History: went to step {n}."));
    }
}

/// A STATS line from the game: `STATS frame_ms draws tris nodes`.
pub fn parse_stats(line: &str) -> Option<Stat> {
    let mut p = line.strip_prefix("STATS ")?.split_whitespace();
    Some(Stat { frame_ms: p.next()?.parse().ok()?, draws: p.next()?.parse().ok()?, culled: p.next()?.parse().ok()?, nodes: p.next()?.parse().ok()? })
}

/// Profiler tab: frame time graph and counters from the running game.
pub fn profiler_panel(app: &mut EditorApp, ui: &mut egui::Ui) {
    let stats = &app.tools.stats;
    let Some(last) = stats.last() else {
        crate::panels::hint(ui, "Start the game with Play (F5): its frame time, draw calls and node count appear here.");
        return;
    };
    let avg = stats.iter().map(|s| s.frame_ms).sum::<f32>() / stats.len() as f32;
    let worst = stats.iter().map(|s| s.frame_ms).fold(0.0f32, f32::max);
    ui.horizontal(|ui| {
        ui.label(RichText::new(format!("Frame {:.2} ms", last.frame_ms)).family(theme::bold()));
        ui.label(RichText::new(format!("({:.0} FPS)  ·  average {avg:.2} ms  ·  worst {worst:.2} ms", 1000.0 / last.frame_ms.max(0.001))).color(theme::text_dim()));
        ui.separator();
        ui.label(format!("Draw calls {}  ·  Culled (off screen) {}  ·  Nodes {}", last.draws, last.culled, last.nodes));
    });
    let (rect, _) = ui.allocate_exact_size(egui::vec2(ui.available_width(), ui.available_height().clamp(50.0, 160.0)), egui::Sense::hover());
    let p = ui.painter_at(rect);
    p.rect_filled(rect, 4.0, theme::field());
    let max = worst.max(16.7) * 1.1;
    // The 60 FPS budget line.
    let y60 = rect.bottom() - rect.height() * (16.7 / max);
    p.line_segment([egui::pos2(rect.left(), y60), egui::pos2(rect.right(), y60)], egui::Stroke::new(1.0_f32, theme::warning()));
    p.text(egui::pos2(rect.left() + 4.0, y60 - 2.0), egui::Align2::LEFT_BOTTOM, "16.7 ms (60 FPS)", egui::FontId::proportional(11.0), theme::warning());
    let pts: Vec<egui::Pos2> = stats.iter().enumerate().map(|(i, s)| egui::pos2(rect.left() + rect.width() * i as f32 / (stats.len().max(2) - 1) as f32, rect.bottom() - rect.height() * (s.frame_ms / max))).collect();
    p.add(egui::Shape::line(pts, egui::Stroke::new(1.5_f32, theme::accent())));
}

/// Save a copy of the scene every minute while it has unsaved changes, and
/// offer to restore it after a crash.
pub fn autosave(app: &mut EditorApp) {
    if app.tools.last_autosave.elapsed() < AUTOSAVE_EVERY {
        return;
    }
    app.tools.last_autosave = Instant::now();
    if !app.scene.dirty || app.project.is_none() {
        return;
    }
    let Some(rel) = app.scene.rel_path() else { return };
    let path = app.scene.base.join(AUTOSAVE_DIR).join(&rel);
    if let Some(dir) = path.parent() {
        let _ = std::fs::create_dir_all(dir);
    }
    let text = app.scene.to_ron();
    if let Err(e) = std::fs::write(&path, text) {
        app.log(format!("WARNING: autosave failed: {e}"));
    }
}

/// After opening a scene: is there an autosave newer than it?
pub fn check_recovery(app: &mut EditorApp) {
    app.tools.recovery = None;
    let Some(rel) = app.scene.rel_path() else { return };
    let auto = app.scene.base.join(AUTOSAVE_DIR).join(&rel);
    let scene = app.scene.base.join(&rel);
    let modified = |p: &std::path::Path| std::fs::metadata(p).and_then(|m| m.modified()).ok();
    if let (Some(a), Some(s)) = (modified(&auto), modified(&scene)) {
        if a > s {
            app.tools.recovery = Some(auto);
        }
    }
}

/// The "restore autosave?" banner window.
pub fn recovery_window(app: &mut EditorApp, ctx: &egui::Context) {
    let Some(auto) = app.tools.recovery.clone() else { return };
    let mut decision = None;
    egui::Window::new(format!("{}  Recover Unsaved Changes?", icons::SAVE)).collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, egui::vec2(0.0, 0.0)).show(ctx, |ui| {
        ui.label("The editor saved a copy of this scene that is newer than the scene file.\nThis happens when the editor closed without saving (for example after a crash).");
        ui.horizontal(|ui| {
            if ui.button(format!("{}  Restore the Copy", icons::UNDO)).on_hover_text("Load the autosaved copy. Save (Ctrl+S) to keep it.").clicked() {
                decision = Some(true);
            }
            if ui.button("Keep the Saved Scene").on_hover_text("Ignore the copy and delete it.").clicked() {
                decision = Some(false);
            }
        });
    });
    match decision {
        Some(true) => {
            let base = app.scene.base.clone();
            let target = app.scene.path.clone();
            match rail_editor_model::EditScene::open(&auto, &base) {
                Ok(mut s) => {
                    s.path = target;
                    s.dirty = true;
                    app.scene = s;
                    app.log("Restored the autosaved copy. Press Ctrl+S to keep it.");
                }
                Err(e) => app.log(format!("ERROR: could not read the autosave: {e}")),
            }
            app.tools.recovery = None;
        }
        Some(false) => {
            let _ = std::fs::remove_file(&auto);
            app.tools.recovery = None;
        }
        None => {}
    }
}

/// Files dragged from the operating system onto the editor are copied into
/// the project (into the folder selected in the FileSystem panel).
pub fn import_dropped(app: &mut EditorApp, ctx: &egui::Context) {
    let dropped: Vec<std::path::PathBuf> = ctx.input(|i| i.raw.dropped_files.iter().filter_map(|f| f.path.clone()).collect());
    if dropped.is_empty() || app.project.is_none() {
        return;
    }
    let folder = app.fs_selected.as_ref().map(|s| app.scene.base.join(s)).filter(|p| p.is_dir()).unwrap_or_else(|| app.scene.base.clone());
    for src in dropped {
        let Some(name) = src.file_name() else { continue };
        let dst = folder.join(rail_editor_model::files::safe_file_name(&name.to_string_lossy()));
        if dst.exists() {
            app.log(format!("WARNING: {} already exists in the project; not copied.", dst.display()));
            continue;
        }
        match std::fs::copy(&src, &dst) {
            Ok(_) => app.log(format!("Imported {} into the project.", dst.strip_prefix(&app.scene.base).unwrap_or(&dst).display())),
            Err(e) => app.log(format!("ERROR: could not import {}: {e}", src.display())),
        }
    }
    app.refresh_files();
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fuzzy_matching() {
        assert_eq!(fuzzy("Save Scene", "save"), Some(0));
        assert!(fuzzy("Quick Open File…", "qof").is_some());
        assert!(fuzzy("Undo", "redo").is_none());
        assert!(fuzzy("Run Project", "run").unwrap() < fuzzy("Quit to Project List", "run").unwrap_or(usize::MAX));
    }

    #[test]
    fn stats_lines() {
        let s = parse_stats("STATS 3.5 12 4800 9").unwrap();
        assert_eq!((s.frame_ms, s.draws, s.culled, s.nodes), (3.5, 12, 4800, 9));
        assert!(parse_stats("STATS x").is_none());
    }
}
