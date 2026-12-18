//! rail-runtime: runs a data-driven project.
//!
//! `SceneRunner` loads a `.rscn` file (meshes through `MeshLibrary`, scripts
//! through `ScriptHost`), runs the scripts, renders the tree through the
//! node's `Camera` (or a default orbit view), and hot-reloads the scene,
//! its scripts and its mesh files when they change on disk.
//!
//! `run_project("project.rail", |host| ...)` is the whole `main` of a project
//! made by `rail new`; the closure registers Rust plugins.
#![forbid(unsafe_code)]

use rail_app::{AppConfig, Engine, Scene};
use rail_assets::{parse_ron, FileWatcher};
use rail_input::{ActionState, InputMap};
use rail_math::{Mat4, Vec3};
use rail_raster::{replay, FrameParams};
use rail_render::{DrawList, MeshStore};
use rail_scene::{collect_draws_lod, current_camera, MeshLibrary, NodeId, SceneDoc, SceneTree};
pub use rail_script::{NodeScript, ScriptCtx, ScriptHost, Value};
use rail_ui::{Canvas, TextBuf};
use std::fmt::Write as _;
use std::path::{Path, PathBuf};

/// Project settings (`project.rail`).
#[derive(Clone, Debug)]
pub struct Project {
    pub name: String,
    pub main_scene: String,
    pub clear_color: u32,
    pub fog: (f32, f32),
    /// Window / output size (`window: (1920, 1080)`); `--window` overrides.
    pub window: Option<(usize, usize)>,
    /// Folder the project file lives in; scene paths are relative to it.
    pub dir: PathBuf,
}

impl Project {
    pub fn parse(src: &str, dir: &Path) -> Result<Project, String> {
        let v = parse_ron(src).map_err(|e| format!("project {e}"))?;
        if v.name() != Some("Project") {
            return Err("project file must contain Project(..)".into());
        }
        let fog = v.get("fog").and_then(|f| f.floats::<2>()).unwrap_or([40.0, 90.0]);
        Ok(Project {
            name: v.get("name").and_then(|s| s.as_str()).unwrap_or("Rail project").to_string(),
            main_scene: v.get("main_scene").and_then(|s| s.as_str()).ok_or("Project needs main_scene: \"...\"")?.to_string(),
            clear_color: v.get("clear_color").and_then(|c| c.as_u32()).unwrap_or(0x0020_2830),
            fog: (fog[0], fog[1]),
            window: v.get("window").and_then(|w| w.floats::<2>()).map(|w| (w[0].max(64.0) as usize, w[1].max(64.0) as usize)),
            dir: dir.to_path_buf(),
        })
    }

    /// Load from a path; relative paths are tried from the working directory
    /// and then from the executable's folder (exported builds).
    pub fn load(path: &str) -> Result<Project, String> {
        let mut candidates = vec![PathBuf::from(path)];
        if let Some(exe_dir) = std::env::current_exe().ok().and_then(|p| p.parent().map(Path::to_path_buf)) {
            candidates.push(exe_dir.join(path));
        }
        for c in &candidates {
            if let Ok(src) = std::fs::read_to_string(c) {
                let dir = c.parent().map(Path::to_path_buf).unwrap_or_default();
                return Project::parse(&src, if dir.as_os_str().is_empty() { Path::new(".") } else { &dir });
            }
        }
        Err(format!("cannot find {path} (looked in the working directory and next to the executable)"))
    }
}

type Setup = Box<dyn Fn(&mut ScriptHost)>;

/// Loads and runs one scene file with hot reload.
pub struct SceneRunner {
    pub path: PathBuf,
    /// Folder that resource and script paths in the scene resolve against.
    pub base: PathBuf,
    pub tree: SceneTree,
    pub meshes: MeshStore,
    pub lib: MeshLibrary,
    pub scripts: ScriptHost,
    pub doc: SceneDoc,
    pub ids: Vec<NodeId>,
    setup: Setup,
    list: DrawList,
    input_map: InputMap,
    watcher: FileWatcher,
    /// Watched files: (path, kind) with kind 0 = scene, 1 = script, 2 = mesh.
    watched: Vec<(String, u8)>,
    pub clear_color: u32,
    pub fog: (f32, f32),
    pub paused: bool,
    /// Default camera when the scene has none: orbit (yaw, pitch, distance).
    pub orbit: (f32, f32, f32),
    pub reloads: u32,
    pub last_error: Option<String>,
    text: TextBuf<120>,
    drawn: (usize, usize),
}

impl SceneRunner {
    /// Load a scene; paths inside it are relative to the scene's folder.
    pub fn load(path: impl AsRef<Path>, setup: impl Fn(&mut ScriptHost) + 'static) -> Result<SceneRunner, String> {
        let base = path.as_ref().parent().map(Path::to_path_buf).unwrap_or_else(|| PathBuf::from("."));
        Self::load_with_base(path, base, setup)
    }

    /// Load a scene whose resource/script paths are relative to `base`
    /// (the project folder).
    pub fn load_with_base(path: impl AsRef<Path>, base: impl AsRef<Path>, setup: impl Fn(&mut ScriptHost) + 'static) -> Result<SceneRunner, String> {
        let path = path.as_ref().to_path_buf();
        let base = base.as_ref().to_path_buf();
        let mut r = SceneRunner {
            tree: SceneTree::new(4096),
            meshes: MeshStore::new(),
            lib: MeshLibrary::new(&base),
            scripts: ScriptHost::new(),
            doc: SceneDoc::default(),
            ids: Vec::new(),
            setup: Box::new(setup),
            list: DrawList::with_capacity(4096),
            input_map: InputMap::default_pc(),
            watcher: FileWatcher::new(0.5),
            watched: Vec::new(),
            clear_color: 0x0020_2830,
            fog: (40.0, 90.0),
            paused: false,
            orbit: (0.6, -0.5, 18.0),
            reloads: 0,
            last_error: None,
            text: TextBuf::new(),
            drawn: (0, 0),
            path,
            base,
        };
        r.reload()?;
        Ok(r)
    }

    fn read_rel(base: &Path, f: &str) -> Result<String, String> {
        if f.contains("..") {
            return Err(format!("{f}: paths may not leave the project folder"));
        }
        std::fs::read_to_string(base.join(f)).map_err(|e| format!("{f}: {e}"))
    }

    /// (Re)load the scene file: new tree, fresh scripts. On error the
    /// current scene keeps running.
    pub fn reload(&mut self) -> Result<(), String> {
        let src = std::fs::read_to_string(&self.path).map_err(|e| format!("{}: {e}", self.path.display()))?;
        let doc = SceneDoc::parse(&src, &mut self.lib.bind(&mut self.meshes)).map_err(|e| format!("{}: {e}", self.path.display()))?;
        let mut tree = SceneTree::new(4096);
        let root = tree.root();
        let ids = doc.instantiate(&mut tree, root).ok_or("scene too large (4096 nodes max)")?;
        let mut scripts = ScriptHost::new();
        (self.setup)(&mut scripts);
        let base = self.base.clone();
        let mut script_files = Vec::new();
        scripts.attach_from_scene(&doc, &ids, &mut |f| {
            script_files.push(base.join(f).to_string_lossy().into_owned());
            Self::read_rel(&base, f)
        })?;
        tree.update_transforms();
        // The old scene's scripts get their exit() call.
        self.scripts.shutdown(&mut self.tree);
        self.tree = tree;
        self.scripts = scripts;
        self.doc = doc;
        self.ids = ids;
        // Watch list: scene, scripts, imported mesh files.
        self.watcher = FileWatcher::new(0.5);
        self.watched.clear();
        let scene_path = self.path.to_string_lossy().into_owned();
        self.watcher.watch(&scene_path);
        self.watched.push((scene_path, 0));
        for f in script_files {
            self.watcher.watch(&f);
            self.watched.push((f, 1));
        }
        for f in self.lib.files().to_vec() {
            self.watcher.watch(&f);
            self.watched.push((f, 2));
        }
        self.last_error = None;
        Ok(())
    }

    fn poll_reload(&mut self, dt: f32) {
        let changed: Vec<usize> = self.watcher.poll(dt as f64).to_vec();
        for i in changed {
            let (path, kind) = self.watched[i].clone();
            let res = match kind {
                0 => self.reload(),
                1 => {
                    let base = self.base.clone();
                    // Program keys are the relative names used in the scene file.
                    let key = Path::new(&path).strip_prefix(&base).map(|p| p.to_string_lossy().replace('\\', "/")).unwrap_or_else(|_| path.clone());
                    std::fs::read_to_string(&path).map_err(|e| e.to_string()).and_then(|src| self.scripts.reload_program(&key, &src).map(|_| ()))
                }
                _ => self.lib.reload_file(&mut self.meshes, &path).map(|_| ()),
            };
            match res {
                Ok(()) => {
                    self.reloads += 1;
                    eprintln!("hot reload: {path}");
                }
                Err(e) => {
                    eprintln!("hot reload failed: {e}");
                    self.last_error = Some(e);
                }
            }
        }
    }

    /// Advance scripts by `dt` (no hot-reload polling; used by the editor).
    pub fn step_scripts(&mut self, dt: f32, input: Option<&ActionState>) {
        let map = self.input_map;
        self.scripts.update(&mut self.tree, dt, input.map(|a| (&map, a)));
        if let Some(e) = self.scripts.errors.drain(..).next_back() {
            self.last_error = Some(e);
        }
        self.handle_requests();
        self.tree.update_transforms();
    }

    /// Things scripts asked for this frame: remove or add nodes, switch the
    /// scene, play sounds or animations.
    fn handle_requests(&mut self) {
        use rail_script::v2::api::Request;
        let requests: Vec<Request> = std::mem::take(&mut self.scripts.bus.requests);
        for r in requests {
            let res: Result<(), String> = match r {
                Request::Free(n) => {
                    self.tree.remove(n);
                    Ok(())
                }
                Request::Spawn { path, parent } => self.spawn(&path, parent),
                Request::ChangeScene(path) => {
                    let rel = path.trim_start_matches("res://").to_string();
                    let old = std::mem::replace(&mut self.path, self.base.join(&rel));
                    self.reload().inspect_err(|_| self.path = old).map_err(|e| format!("change_scene(\"{path}\"): {e}"))
                }
                Request::Sound(p) => {
                    self.scripts.log.push(format!("play_sound(\"{p}\"): this game has no audio output yet"));
                    Ok(())
                }
                Request::Animation(n, a) => {
                    let name = self.tree.get(n).map(|x| x.name.as_str().to_string()).unwrap_or_default();
                    self.scripts.log.push(format!("play_animation(\"{a}\") on {name}: this scene has no animation node yet"));
                    Ok(())
                }
            };
            if let Err(e) = res {
                self.last_error = Some(e);
            }
        }
    }

    /// Add the scene file `path` (`res://` = the project folder) under `parent`.
    fn spawn(&mut self, path: &str, parent: NodeId) -> Result<(), String> {
        let rel = path.trim_start_matches("res://");
        let src = Self::read_rel(&self.base, rel)?;
        let doc = SceneDoc::parse(&src, &mut self.lib.bind(&mut self.meshes)).map_err(|e| format!("spawn_scene(\"{path}\"): {e}"))?;
        let ids = doc.instantiate(&mut self.tree, parent).ok_or_else(|| format!("spawn_scene(\"{path}\"): the scene is too large"))?;
        let base = self.base.clone();
        self.scripts.attach_from_scene(&doc, &ids, &mut |f| Self::read_rel(&base, f))?;
        self.tree.update_transforms();
        Ok(())
    }

    /// View/projection: the scene's current Camera, else the orbit camera.
    pub fn camera(&self, aspect: f32) -> (Mat4, Mat4, Vec3) {
        if let Some(c) = current_camera(&self.tree) {
            let eye = c.view.inverse().transform_point(Vec3::ZERO);
            return (c.view, c.proj(aspect), eye);
        }
        let (yaw, pitch, dist) = self.orbit;
        let eye = Vec3::new(yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()) * dist;
        (Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y), Mat4::perspective_rh(1.0, aspect, 0.1, 300.0), eye)
    }

    /// Geometry stage into `eng`.
    pub fn render_into(&mut self, eng: &mut Engine) {
        let (view, proj, eye) = self.camera(eng.aspect());
        let params = FrameParams {
            width: eng.fb.width(),
            height: eng.fb.height(),
            clear_color: self.clear_color,
            fog_color: Vec3::new(((self.clear_color >> 16) & 255) as f32 / 255.0, ((self.clear_color >> 8) & 255) as f32 / 255.0, (self.clear_color & 255) as f32 / 255.0),
            fog_start: self.fog.0,
            fog_end: self.fog.1,
            ..Default::default()
        };
        eng.r.begin_frame(&view, &proj, params);
        self.list.clear();
        self.drawn = collect_draws_lod(&self.tree, &self.meshes, eye, &mut self.list);
        replay(&mut eng.r, &self.meshes, &self.list);
    }

    pub fn draws(&self) -> (usize, usize) {
        self.drawn
    }
}

impl Scene for SceneRunner {
    fn name(&self) -> &'static str {
        "scene"
    }

    fn configure_input(&mut self, map: &mut InputMap) {
        self.input_map = *map;
    }

    fn update(&mut self, dt: f32, input: &mut ActionState) {
        self.poll_reload(dt);
        if !self.paused {
            self.step_scripts(dt, Some(input));
        }
    }

    fn render(&mut self, eng: &mut Engine) {
        self.render_into(eng);
    }

    fn hud(&mut self, c: &mut Canvas) {
        self.text.clear();
        let _ = write!(self.text, "{}  NODES {}  DRAWS {}  SCRIPTS {}  RELOADS {}", self.doc.name, self.tree.len(), self.drawn.0, self.scripts.len(), self.reloads);
        c.text_shadow(8, 8, 1, 0xe0e0e0, self.text.as_str());
        if let Some(line) = self.scripts.log.last() {
            self.text.clear();
            let _ = write!(self.text, "{line}");
            c.text_shadow(8, 20, 1, 0x90c0ff, self.text.as_str());
        }
        if let Some(e) = &self.last_error {
            self.text.clear();
            let _ = write!(self.text, "ERROR {e}");
            c.text_shadow(8, 32, 1, 0xff6060, self.text.as_str());
        }
    }

    fn report(&self) -> Option<String> {
        Some(format!(
            "scene '{}': {} nodes, {} draws, {} scripts, {} log lines, {} hot reloads{}",
            self.doc.name,
            self.tree.len(),
            self.drawn.0,
            self.scripts.len(),
            self.scripts.log.len(),
            self.reloads,
            self.last_error.as_ref().map(|e| format!(", last error: {e}")).unwrap_or_default()
        ))
    }
}

/// Entry point for projects: load `project_file`, register plugins with
/// `setup`, run with the usual command-line options (`--headless`,
/// `--frames`, `--tier`, ...).
pub fn run_project(project_file: &str, setup: impl Fn(&mut ScriptHost) + 'static) {
    let mut cfg = AppConfig::parse(std::env::args().skip(1));
    let project = Project::load(cfg.arg("--project").unwrap_or(project_file)).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let scene_path = project.dir.join(cfg.arg("--scene-file").unwrap_or(&project.main_scene));
    let mut runner = SceneRunner::load_with_base(&scene_path, &project.dir, setup).unwrap_or_else(|e| {
        eprintln!("{e}");
        std::process::exit(1)
    });
    let window_flag = std::env::args().any(|a| a == "--window");
    if let (Some(w), false) = (project.window, window_flag) {
        cfg.window = w;
    }
    runner.clear_color = project.clear_color;
    runner.fog = project.fog;
    let mut eng = cfg.engine();
    rail_app::launch(&cfg, &mut eng, &mut runner, |_, _| {});
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_core::QualityTier;
    use rail_platform::Headless;

    struct Grow;
    impl NodeScript for Grow {
        fn process(&mut self, ctx: &mut ScriptCtx, dt: f32) -> Result<(), String> {
            let mut t = ctx.tree.local(ctx.node).ok_or("gone")?;
            t.scale *= 1.0 + dt;
            ctx.tree.set_local(ctx.node, t);
            Ok(())
        }
    }

    fn write_project(dir: &Path, script: &str) {
        std::fs::create_dir_all(dir.join("scripts")).unwrap();
        std::fs::write(dir.join("project.rail"), "Project(name: \"t\", main_scene: \"main.rscn\", window: (1920, 1080))").unwrap();
        std::fs::write(
            dir.join("main.rscn"),
            r#"Scene(name: "main", resources: {"box": Cuboid(half: (1, 1, 1), color: (0.8, 0.3, 0.2))},
            nodes: [
                (name: "root", kind: Node3D),
                (name: "cam", kind: Camera(fov: 1, near: 0.1, far: 100, current: true), pos: (0, 2, 10)),
                (name: "a", kind: MeshInstance(mesh: "box"), data: Script(file: "scripts/mover.rail")),
                (name: "b", kind: MeshInstance(mesh: "box"), pos: (3, 0, 0), data: Script(plugin: "Grow")),
            ])"#,
        )
        .unwrap();
        std::fs::write(dir.join("scripts/mover.rail"), script).unwrap();
    }

    #[test]
    fn project_runs_headless_with_scripts_and_hot_reload() {
        let dir = std::env::temp_dir().join(format!("rail-runtime-{}", std::process::id()));
        write_project(&dir, "fn process(dt) { set_pos(pos() + vec3(1, 0, 0) * dt) }");
        let project = Project::load(dir.join("project.rail").to_str().unwrap()).unwrap();
        assert_eq!(project.window, Some((1920, 1080)));
        let mut r = SceneRunner::load_with_base(project.dir.join(&project.main_scene), &project.dir, |h| h.register("Grow", || Box::new(Grow))).unwrap();
        let mut eng = Engine::new(QualityTier::Low, Some(0), Some((160, 90)));
        let cfg = AppConfig { headless: true, frames: 60, ..Default::default() };
        let mut p = Headless::new(60, eng.out_w, eng.out_h, |_, _| {});
        rail_app::app::run(&mut p, &mut eng, &mut r, &cfg);
        assert!(r.last_error.is_none(), "{:?}", r.last_error);
        let a = r.tree.local(r.ids[2]).unwrap();
        assert!(a.pos.x > 0.5, "script moved node a: {}", a.pos.x);
        assert!(r.tree.local(r.ids[3]).unwrap().scale.x > 1.5, "plugin scaled node b");
        assert_eq!(r.draws().0, 2);
        assert!(eng.r.stats.tris_out > 0);
        // Script hot reload: now moves along -X.
        std::fs::write(dir.join("scripts/mover.rail"), "fn process(dt) { set_pos(pos() - vec3(10, 0, 0) * dt) }").unwrap();
        let x0 = r.tree.local(r.ids[2]).unwrap().pos.x;
        let mut act = ActionState::default();
        for _ in 0..40 {
            r.update(1.0 / 60.0, &mut act);
        }
        assert!(r.reloads >= 1 && r.tree.local(r.ids[2]).unwrap().pos.x < x0, "script reloaded");
        // Scene hot reload with a syntax error keeps the scene.
        std::fs::write(dir.join("main.rscn"), "Scene(nodes: [").unwrap();
        for _ in 0..40 {
            r.update(1.0 / 60.0, &mut act);
        }
        assert!(r.last_error.is_some() && r.tree.len() > 3);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
