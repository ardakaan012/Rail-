//! rail-run: runs a scene in a game window.
//!
//! ```text
//! rail-run --scene path/to/main.rscn [--base project/folder] [--window 1280x720]
//! rail-run --project path/to/project.rail [--scene-file other.rscn]
//! ```
//!
//! The editor starts this program when you press Play. It reads simple
//! commands on standard input (`pause`, `resume`, `stop`) and writes script
//! output and errors to standard output, which the editor shows in Output.
#![forbid(unsafe_code)]

use rail_app::{AppConfig, Engine, Scene};
use rail_math::{Vec2, Vec3};
use rail_render::{Camera2D, Frame2D, Sprite, SpriteList, TextureStore};
use rail_scene::NodeKind;
use rail_input::{ActionState, InputMap, Key, RawInput};
use rail_runtime::{Project, SceneRunner};
use rail_ui::Canvas;
use std::io::BufRead;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;

/// SceneRunner plus the controls the editor needs.
struct Game {
    runner: SceneRunner,
    paused: Arc<AtomicBool>,
    /// Set by the editor's Stop: scripts get exit(), then the game closes.
    stop: Arc<AtomicBool>,
    stats: bool,
    /// Input actions from the project file.
    input: Vec<(String, Vec<String>)>,
    /// Time and frames since the last STATS line for the editor's Profiler.
    stat_time: f32,
    stat_frames: u32,
    printed_log: usize,
    printed_error: Option<String>,
    sprites: SpriteList,
    textures: TextureStore,
}

/// 2D scenes are laid out like Godot: pixels, origin at the top-left of a
/// 1280×720 game area, y pointing down. The view scales that area to fit.
pub const DESIGN_2D: (f32, f32) = (1280.0, 720.0);

impl Game {
    /// Forward new script prints and errors to stdout for the editor.
    fn forward_output(&mut self) {
        let log = &self.runner.scripts.log;
        if log.len() < self.printed_log {
            self.printed_log = 0;
        }
        for line in &log[self.printed_log..] {
            println!("{line}");
        }
        self.printed_log = log.len();
        if self.runner.last_error != self.printed_error {
            if let Some(e) = &self.runner.last_error {
                // Rendered errors have several lines (source line, caret):
                // mark each so the editor keeps them together.
                for (i, line) in e.lines().enumerate() {
                    println!("{}{line}", if i == 0 { "ERROR: " } else { "ERROR| " });
                }
            }
            self.printed_error = self.runner.last_error.clone();
        }
    }
}

impl Scene for Game {
    fn name(&self) -> &'static str {
        "game"
    }
    fn configure_input(&mut self, map: &mut InputMap) {
        // The project's Input Map (Project Settings) adds or rebinds actions.
        for (action, keys) in &self.input {
            let name: &'static str = match map.find(action) {
                Some(a) => map.name(a),
                None => Box::leak(action.clone().into_boxed_str()),
            };
            let a = map.register(name);
            let keys: Vec<Key> = keys.iter().filter_map(|k| Key::from_name(k)).collect();
            if !keys.is_empty() {
                map.unbind(a);
                for k in keys {
                    map.bind(a, k);
                }
            }
        }
        // Escape is free for the game; the editor's Stop closes the window.
        self.runner.configure_input(map);
    }
    fn raw_input(&mut self, raw: &RawInput) {
        self.runner.raw_input(raw);
    }
    fn update(&mut self, dt: f32, input: &mut ActionState) {
        if self.stop.load(Ordering::Relaxed) {
            self.runner.scripts.shutdown(&mut self.runner.tree);
            self.runner.last_error = self.runner.scripts.errors.pop().or(self.runner.last_error.take());
            self.forward_output();
            std::process::exit(0);
        }
        self.runner.paused = self.paused.load(Ordering::Relaxed);
        self.runner.update(dt, input);
        self.forward_output();
        // Four times a second: frame time, draw calls, culled objects, nodes.
        self.stat_time += dt;
        self.stat_frames += 1;
        if self.stat_time >= 0.25 {
            let (draws, culled) = self.runner.draws();
            println!("STATS {:.3} {draws} {culled} {}", self.stat_time * 1000.0 / self.stat_frames as f32, self.runner.tree.len());
            self.stat_time = 0.0;
            self.stat_frames = 0;
        }
    }
    fn render(&mut self, eng: &mut Engine) {
        self.runner.render(eng);
    }
    fn render_2d(&mut self, eng: &mut Engine) {
        self.runner.render_2d(eng);
        // Sprite2D nodes, converted from y-down pixels to the 2D renderer.
        self.sprites.clear();
        let tree = &self.runner.tree;
        for &id in tree.ordered() {
            let Some(node) = tree.get(id) else { continue };
            let NodeKind::Sprite2D { size, color, .. } = node.kind else { continue };
            if !node.visible_in_tree() {
                continue;
            }
            let g = node.global();
            let p = g.transform_point(Vec3::ZERO);
            let ax = g.transform_vector(Vec3::X);
            let ay = g.transform_vector(Vec3::Y);
            let c = |v: f32| (v.clamp(0.0, 1.0) * 255.0) as u32;
            self.sprites.push(Sprite {
                tex: None,
                src: [0; 4],
                pos: Vec2::new(p.x, -p.y),
                size: Vec2::new(size.x * ax.length(), size.y * ay.length()),
                rot: -ax.y.atan2(ax.x),
                color: 0xff00_0000 | c(color.x) << 16 | c(color.y) << 8 | c(color.z),
                layer: p.z as i16,
                flip_x: false,
            });
        }
        if self.sprites.is_empty() {
            return;
        }
        let (w, h) = (eng.fb.width() as f32, eng.fb.height() as f32);
        let zoom = (w / DESIGN_2D.0).min(h / DESIGN_2D.1);
        let camera = Camera2D { center: Vec2::new(DESIGN_2D.0 * 0.5, -DESIGN_2D.1 * 0.5), zoom };
        self.sprites.sort();
        rail_raster::draw_sprites(&mut eng.fb, &Frame2D { camera, clear: None }, &self.textures, &self.sprites);
    }
    fn hud(&mut self, c: &mut Canvas) {
        if self.stats {
            self.runner.hud(c);
        }
    }
    fn report(&self) -> Option<String> {
        self.runner.report()
    }
}

/// `input: [("jump", ["Space"]), ...]` from the project's project.rail.
fn read_input_map(base: &std::path::Path) -> Vec<(String, Vec<String>)> {
    let Ok(src) = std::fs::read_to_string(base.join("project.rail")) else { return Vec::new() };
    let Ok(v) = rail_assets::parse_ron(&src) else { return Vec::new() };
    let Some(rail_assets::Value::List(items)) = v.get("input") else { return Vec::new() };
    items
        .iter()
        .filter_map(|it| match it {
            rail_assets::Value::Tuple(_, p) => Some((p.first()?.as_str()?.to_string(), match p.get(1) {
                Some(rail_assets::Value::List(k)) => k.iter().filter_map(|x| x.as_str().map(str::to_string)).collect(),
                _ => Vec::new(),
            })),
            _ => None,
        })
        .collect()
}

fn main() {
    let mut cfg = AppConfig::parse(std::env::args().skip(1));
    let window_given = std::env::args().any(|a| a == "--window");
    let (scene_path, base, project) = if let Some(scene) = cfg.arg("--scene") {
        let scene = std::path::PathBuf::from(scene);
        let base = match cfg.arg("--base") {
            Some(b) => std::path::PathBuf::from(b),
            None => scene.parent().map(|p| p.to_path_buf()).unwrap_or_default(),
        };
        (scene, base, None)
    } else {
        let project = Project::load(cfg.arg("--project").unwrap_or("project.rail")).unwrap_or_else(|e| {
            eprintln!("ERROR: {e}");
            std::process::exit(1)
        });
        let scene = project.dir.join(cfg.arg("--scene-file").unwrap_or(&project.main_scene));
        (scene, project.dir.clone(), Some(project))
    };
    let runner = SceneRunner::load_with_base(&scene_path, &base, |_| {}).unwrap_or_else(|e| {
        println!("ERROR: {e}");
        std::process::exit(1)
    });
    let mut game = Game { runner, paused: Arc::new(AtomicBool::new(false)), stop: Arc::new(AtomicBool::new(false)), stats: cfg.flag("--stats"), input: read_input_map(&base), stat_time: 0.0, stat_frames: 0, printed_log: 0, printed_error: None, sprites: SpriteList::with_capacity(4096), textures: TextureStore::new() };
    if let Some(p) = &project {
        game.runner.clear_color = p.clear_color;
        game.runner.fog = p.fog;
        if let (Some(w), false) = (p.window, window_given) {
            cfg.window = w;
        }
    }
    if !window_given && project.is_none() {
        cfg.window = (1280, 720);
    }

    // Commands from the editor.
    let paused = game.paused.clone();
    let stop = game.stop.clone();
    let from_editor = cfg.flag("--editor");
    std::thread::spawn(move || {
        for line in std::io::stdin().lock().lines() {
            match line.as_deref().map(str::trim) {
                Ok("pause") => paused.store(true, Ordering::Relaxed),
                Ok("resume") => paused.store(false, Ordering::Relaxed),
                Ok("stop") => {
                    // The game loop calls exit() on the scripts, then closes.
                    stop.store(true, Ordering::Relaxed);
                    std::thread::sleep(std::time::Duration::from_millis(500));
                    std::process::exit(0);
                }
                Err(_) => std::process::exit(0),
                _ => {}
            }
        }
        // The editor went away: close the game too.
        if from_editor {
            std::process::exit(0);
        }
    });

    println!("Running {}", scene_path.display());
    let mut eng = cfg.engine();
    rail_app::launch(&cfg, &mut eng, &mut game, |_, _| {});
}
