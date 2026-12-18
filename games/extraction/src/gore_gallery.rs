//! Stage 4 scene: gore gallery. A scripted shooter hitscans rows of
//! humanoids: part damage, dismemberment into gib props, blood particles,
//! decals and floor stains baked into vertex colors. Bodies respawn so the
//! load stays constant.

use crate::actors::{body_matrix, draw_body, ray_vs_body, HumanoidMeshes};
use rail_app::Engine;
use rail_scene::Level;
use rail_app::Scene;
use rail_camera::CamPose;
use rail_core::FixedTimestep;
use rail_input::ActionState;
use rail_fx::{BodyDef, BodyState, GoreSettings, GoreSystem};
use rail_math::{Mat4, Quat, Rng, Vec3};
use rail_physics::QueryFilter;
use rail_raster::{FrameParams, Shading};
use rail_ui::{Canvas, TextBuf};
use std::fmt::Write as _;

const ROWS: usize = 2;
const COLS: usize = 7;
const N: usize = ROWS * COLS;

#[derive(Clone, Copy)]
struct Target {
    pos: Vec3,
    yaw: f32,
    body: BodyState,
    hp: f32,
    fall: f32,
    dead_time: f32,
}

pub struct GoreScene {
    level: Level,
    def: BodyDef,
    meshes: HumanoidMeshes,
    targets: [Target; N],
    gore: GoreSystem,
    step: FixedTimestep,
    rng: Rng,
    eye: Vec3,
    aim: Vec3,
    shot_timer: f32,
    shots: u32,
    hits: u32,
    severs: u32,
    kills: u32,
    text: TextBuf<128>,
    pub budget_ms: f32,
    gore_ms: (f64, u32),
    bake_ms: (f64, u32),
    tracer: (Vec3, Vec3, f32),
}

impl GoreScene {
    pub fn new(budget_ms: f32) -> Self {
        let mut level = Level::new(20.0, 20.0, 1.0, Vec3::new(0.36, 0.36, 0.34), 96, 11);
        level.add_perimeter(3.0, Vec3::new(0.5, 0.5, 0.48));
        level.add_box(Vec3::new(0.0, 1.5, -14.0), Vec3::new(10.0, 1.5, 0.4), Vec3::new(0.45, 0.45, 0.5));
        level.finish();
        let def = crate::actors::humanoid_def();
        let meshes = HumanoidMeshes::new(&def, Vec3::new(0.85, 0.65, 0.5), Vec3::new(0.35, 0.42, 0.28), Vec3::new(0.25, 0.27, 0.3));
        let mut targets = [Target { pos: Vec3::ZERO, yaw: 0.0, body: BodyState::new(&def), hp: 100.0, fall: 0.0, dead_time: 0.0 }; N];
        for (i, t) in targets.iter_mut().enumerate() {
            let (r, c) = (i / COLS, i % COLS);
            t.pos = Vec3::new((c as f32 - (COLS as f32 - 1.0) * 0.5) * 2.2, 0.0, -5.0 - r as f32 * 4.0);
            t.yaw = 0.0;
        }
        Self {
            level,
            def,
            meshes,
            targets,
            gore: GoreSystem::new(GoreSettings { ground_y: 0.0, ..Default::default() }, 5),
            step: FixedTimestep::new(60.0, 5),
            rng: Rng::new(99),
            eye: Vec3::new(0.0, 1.6, 0.5),
            aim: Vec3::new(0.0, 0.0, -1.0),
            shot_timer: 0.0,
            shots: 0,
            hits: 0,
            severs: 0,
            kills: 0,
            text: TextBuf::new(),
            budget_ms,
            gore_ms: (0.0, 0),
            bake_ms: (0.0, 0),
            tracer: (Vec3::ZERO, Vec3::ZERO, 0.0),
        }
    }

    fn fire(&mut self) {
        // Pick a live target and a random part to aim at (with jitter).
        let alive: u32 = self.targets.iter().enumerate().filter(|(_, t)| t.hp > 0.0).fold(0, |m, (i, _)| m | 1 << i);
        if alive == 0 {
            return;
        }
        let mut idx = (self.rng.next_u32() as usize) % N;
        while alive & (1 << idx) == 0 {
            idx = (idx + 1) % N;
        }
        let t = self.targets[idx];
        let part = (self.rng.next_u32() as usize) % self.def.count;
        let aim_at = t.pos + self.def.parts[part].center + self.rng.in_unit_sphere() * 0.12;
        let o = self.eye;
        let d = (aim_at - o).normalize();
        self.aim = d;
        self.shots += 1;
        let wall = self.level.world.raycast(o, d, 100.0, QueryFilter::ALL).map_or(100.0, |h| h.t);
        let mut best: Option<(usize, usize, f32, Vec3)> = None;
        for (i, tg) in self.targets.iter().enumerate() {
            if tg.hp <= 0.0 {
                continue;
            }
            let rot = Quat::from_axis_angle(Vec3::Y, tg.yaw);
            if let Some((p, th, n)) = ray_vs_body(&self.def, &tg.body, tg.pos, rot, o, d, best.map_or(wall, |b| b.2)) {
                best = Some((i, p, th, n));
            }
        }
        let end_t = best.map_or(wall, |b| b.2);
        self.tracer = (o + d * 0.6, o + d * end_t, 0.05);
        let Some((i, part, th, n)) = best else { return };
        self.hits += 1;
        let hit_p = o + d * th;
        let tg = &mut self.targets[i];
        let r = tg.body.damage(&self.def, part, 28.0);
        tg.hp -= r.dealt;
        self.gore.blood_burst(hit_p, n * 0.4 + d, 0.8);
        self.gore.blood_burst(hit_p + d * 0.3, d, 0.5);
        if r.severed != 0 {
            self.severs += r.severed.count_ones();
            let rot = Quat::from_axis_angle(Vec3::Y, tg.yaw);
            self.gore.sever(&mut self.level.world, &self.def, r.severed, tg.pos, rot, Vec3::ZERO, d * 4.0, 0);
        }
        if (r.fatal || tg.hp <= 0.0) && tg.hp > -1e8 {
            tg.hp = -1e9;
            tg.dead_time = 0.0;
            self.kills += 1;
        }
    }
}

impl Scene for GoreScene {
    fn name(&self) -> &'static str {
        "gore"
    }

    fn update(&mut self, dt: f32, _input: &mut ActionState) {
        let steps = self.step.advance(dt);
        for _ in 0..steps {
            let h = self.step.dt;
            self.shot_timer -= h;
            if self.shot_timer <= 0.0 {
                self.shot_timer = 0.09;
                self.fire();
            }
            self.level.world.step(h);
            let t0 = std::time::Instant::now();
            self.gore.update(h, &mut self.level.world);
            for tg in self.targets.iter_mut() {
                let rot = Quat::from_axis_angle(Vec3::Y, tg.yaw);
                self.gore.bleed_body(&self.def, &mut tg.body, tg.pos, rot, h);
                if tg.hp <= 0.0 {
                    tg.fall = (tg.fall + h * 2.5).min(1.0);
                    tg.dead_time += h;
                    if tg.dead_time > 3.0 {
                        // Respawn in place: keeps the gore load steady.
                        tg.body = BodyState::new(&self.def);
                        tg.hp = 100.0;
                        tg.fall = 0.0;
                    }
                }
            }
            self.gore_ms.0 += t0.elapsed().as_secs_f64() * 1000.0;
            self.gore_ms.1 += 1;
            let t1 = std::time::Instant::now();
            let level = &mut self.level;
            self.gore.drain_splats(|s| {
                if s.normal.y > 0.7 && s.pos.y < 0.1 {
                    level.paint_floor(s.pos, s.radius.min(1.2), rail_fx::BLOOD_COLOR, 0.35);
                }
            });
            self.bake_ms.0 += t1.elapsed().as_secs_f64() * 1000.0;
            self.bake_ms.1 += 1;
        }
        self.tracer.2 -= dt;
    }

    fn render(&mut self, eng: &mut Engine) {
        let pose = CamPose { eye: self.eye, target: Vec3::new(0.0, 1.0, -7.0), fov: 70f32.to_radians() };
        let params = FrameParams { width: eng.fb.width(), height: eng.fb.height(), fog_start: 25.0, fog_end: 60.0, ..Default::default() };
        eng.r.begin_frame(&pose.view(), &pose.proj(eng.aspect(), 0.05, 100.0), params);
        for m in &self.level.floor {
            eng.r.draw_mesh(m, &Mat4::IDENTITY, Vec3::ONE, Shading::Vertex);
        }
        for m in &self.level.chunks {
            eng.r.draw_mesh(m, &Mat4::IDENTITY, Vec3::ONE, Shading::Flat);
        }
        for tg in &self.targets {
            let (body, _) = body_matrix(tg.pos, tg.yaw, tg.fall);
            draw_body(&mut eng.r, &self.meshes, &self.def, &tg.body, &body, 0.0, Vec3::ONE);
        }
        let props = self.level.world.props();
        for g in self.gore.gibs.iter() {
            let p = &props[g.prop.index as usize];
            let rot = p.prev_rot.slerp(p.rot, self.step.alpha());
            let pos = p.prev_pos.lerp(p.pos, self.step.alpha());
            let c = self.def.parts[g.mesh as usize].center;
            let m = Mat4::from_trs(pos, rot, Vec3::ONE) * Mat4::translation(-c);
            eng.r.draw_mesh(&self.meshes.parts[g.mesh as usize], &m, Vec3::new(1.0, 0.75, 0.75), Shading::Flat);
        }
        self.gore.render(&mut eng.r);
        if self.tracer.2 > 0.0 {
            let (a, b, _) = self.tracer;
            let side = (b - a).cross(Vec3::Y).normalize_or_zero() * 0.01;
            eng.r.draw_quad([a - side, b - side, b + side, a + side], Vec3::new(1.0, 0.9, 0.5), true);
        }
    }

    fn hud(&mut self, c: &mut Canvas) {
        let s = self.gore.stats();
        self.text.clear();
        let _ = write!(self.text, "GORE Q {:.2}  PARTICLES {}  DECALS {}  GIBS {}", s.quality, s.particles, s.decals, s.gibs);
        c.text_shadow(8, 8, 2, 0xffffff, self.text.as_str());
        self.text.clear();
        let _ = write!(self.text, "SHOTS {} HITS {} SEVERED {} KILLS {}", self.shots, self.hits, self.severs, self.kills);
        c.text_shadow(8, 22, 1, 0xc0c0c0, self.text.as_str());
    }

    fn observe_frame(&mut self, total_ms: f32) {
        self.gore.auto_adjust(total_ms, self.budget_ms);
    }

    fn report(&self) -> Option<String> {
        let s = self.gore.stats();
        let avg = |(a, n): (f64, u32)| if n > 0 { a / n as f64 } else { 0.0 };
        Some(format!(
            "gore: budget {:.2} ms -> quality {:.2} | live particles {} decals {} gibs {} | dropped particles {}\n\
             gore update {:.3} ms/step, floor bake {:.4} ms/step | shots {} hits {} severed {} kills {}",
            self.budget_ms,
            s.quality,
            s.particles,
            s.decals,
            s.gibs,
            s.dropped_particles,
            avg(self.gore_ms),
            avg(self.bake_ms),
            self.shots,
            self.hits,
            self.severs,
            self.kills
        ))
    }
}
