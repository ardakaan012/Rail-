//! Stage 2/3 scene: camera-mode test level with physics. Character
//! controller on a fixed 60 Hz step, pushable crates, tumbling debris,
//! dummies hidden outside the top-down vision cone.

use rail_app::Engine;
use rail_scene::Level;
use rail_app::Scene;
use rail_camera::{map_controls, CameraMode, CameraRig, ControlSettings, ViewIntent, VisionCone};
use rail_core::FixedTimestep;
use rail_input::{Action, ActionState};
use rail_math::{Mat4, Quat, Rng, Vec3};
use rail_physics::{CharacterController, MoveInput, MoveSettings, PropDesc};
use rail_raster::{FrameParams, Mesh, Shading};
use rail_ui::{Canvas, TextBuf};
use std::fmt::Write as _;
use std::time::Instant;

const DEBRIS: usize = 80;

pub struct TestScene {
    level: Level,
    unit_cube: Mesh,
    body: Mesh,
    head: Mesh,
    gun: Mesh,
    dummy: Mesh,
    dummies: Vec<Vec3>,
    rig: CameraRig,
    cone: VisionCone,
    controls: ControlSettings,
    player: CharacterController,
    step: FixedTimestep,
    intent: ViewIntent,
    alpha: f32,
    view: Mat4,
    proj: Mat4,
    text: TextBuf<96>,
    rng: Rng,
    time: f32,
    next_rain: f32,
    // frame-time buckets: [top-down, blending, first-person] (sum ms, count)
    buckets: [(f64, u32); 3],
    toggles: u32,
    physics_ms: (f64, u32),
}

impl TestScene {
    pub fn new() -> Self {
        let mut rng = Rng::new(7);
        let mut level = Level::new(30.0, 30.0, 2.0, Vec3::new(0.32, 0.34, 0.30), 128, 7);
        level.add_perimeter(3.0, Vec3::new(0.55, 0.52, 0.46));
        for i in 0..40 {
            let x = rng.range(-26.0, 26.0);
            let z = rng.range(-26.0, 26.0);
            if x.abs() < 5.0 && z.abs() < 5.0 || (x - 10.0).abs() < 5.0 && (z - 6.0).abs() < 4.0 {
                continue;
            }
            if i % 3 == 0 {
                level.add_box(Vec3::new(x, 2.0, z), Vec3::new(0.6, 2.0, 0.6), Vec3::new(0.45, 0.47, 0.52));
            } else {
                let s = rng.range(0.4, 0.9);
                level.add_box(Vec3::new(x, s, z), Vec3::splat(s), Vec3::new(0.62, 0.45, 0.26));
            }
        }
        level.add_ramp(Vec3::new(10.0, 0.0, 6.0), 0.0, 6.0, 4.0, 1.5, Vec3::new(0.5, 0.5, 0.42));
        // Stairs: 0.3 m steps.
        for k in 0..5 {
            let h = 0.15 + 0.15 * k as f32;
            level.add_box(Vec3::new(-10.0, h, -6.0 - k as f32 * 0.6), Vec3::new(1.5, h, 0.3), Vec3::new(0.5, 0.48, 0.44));
        }
        level.finish();

        // Pushable crates.
        for k in 0..12 {
            let p = Vec3::new(-4.0 + (k % 4) as f32 * 1.6, 0.45, 6.0 + (k / 4) as f32 * 1.6);
            level.world.spawn_prop(
                &PropDesc {
                    pos: p,
                    half: Vec3::splat(0.45),
                    lock_rotation: true,
                    solid_to_characters: true,
                    mass: 25.0,
                    friction: 0.6,
                    user: 1,
                    ..Default::default()
                },
                false,
            );
        }

        let mut dummies = Vec::new();
        for _ in 0..12 {
            dummies.push(Vec3::new(rng.range(-24.0, 24.0), 0.0, rng.range(-24.0, 24.0)));
        }
        Self {
            level,
            unit_cube: Mesh::cuboid(Vec3::ONE, Vec3::ONE),
            body: Mesh::cuboid(Vec3::new(0.32, 0.55, 0.2), Vec3::new(0.25, 0.45, 0.32)),
            head: Mesh::cuboid(Vec3::splat(0.17), Vec3::new(0.85, 0.7, 0.55)),
            gun: Mesh::cuboid(Vec3::new(0.04, 0.05, 0.35), Vec3::new(0.12, 0.12, 0.13)),
            dummy: Mesh::cuboid(Vec3::new(0.3, 0.9, 0.2), Vec3::new(0.75, 0.2, 0.18)),
            dummies,
            rig: CameraRig::new(CameraMode::TopDown),
            cone: VisionCone::default(),
            controls: ControlSettings::default(),
            player: CharacterController::new(Vec3::ZERO, MoveSettings::default()),
            step: FixedTimestep::new(60.0, 5),
            intent: ViewIntent::default(),
            alpha: 0.0,
            view: Mat4::IDENTITY,
            proj: Mat4::IDENTITY,
            text: TextBuf::new(),
            rng,
            time: 0.0,
            next_rain: 0.5,
            buckets: [(0.0, 0); 3],
            toggles: 0,
            physics_ms: (0.0, 0),
        }
    }

    fn bucket(&self) -> usize {
        if self.rig.is_blending() {
            1
        } else if self.rig.mode == CameraMode::FirstPerson {
            2
        } else {
            0
        }
    }

    /// Drop a burst of tumbling debris (recycles the oldest when the pool is full).
    fn rain_debris(&mut self) {
        for _ in 0..DEBRIS / 4 {
            let p = Vec3::new(self.rng.range(-8.0, 8.0), self.rng.range(4.0, 9.0), self.rng.range(-8.0, 8.0));
            let s = self.rng.range(0.12, 0.3);
            self.level.world.spawn_prop(
                &PropDesc {
                    pos: p,
                    half: Vec3::new(s, s * 0.6, s * 1.4),
                    rot: Quat::from_axis_angle(self.rng.in_unit_sphere() + Vec3::Y, self.rng.range(0.0, 3.0)),
                    vel: Vec3::new(self.rng.range(-3.0, 3.0), 0.0, self.rng.range(-3.0, 3.0)),
                    ang_vel: self.rng.in_unit_sphere() * 8.0,
                    mass: 2.0,
                    restitution: 0.35,
                    user: 2,
                    ..Default::default()
                },
                true,
            );
        }
    }
}

impl Scene for TestScene {
    fn name(&self) -> &'static str {
        "test"
    }

    /// First-person look captures the mouse so it cannot leave the window.
    fn wants_cursor_grab(&self) -> bool {
        self.rig.mode == CameraMode::FirstPerson
    }

    fn update(&mut self, dt: f32, input: &mut ActionState) {
        if input.take_pressed(Action::TOGGLE_CAMERA) {
            self.rig.toggle();
            self.toggles += 1;
        }
        self.rig.update(dt);
        let feet = self.player.render_pos(self.alpha);
        self.intent = map_controls(&mut self.rig, input, feet, &self.view, &self.proj, dt, &self.controls);
        self.time += dt;
        if self.time > self.next_rain {
            self.next_rain += 3.0;
            self.rain_debris();
        }
        let t0 = Instant::now();
        let steps = self.step.advance(dt);
        let mi = MoveInput {
            wish_dir: self.intent.move_dir,
            sprint: self.intent.sprint,
            jump: self.intent.jump,
            crouch: self.intent.crouch,
        };
        for _ in 0..steps {
            self.player.step(&mut self.level.world, &mi, self.step.dt);
            self.level.world.step(self.step.dt);
        }
        self.alpha = self.step.alpha();
        self.physics_ms.0 += t0.elapsed().as_secs_f64() * 1000.0;
        self.physics_ms.1 += 1;
    }

    fn render(&mut self, eng: &mut Engine) {
        let feet = self.player.render_pos(self.alpha);
        let pose = self.rig.pose(feet, self.intent.aim_point);
        self.view = pose.view();
        self.proj = pose.proj(eng.aspect(), 0.05, 120.0);
        let params = FrameParams {
            width: eng.fb.width(),
            height: eng.fb.height(),
            fog_start: 28.0,
            fog_end: 70.0,
            visibility: self.rig.vision(feet, &self.cone).map(cone_to_mask),
            ..Default::default()
        };
        eng.r.begin_frame(&self.view, &self.proj, params);
        for m in &self.level.floor {
            eng.r.draw_mesh(m, &Mat4::IDENTITY, Vec3::ONE, Shading::Vertex);
        }
        for m in &self.level.chunks {
            eng.r.draw_mesh(m, &Mat4::IDENTITY, Vec3::ONE, Shading::Flat);
        }
        for p in self.level.world.props().iter().filter(|p| p.alive) {
            let pos = p.prev_pos.lerp(p.pos, self.alpha);
            let rot = if p.lock_rotation { Quat::IDENTITY } else { p.prev_rot.slerp(p.rot, self.alpha) };
            let tint = if p.user == 1 { Vec3::new(0.62, 0.45, 0.26) } else { Vec3::new(0.5, 0.52, 0.56) };
            eng.r.draw_mesh(&self.unit_cube, &Mat4::from_trs(pos, rot, p.half), tint, Shading::Flat);
        }
        let fps = self.rig.eased() > 0.5;
        let facing = self.rig.facing();
        for d in &self.dummies {
            if fps || self.cone.contains(feet, facing, *d) {
                eng.r.draw_mesh(&self.dummy, &Mat4::translation(*d + Vec3::new(0.0, 0.9, 0.0)), Vec3::ONE, Shading::Flat);
            }
        }
        let q = Quat::from_axis_angle(Vec3::Y, self.rig.yaw);
        let at = |off: Vec3| Mat4::from_trs(feet + q.rotate(off), q, Vec3::ONE);
        if self.rig.eased() < 0.85 {
            let crouch = if self.player.crouched { -0.35 } else { 0.0 };
            eng.r.draw_mesh(&self.body, &at(Vec3::new(0.0, 0.95 + crouch, 0.0)), Vec3::ONE, Shading::Flat);
            eng.r.draw_mesh(&self.head, &at(Vec3::new(0.0, 1.68 + crouch, 0.0)), Vec3::ONE, Shading::Flat);
            eng.r.draw_mesh(&self.gun, &at(Vec3::new(0.28, 1.25 + crouch, -0.4)), Vec3::ONE, Shading::Flat);
        } else {
            let qv = Quat::from_yaw_pitch(self.rig.yaw, self.rig.pitch);
            let m = Mat4::from_trs(pose.eye + qv.rotate(Vec3::new(0.2, -0.2, -0.6)), qv, Vec3::splat(0.7));
            eng.r.draw_mesh(&self.gun, &m, Vec3::splat(2.5), Shading::Vertex);
        }
    }

    fn hud(&mut self, c: &mut Canvas) {
        let mode = match self.rig.mode {
            CameraMode::TopDown => "TOP-DOWN",
            CameraMode::FirstPerson => "FIRST PERSON",
        };
        self.text.clear();
        let _ = write!(self.text, "CAMERA {} BLEND {:3.0}%", mode, self.rig.blend() * 100.0);
        c.text_shadow(8, 8, 2, 0xffffff, self.text.as_str());
        self.text.clear();
        let s = self.level.world.stats;
        let v = Vec3::new(self.player.vel.x, 0.0, self.player.vel.z).length();
        let _ = write!(
            self.text,
            "SPEED {:.1} {} PROPS {}/{} AWAKE",
            v,
            if self.player.on_ground { "GROUND" } else { "AIR" },
            s.props_awake,
            s.props_alive
        );
        c.text_shadow(8, 22, 1, 0xc0c0c0, self.text.as_str());
        c.text_shadow(8, 30, 1, 0xa0a0a0, "V/TAB CAMERA  WASD MOVE  SPACE JUMP  C CROUCH  SHIFT SPRINT  F3 STATS");
        if self.rig.eased() > 0.5 {
            let (cx, cy) = (c.w as i32 / 2, c.h as i32 / 2);
            c.fill_rect(cx - 6, cy, 4, 1, 0xffffff);
            c.fill_rect(cx + 3, cy, 4, 1, 0xffffff);
            c.fill_rect(cx, cy - 6, 1, 4, 0xffffff);
            c.fill_rect(cx, cy + 3, 1, 4, 0xffffff);
        }
    }

    fn observe_frame(&mut self, total_ms: f32) {
        let b = self.bucket();
        self.buckets[b].0 += total_ms as f64;
        self.buckets[b].1 += 1;
    }

    fn report(&self) -> Option<String> {
        let avg = |(s, n): (f64, u32)| if n > 0 { s / n as f64 } else { 0.0 };
        let mut rig = CameraRig::new(CameraMode::TopDown);
        let t = Instant::now();
        let mut acc = 0.0f32;
        for i in 0..1_000_000u32 {
            if i % 24 == 0 {
                rig.toggle();
            }
            rig.update(1.0 / 60.0);
            acc += std::hint::black_box(rig.pose(Vec3::new(i as f32 * 1e-6, 0.0, 0.0), Vec3::ZERO)).fov;
        }
        let ns = t.elapsed().as_nanos() as f64 / 1e6;
        let s = self.level.world.stats;
        Some(format!(
            "camera buckets (avg total ms): top-down {:.3} ({} fr) | blending {:.3} ({} fr) | first-person {:.3} ({} fr)\n\
             toggles: {}  rig toggle+update+pose: {:.1} ns/call (checksum {:.1})\n\
             physics: {:.3} ms/frame avg (player + {} props, {} awake at end, {} prop contacts)\n\
             player end: pos ({:.2}, {:.2}, {:.2}) on_ground {}",
            avg(self.buckets[0]),
            self.buckets[0].1,
            avg(self.buckets[1]),
            self.buckets[1].1,
            avg(self.buckets[2]),
            self.buckets[2].1,
            self.toggles,
            ns,
            acc % 10.0,
            avg(self.physics_ms),
            s.props_alive,
            s.props_awake,
            s.prop_contacts,
            self.player.pos.x,
            self.player.pos.y,
            self.player.pos.z,
            self.player.on_ground,
        ))
    }
}

/// Camera view cone -> software rasterizer visibility mask.
fn cone_to_mask(c: rail_camera::ConeMask) -> rail_raster::VisibilityMask {
    rail_raster::VisibilityMask {
        origin: c.origin,
        dir: c.dir,
        cos_half_angle: c.cos_half_angle,
        range: c.range,
        near_radius: c.near_radius,
        dim: c.dim,
    }
}

/// Headless input script for the test scene.
pub fn script(frame: u64, raw: &mut rail_input::RawInput) {
    use rail_input::Key;
    raw.clear_keys();
    let f = frame % 600;
    raw.set(Key::W, f < 280 || (420..520).contains(&f));
    raw.set(Key::A, (300..420).contains(&f));
    raw.set(Key::Q, f < 90);
    raw.set(Key::G, (130..260).contains(&f));
    raw.set(Key::Space, matches!(f, 150..=152 | 350..=352));
    raw.set(Key::Shift, (200..280).contains(&f));
    // Toggles: enter FPS at 90, back to top-down at 300, then a quick
    // double-toggle at 430/440 (reversal mid-blend), then FPS again at 520.
    raw.set(Key::V, matches!(f, 90 | 300 | 430 | 440 | 520));
}
