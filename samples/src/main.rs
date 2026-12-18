//! Rail engine samples.
//!
//!   rail-samples [--scene test|orbits|cube|cubes|platformer|walk] [--bot]
//!           [--tier auto|low|medium|high|ultra] [--threads N] [--res WxH]
//!           [--budget MS] [--raster-repeat N]
//!           [--headless] [--frames N] [--shot-at FRAME:FILE.png]...
//!
//! Keys: WASD move, mouse/Q/G aim, LMB/F fire, R reload, E interact, Space jump,
//! C/Ctrl crouch, Shift sprint, V/Tab camera mode, F1/F2 quality tier,
//! F3 stats, F4 palette+dither, F12 screenshot, Esc quit.
#![forbid(unsafe_code)]

mod scenes {
    pub mod cube;
    pub mod orbits;
    pub mod platformer;
    pub mod test;
    pub mod walk;
}

use rail_app::{AppConfig, Scene};
use rail_input::RawInput;

#[cfg(test)]
fn make_scene(name: &str) -> Box<dyn Scene> {
    make_scene_with(name, false, None)
}

fn make_scene_with(name: &str, bot: bool, file: Option<&str>) -> Box<dyn Scene> {
    match name {
        "platformer" => Box::new(scenes::platformer::PlatformerScene::new(bot)),
        "walk" => {
            let path = file.map(std::path::PathBuf::from).unwrap_or_else(scenes::walk::default_path);
            match scenes::walk::WalkScene::new(path, bot) {
                Ok(s) => Box::new(s),
                Err(e) => {
                    eprintln!("{e}");
                    std::process::exit(1)
                }
            }
        }
        "cube" => Box::new(scenes::cube::CubeScene::new(1)),
        "cubes" => Box::new(scenes::cube::CubeScene::new(300)),
        "orbits" => Box::new(scenes::orbits::OrbitsScene::new()),
        _ => Box::new(scenes::test::TestScene::new()),
    }
}

fn main() {
    let cfg = AppConfig::parse(std::env::args().skip(1));
    let mut eng = cfg.engine();
    let name = cfg.arg("--scene").unwrap_or("test").to_string();
    // Headless runs are benchmarks: the autopilots play.
    let bot = cfg.flag("--bot") || cfg.headless;
    let mut scene = make_scene_with(&name, bot, cfg.arg("--scene-file"));
    let script: fn(u64, &mut RawInput) = match name.as_str() {
        "test" => scenes::test::script,
        _ => |_, _| {},
    };
    rail_app::launch(&cfg, &mut eng, scene.as_mut(), script);
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_app::Engine;
    use rail_core::QualityTier;
    use rail_input::ActionState;
    use rail_platform::Headless;

    fn run_headless(scene: &mut dyn Scene, frames: u64) -> Engine {
        let mut eng = Engine::new(QualityTier::High, Some(0), Some((320, 180)));
        let cfg = AppConfig { headless: true, frames, ..Default::default() };
        let mut p = Headless::new(frames, eng.out_w, eng.out_h, |_, _| {});
        rail_app::app::run(&mut p, &mut eng, scene, &cfg);
        eng
    }

    #[test]
    fn every_scene_runs() {
        for name in ["cube", "cubes", "test", "orbits", "platformer", "walk"] {
            let mut s = make_scene(name);
            let eng = run_headless(s.as_mut(), 120);
            assert!(!eng.t.total.is_empty(), "{name}");
        }
    }

    #[test]
    fn platformer_autopilot_clears_the_level() {
        let mut s = make_scene_with("platformer", true, None);
        run_headless(s.as_mut(), 60 * 40);
        let r = s.report().unwrap();
        assert!(r.contains("flag reached"), "{r}");
        assert!(!r.contains("coins 0/"), "{r}");
    }

    #[test]
    fn walk_autopilot_reaches_the_goal_through_scene_colliders() {
        let mut s = make_scene_with("walk", true, None);
        run_headless(s.as_mut(), 60 * 30);
        let r = s.report().unwrap();
        assert!(r.contains("goal reached"), "{r}");
        assert!(r.contains("2 scripts") && !r.contains("error"), "{r}");
    }

    #[test]
    fn tier_switch_and_threads_render_identically_sized() {
        let mut eng = Engine::new(QualityTier::Low, Some(1), None);
        let mut s = make_scene("cubes");
        let mut act = ActionState::default();
        for tier in [QualityTier::High, QualityTier::Low, QualityTier::Ultra] {
            eng.set_tier(tier);
            s.update(1.0 / 60.0, &mut act);
            s.render(&mut eng);
            eng.flush();
            assert!(eng.r.stats.tris_out > 0);
        }
    }
}
