//! Application runner shared by every Rail program: engine-level command-line
//! options, quality-tier auto-detection, the frame loop and the report.

use crate::engine::{Engine, OUT_H, OUT_W};

use rail_core::perf::QualityTier;
use crate::scene::Scene;
use rail_core::time::StatSummary;
use rail_input::{Action, ActionState, InputMap, RawInput};
use rail_platform::{Clock, Headless, Platform};
use rail_ui::{Canvas, TextBuf};
use std::fmt::Write as _;
use std::time::Instant;

/// Engine-level options. Programs parse their own flags from `rest`.
pub struct AppConfig {
    /// Internal render resolution (`--res WxH`), clamped to the window.
    pub fixed_res: Option<(usize, usize)>,
    /// Output / window size (`--window WxH`, default 640x360).
    pub window: (usize, usize),
    pub tier: Option<QualityTier>,
    /// Extra raster workers (total threads - 1).
    pub threads: Option<usize>,
    pub headless: bool,
    pub frames: u64,
    pub shots: Vec<(u64, String)>,
    /// Override of the tier's frame budget (ms) for auto-reduction systems.
    pub budget: Option<f32>,
    pub raster_repeat: u32,
    /// Arguments not consumed by the engine (game/sample specific).
    pub rest: Vec<String>,
}

impl Default for AppConfig {
    fn default() -> Self {
        Self {
            fixed_res: None,
            window: (OUT_W, OUT_H),
            tier: None,
            threads: None,
            headless: !cfg!(any(feature = "window", feature = "window-minifb")),
            frames: 600,
            shots: Vec::new(),
            budget: None,
            raster_repeat: 1,
            rest: Vec::new(),
        }
    }
}

impl AppConfig {
    /// Parse engine flags; everything else ends up in `rest`.
    pub fn parse(args: impl IntoIterator<Item = String>) -> Self {
        let mut o = AppConfig::default();
        let args: Vec<String> = args.into_iter().collect();
        let mut i = 0;
        while i < args.len() {
            let next = args.get(i + 1).cloned().unwrap_or_default();
            match args[i].as_str() {
                "--res" => o.fixed_res = parse_size(&next),
                "--window" => o.window = parse_size(&next).unwrap_or(o.window),
                "--tier" => o.tier = QualityTier::parse(&next),
                "--threads" => o.threads = next.parse::<usize>().ok().map(|t| t.saturating_sub(1)),
                "--budget" => o.budget = next.parse().ok(),
                "--frames" => o.frames = next.parse().unwrap_or(600),
                "--raster-repeat" => o.raster_repeat = next.parse().unwrap_or(1),
                "--shot-at" => {
                    if let Some((f, p)) = next.split_once(':') {
                        o.shots.push((f.parse().unwrap_or(0), p.to_string()));
                    }
                }
                "--headless" => {
                    o.headless = true;
                    i += 1;
                    continue;
                }
                other => {
                    o.rest.push(other.to_string());
                    i += 1;
                    continue;
                }
            }
            i += 2;
        }
        o
    }

    /// Value following `--name` in the program-specific arguments.
    pub fn arg(&self, name: &str) -> Option<&str> {
        self.rest.iter().position(|a| a == name).and_then(|i| self.rest.get(i + 1)).map(|s| s.as_str())
    }

    pub fn flag(&self, name: &str) -> bool {
        self.rest.iter().any(|a| a == name)
    }

    /// Pick the tier (auto-detect when not given) and build the engine.
    pub fn engine(&self) -> Engine {
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let tier = self.tier.unwrap_or_else(|| {
            let ms = probe_ms();
            let t = QualityTier::detect(ms, cores);
            println!("auto tier: probe {ms:.3} ms, {cores} cores -> {}", t.name());
            t
        });
        let mut eng = Engine::with_output(tier, self.threads, self.fixed_res, self.window);
        eng.raster_repeat = self.raster_repeat;
        eng
    }

    pub fn budget_ms(&self, eng: &Engine) -> f32 {
        self.budget.unwrap_or(eng.quality.budget_ms)
    }
}

/// `"1920x1080"` → (1920, 1080); also `1080p`, `720p`, `1440p`, `4k`.
pub fn parse_size(s: &str) -> Option<(usize, usize)> {
    match s.to_ascii_lowercase().as_str() {
        "360p" => return Some((640, 360)),
        "720p" => return Some((1280, 720)),
        "1080p" => return Some((1920, 1080)),
        "1440p" => return Some((2560, 1440)),
        "4k" | "2160p" => return Some((3840, 2160)),
        _ => {}
    }
    let (w, h) = s.split_once(['x', 'X'])?;
    Some((w.trim().parse().ok()?, h.trim().parse().ok()?))
}

/// Startup probe: single-thread ms per frame of a 300-cube stress frame at 320x180.
pub fn probe_ms() -> f32 {
    use rail_math::{Mat4, Quat, Vec3};
    use rail_raster::{FrameParams, Mesh, Shading};
    let mut eng = Engine::new(QualityTier::Low, Some(0), Some((320, 180)));
    let cube = Mesh::color_cube(0.5);
    let mut sum = 0.0;
    for i in 0..30 {
        let t = Instant::now();
        let time = i as f32 / 60.0;
        let view = Mat4::look_at_rh(Vec3::new(0.0, 7.7, 22.0), Vec3::ZERO, Vec3::Y);
        let proj = Mat4::perspective_rh(1.0, eng.aspect(), 0.05, 200.0);
        let params = FrameParams { width: eng.fb.width(), height: eng.fb.height(), fog_start: 30.0, fog_end: 60.0, ..Default::default() };
        eng.r.begin_frame(&view, &proj, params);
        for k in 0..300 {
            let (gx, gz) = ((k % 18) as f32, (k / 18) as f32);
            let p = Vec3::new((gx - 9.0) * 1.6, (gx + gz + time * 2.0).sin() * 0.6, (gz - 9.0) * 1.6);
            let q = Quat::from_axis_angle(Vec3::new(gx + 1.0, 1.0, gz + 0.5), time * (0.5 + (k % 7) as f32 * 0.2));
            eng.r.draw_mesh(&cube, &Mat4::from_trs(p, q, Vec3::ONE), Vec3::ONE, Shading::Flat);
        }
        eng.flush();
        if i >= 10 {
            sum += t.elapsed().as_secs_f32() * 1000.0;
        }
    }
    sum / 20.0
}

/// Run a scene in a window (feature `window`) or headless with `script`
/// driving input, then print the report.
pub fn launch(cfg: &AppConfig, eng: &mut Engine, scene: &mut dyn Scene, script: fn(u64, &mut RawInput)) {
    if cfg.headless {
        let mut p = Headless::new(cfg.frames, eng.out_w, eng.out_h, script);
        run(&mut p, eng, scene, cfg);
    } else {
        #[cfg(any(feature = "window", feature = "window-minifb"))]
        {
            match rail_platform::DesktopWindow::new("Rail", eng.out_w, eng.out_h) {
                Ok(mut p) => run(&mut p, eng, scene, cfg),
                Err(e) => {
                    eprintln!("window failed ({e}); use --headless");
                    std::process::exit(1);
                }
            }
        }
        #[cfg(not(any(feature = "window", feature = "window-minifb")))]
        let _ = script;
    }
    report(eng, scene, cfg);
}

/// The frame loop: poll, update, geometry, raster, resolve + HUD, present, measure.
pub fn run<P: Platform>(p: &mut P, eng: &mut Engine, scene: &mut dyn Scene, opts: &AppConfig) {
    let mut map = InputMap::default_pc();
    scene.configure_input(&mut map);
    let mut raw = RawInput::default();
    let mut actions = ActionState::default();
    let clock = Clock::new();
    let mut last = clock.seconds();
    let mut frame: u64 = 0;
    // F3 cycles: stats line -> stats + profiler panel -> off.
    let mut show_stats = 1u8;
    let mut text = TextBuf::<96>::new();
    let mut shot_n = 0u32;

    loop {
        let t0 = Instant::now();
        if !p.poll(&mut raw) {
            break;
        }
        actions.update(&map, &raw);
        if actions.pressed(Action::PAUSE) {
            break;
        }
        if actions.pressed(Action::TOGGLE_STATS) {
            show_stats = (show_stats + 1) % 3;
        }
        if actions.pressed(Action::QUALITY_DOWN) {
            eng.set_tier(eng.quality.tier.down());
        }
        if actions.pressed(Action::QUALITY_UP) {
            eng.set_tier(eng.quality.tier.up());
        }
        if actions.pressed(Action::TOGGLE_PALETTE) {
            eng.toggle_palette();
        }
        let now = clock.seconds();
        // Real time in a window; fixed 60 Hz in headless runs (deterministic sim).
        let dt = if p.is_realtime() { (now - last) as f32 } else { 1.0 / 60.0 };
        last = now;

        scene.raw_input(&raw);
        scene.update(dt, &mut actions);
        p.set_cursor_grab(scene.wants_cursor_grab());
        let t1 = Instant::now();
        scene.render(eng);
        let t2 = Instant::now();
        eng.flush();
        scene.render_2d(eng);
        let t3 = Instant::now();
        eng.resolve();
        let threads = eng.workers() + 1;
        {
            let ui = scene.ui_scale(eng.out_w, eng.out_h).unwrap_or_else(|| Canvas::ui_scale_for(eng.out_w, eng.out_h)).max(1);
            let mut c = Canvas::scaled(&mut eng.out, eng.out_w, eng.out_h, ui);
            scene.hud(&mut c);
            if show_stats == 2 {
                draw_profiler(&mut c, &eng.prof);
            }
            if show_stats > 0 {
                text.clear();
                let _ = write!(
                    text,
                    "{:.2}MS {}X{} {} T{} TRIS {}",
                    eng.t.total.last(),
                    eng.fb.width(),
                    eng.fb.height(),
                    eng.quality.tier.name(),
                    threads,
                    eng.r.stats.tris_out
                );
                let x = (c.w as i32 - Canvas::text_width(text.as_str(), 1)) / 2;
                c.text_shadow(x, c.h as i32 - 10, 1, 0x9fe870, text.as_str());
            }
        }
        p.present(&eng.out, eng.out_w, eng.out_h);
        let t4 = Instant::now();

        let ms = |a: Instant, b: Instant| (b - a).as_secs_f32() * 1000.0;
        let work = ms(t0, t4);
        // Skip warm-up frames so first-touch page faults don't skew stats.
        if frame >= 10 {
            eng.t.update.push(ms(t0, t1));
            eng.t.geometry.push(ms(t1, t2));
            eng.t.raster.push(ms(t2, t3));
            eng.t.present.push(ms(t3, t4));
            eng.t.total.push(work);
            eng.prof.add("update", ms(t0, t1));
            eng.prof.add("geometry", ms(t1, t2));
            eng.prof.add("raster", ms(t2, t3));
            eng.prof.add("present+hud", ms(t3, t4));
            eng.prof.end_frame();
            scene.observe_frame(work);
            if let Some(s) = eng.scaler.update(work, dt) {
                eng.apply_scale(s);
            }
        }
        for (f, path) in &opts.shots {
            if *f == frame {
                if let Err(e) = rail_assets::png::write(path, &eng.out, eng.out_w, eng.out_h) {
                    eprintln!("screenshot failed: {e}");
                }
            }
        }
        if actions.pressed(Action::SCREENSHOT) {
            shot_n += 1;
            let path = format!("rail-shot-{shot_n}.png");
            if rail_assets::png::write(&path, &eng.out, eng.out_w, eng.out_h).is_ok() {
                println!("saved {path}");
            }
        }
        frame += 1;
    }
}

/// Profiler panel (F3 twice): zone name, average ms, bar, max.
pub fn draw_profiler(c: &mut Canvas, prof: &rail_core::Profiler) {
    let n = prof.zone_count() as i32;
    let (x, y, w) = (c.w as i32 - 214, 40, 206);
    c.shade_rect(x, y, w, 14 + n * 10);
    c.text(x + 4, y + 3, 1, 0xffffff, "PROFILER  AVG MS / MAX");
    let mut t = TextBuf::<48>::new();
    for (i, z) in prof.zones().enumerate() {
        let yy = y + 13 + i as i32 * 10;
        t.clear();
        let _ = write!(t, "{:<11} {:>5.2} {:>5.2}", z.name, z.avg_ms, z.max_ms);
        c.text(x + 4, yy, 1, 0xd0d0d0, t.as_str());
        let bar = ((z.avg_ms / 0.05) as i32).clamp(1, 60);
        c.fill_rect(x + w - 64, yy + 1, bar, 4, if z.avg_ms > 4.0 { 0xe05040 } else { 0x70c060 });
    }
}

/// Print the frame-time report (and the scene's own summary).
pub fn report(eng: &mut Engine, scene: &dyn Scene, opts: &AppConfig) {
    let row = |name: &str, s: StatSummary| {
        println!(
            "  {name:<9} avg {:>6.3}  p50 {:>6.3}  p95 {:>6.3}  p99 {:>6.3}  max {:>6.3}",
            s.avg, s.p50, s.p95, s.p99, s.max
        );
    };
    let total = eng.t.total.summary();
    let avg_px = if eng.px_sum.1 > 0 { eng.px_sum.0 / eng.px_sum.1 as f64 } else { 0.0 };
    println!(
        "scene={} tier={} threads={} internal={}x{} (avg {:.0}% of {}x{} px, {} scale changes{}) raster-repeat={} frames={} (last {} sampled)",
        scene.name(),
        eng.quality.tier.name(),
        eng.workers() + 1,
        eng.fb.width(),
        eng.fb.height(),
        avg_px * 100.0 / (eng.out_w * eng.out_h) as f64,
        eng.out_w,
        eng.out_h,
        eng.scaler.changes,
        if eng.scaler.enabled { "" } else { ", fixed" },
        eng.raster_repeat,
        opts.frames,
        total.n
    );
    println!("frame time (ms):");
    row("update", eng.t.update.summary());
    row("geometry", eng.t.geometry.summary());
    row("raster", eng.t.raster.summary());
    row("present", eng.t.present.summary());
    row("TOTAL", total);
    let s = eng.r.stats;
    println!(
        "last frame: meshes {} (culled {}), tris in {} out {} backface {} clipped {} dropped {}, points {}",
        s.meshes, s.meshes_culled, s.tris_in, s.tris_out, s.tris_backface, s.tris_clipped, s.tris_dropped, s.points
    );
    if total.avg > 0.0 {
        println!(
            "=> {:.0} FPS avg, {:.0} FPS at p95 (budget {:.1} ms)",
            1000.0 / total.avg,
            1000.0 / total.p95,
            eng.quality.budget_ms
        );
    }
    println!("profiler (avg / max ms over the last 120 frames):");
    for z in eng.prof.zones() {
        println!("  {:<12} {:>6.3} / {:>6.3}  ({} calls)", z.name, z.avg_ms, z.max_ms, z.calls);
    }
    if let Some(r) = scene.report() {
        println!("{r}");
    }
}
