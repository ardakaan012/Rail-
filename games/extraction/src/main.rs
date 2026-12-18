//! Extraction launcher.
//!
//!   extraction [--scene raid|gore] [--map FILE.rscn|FILE.map] [--watch] [--bot]
//!              [--tier auto|low|medium|high|ultra] [--threads N] [--res WxH]
//!              [--budget MS] [--raster-repeat N]
//!              [--headless] [--frames N] [--shot-at FRAME:FILE.png]...
//!
//! Keys: WASD move, mouse / Q,G aim, LMB/F fire, R reload, E interact, Space jump,
//! C/Ctrl crouch, Shift sprint, V/Tab camera mode, F1/F2 quality tier,
//! F3 stats, F4 palette+dither, F12 screenshot, Esc quit.
#![forbid(unsafe_code)]

use rail_app::{AppConfig, Scene};
use extraction::{gore_gallery::GoreScene, GameScene, MAP_SRC};

#[cfg(test)]
fn make_scene(name: &str, budget: f32, bot: bool, map: Option<&str>) -> Box<dyn Scene> {
    make_scene_watch(name, budget, bot, map, false)
}

fn make_scene_watch(name: &str, budget: f32, bot: bool, map: Option<&str>, watch: bool) -> Box<dyn Scene> {
    match name {
        "gore" => Box::new(GoreScene::new(budget)),
        _ => {
            let src = match map {
                Some(path) => std::fs::read_to_string(path).unwrap_or_else(|e| {
                    eprintln!("cannot read map {path}: {e}");
                    std::process::exit(1)
                }),
                None => MAP_SRC.to_string(),
            };
            match GameScene::new(&src, bot, budget, 0xC0FFEE) {
                Ok(mut s) => {
                    if let (true, Some(path)) = (watch, map) {
                        s.enable_hot_reload(path);
                    }
                    Box::new(s)
                }
                Err(e) => {
                    eprintln!("map error: {e}");
                    std::process::exit(1)
                }
            }
        }
    }
}

fn main() {
    let cfg = AppConfig::parse(std::env::args().skip(1));
    let mut eng = cfg.engine();
    let budget = cfg.budget_ms(&eng);
    let name = cfg.arg("--scene").unwrap_or("raid").to_string();
    // Headless runs are benchmarks: the autopilot plays.
    let mut scene = make_scene_watch(&name, budget, cfg.flag("--bot") || cfg.headless, cfg.arg("--map"), cfg.flag("--watch"));
    rail_app::launch(&cfg, &mut eng, scene.as_mut(), |_, _| {});
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_app::Engine;
    use rail_core::QualityTier;
    use rail_platform::Headless;

    fn run_headless(scene: &mut dyn Scene, frames: u64) -> Engine {
        let mut eng = Engine::new(QualityTier::High, Some(0), Some((320, 180)));
        let cfg = AppConfig { headless: true, frames, ..Default::default() };
        let mut p = Headless::new(frames, eng.out_w, eng.out_h, |_, _| {});
        rail_app::app::run(&mut p, &mut eng, scene, &cfg);
        eng
    }

    #[test]
    fn shipped_map_is_valid_and_exfil_reachable() {
        let map = extraction::load_level_map(MAP_SRC).unwrap();
        let mut nav = rail_scene::NavGrid::new(&map, |t| b".PELMXdC".contains(&t));
        let at = |c: (usize, usize)| {
            let (x, z) = map.cell_center(c.0, c.1);
            rail_math::Vec3::new(x, 0.0, z)
        };
        let spawn = at(map.find(b'P').next().unwrap());
        let mut path = rail_scene::Path::default();
        for x in map.find(b'X').chain(map.find(b'L')).chain(map.find(b'E')) {
            assert!(nav.find_path(spawn, at(x), &mut path), "unreachable cell {x:?}");
        }
    }

    #[test]
    fn autopilot_completes_a_raid() {
        let mut scene = GameScene::new(MAP_SRC, true, 16.6, 0xC0FFEE).unwrap();
        run_headless(&mut scene, 5400);
        let r = scene.report().unwrap();
        assert!(!r.contains("extracted 0 "), "bot should extract within 90 s of game time:\n{r}");
    }

    #[test]
    fn scene_file_matches_legacy_text_map() {
        let a = extraction::load_level_map(MAP_SRC).unwrap();
        let b = rail_scene::GridMap::parse(include_str!("../assets/raid.map"), b'#').unwrap();
        assert_eq!((a.name.as_str(), a.cell, a.width, a.height), (b.name.as_str(), b.cell, b.width, b.height));
        assert_eq!(a.tiles, b.tiles);
    }

    #[test]
    fn hot_reload_rebuilds_level() {
        let dir = std::env::temp_dir().join(format!("rail-hot-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("lvl.rscn");
        std::fs::write(&path, MAP_SRC).unwrap();
        let p = path.to_str().unwrap();
        let mut s = GameScene::new(MAP_SRC, true, 16.6, 1).unwrap();
        s.enable_hot_reload(p);
        let mut input = rail_input::ActionState::default();
        s.update(1.0 / 60.0, &mut input);
        // Rename the map: the report must show the new name after reload.
        std::fs::write(&path, MAP_SRC.replace("Warehouse District", "Hot Docks")).unwrap();
        for _ in 0..40 {
            s.update(1.0 / 60.0, &mut input);
        }
        assert!(s.report().unwrap().contains("Hot Docks"));
        // A broken edit keeps the running level.
        std::fs::write(&path, "Scene(nodes: [").unwrap();
        for _ in 0..40 {
            s.update(1.0 / 60.0, &mut input);
        }
        assert!(s.report().unwrap().contains("Hot Docks"));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn runs_at_1080p_with_scaled_hud() {
        let cfg = AppConfig::parse(["--window", "1920x1080", "--res", "960x540"].map(String::from));
        assert_eq!(cfg.window, (1920, 1080));
        let mut eng = Engine::with_output(QualityTier::High, Some(1), cfg.fixed_res, cfg.window);
        assert_eq!((eng.out_w, eng.out_h, eng.fb.width(), eng.fb.height()), (1920, 1080, 960, 540));
        let mut scene = GameScene::new(MAP_SRC, true, 16.6, 0xC0FFEE).unwrap();
        let run = AppConfig { headless: true, frames: 90, ..Default::default() };
        let mut p = Headless::new(90, eng.out_w, eng.out_h, |_, _| {});
        rail_app::app::run(&mut p, &mut eng, &mut scene, &run);
        assert!(eng.r.stats.tris_out > 0);
        // The HUD is drawn at 3x: the output has non-background pixels in the top-left text area.
        assert!(eng.out[..1920 * 60].contains(&0xffffff));
    }

    #[test]
    fn every_scene_runs() {
        for name in ["gore", "raid"] {
            let mut s = make_scene(name, 16.6, true, None);
            let eng = run_headless(s.as_mut(), 120);
            assert!(!eng.t.total.is_empty(), "{name}");
        }
    }
}
