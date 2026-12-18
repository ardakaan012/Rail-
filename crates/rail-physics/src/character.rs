//! Source/Quake-style character movement on top of box sweeps.
//!
//! - Ground friction with stop speed, ground and air acceleration (air
//!   strafing works the Quake way).
//! - Collide-and-slide against up to 5 planes per move, crease handling.
//! - Step-up (stairs, small ledges) tried only when the plain move is blocked.
//! - Ground snapping when walking down slopes and stairs.
//! - Walkable slope limit: steeper surfaces act as walls while grounded and
//!   make the character slide when airborne.
//! - Crouch with headroom check. Pushes props it walks into.

use crate::world::{HitKind, PhysicsWorld, QueryFilter};
use rail_math::Vec3;

const SKIN: f32 = 0.004;

#[derive(Clone, Copy, Debug)]
pub struct MoveSettings {
    /// Standing half extents.
    pub half: Vec3,
    pub crouch_half_y: f32,
    pub walk_speed: f32,
    pub sprint_speed: f32,
    pub crouch_speed: f32,
    pub accelerate: f32,
    pub air_accelerate: f32,
    /// Max wish speed while airborne (Quake's 30 units ≈ 0.76 m/s).
    pub air_speed_cap: f32,
    pub friction: f32,
    pub stop_speed: f32,
    pub jump_speed: f32,
    pub step_height: f32,
    /// cos(max walkable slope). 0.7 ≈ 45.6°, as in Source.
    pub max_slope_cos: f32,
    /// Fraction of character speed transferred to pushed props.
    pub push_strength: f32,
}

impl Default for MoveSettings {
    fn default() -> Self {
        Self {
            half: Vec3::new(0.3, 0.9, 0.3),
            crouch_half_y: 0.55,
            walk_speed: 4.5,
            sprint_speed: 7.0,
            crouch_speed: 2.2,
            accelerate: 10.0,
            air_accelerate: 10.0,
            air_speed_cap: 0.8,
            friction: 6.0,
            stop_speed: 1.5,
            jump_speed: 6.3,
            step_height: 0.45,
            max_slope_cos: 0.7,
            push_strength: 0.8,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct MoveInput {
    /// World XZ wish direction (length 0..1).
    pub wish_dir: Vec3,
    pub sprint: bool,
    pub jump: bool,
    pub crouch: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct CharacterController {
    /// Feet position (bottom centre of the box).
    pub pos: Vec3,
    pub prev_pos: Vec3,
    pub vel: Vec3,
    pub on_ground: bool,
    pub ground_normal: Vec3,
    pub crouched: bool,
    pub settings: MoveSettings,
    /// Downward speed at the last landing (fall damage, sounds).
    pub landed_speed: f32,
    pub stepped: bool,
    jump_held: bool,
    touched: [u32; 4],
    n_touched: usize,
}

impl CharacterController {
    pub fn new(pos: Vec3, settings: MoveSettings) -> Self {
        Self {
            pos,
            prev_pos: pos,
            vel: Vec3::ZERO,
            on_ground: false,
            ground_normal: Vec3::Y,
            crouched: false,
            settings,
            landed_speed: 0.0,
            stepped: false,
            jump_held: false,
            touched: [0; 4],
            n_touched: 0,
        }
    }

    pub fn half(&self) -> Vec3 {
        let h = self.settings.half;
        if self.crouched {
            Vec3::new(h.x, self.settings.crouch_half_y, h.z)
        } else {
            h
        }
    }

    pub fn center(&self) -> Vec3 {
        self.pos + Vec3::new(0.0, self.half().y, 0.0)
    }

    pub fn height(&self) -> f32 {
        self.half().y * 2.0
    }

    /// Interpolated feet position for rendering.
    pub fn render_pos(&self, alpha: f32) -> Vec3 {
        self.prev_pos.lerp(self.pos, alpha)
    }

    pub fn teleport(&mut self, pos: Vec3) {
        self.pos = pos;
        self.prev_pos = pos;
        self.vel = Vec3::ZERO;
    }

    /// One fixed step.
    pub fn step(&mut self, world: &mut PhysicsWorld, input: &MoveInput, dt: f32) {
        self.prev_pos = self.pos;
        self.n_touched = 0;
        self.landed_speed = 0.0;
        self.stepped = false;
        self.update_crouch(world, input.crouch);
        self.categorize(world);

        if input.jump && !self.jump_held && self.on_ground && !self.crouched {
            self.vel.y = self.settings.jump_speed;
            self.on_ground = false;
        }
        self.jump_held = input.jump;

        let s = self.settings;
        if self.on_ground {
            self.apply_friction(dt);
        }
        let base = if self.crouched {
            s.crouch_speed
        } else if input.sprint {
            s.sprint_speed
        } else {
            s.walk_speed
        };
        let wish_len = input.wish_dir.length().min(1.0);
        let wish_dir = input.wish_dir.normalize_or_zero();
        if self.on_ground {
            // Accelerate along the ground plane (Q3), so slopes don't slow you down.
            let dir = wish_dir.reject(self.ground_normal).normalize_or_zero();
            self.accelerate(dir, base * wish_len, s.accelerate, dt);
        } else {
            self.accelerate(wish_dir, (base * wish_len).min(s.air_speed_cap), s.air_accelerate, dt);
            // Air accel is capped on wish speed, not on total speed (strafing).
        }

        let was_on_ground = self.on_ground;
        let fall_speed = -self.vel.y;
        if self.on_ground {
            // Q3-style: move along the ground plane at full speed (no slowdown on slopes).
            let speed = self.vel.length();
            self.vel = self.vel.reject(self.ground_normal).normalize_or_zero() * speed;
            self.walk_move(world, dt);
        } else {
            self.vel.y -= world.gravity * dt;
            let (c, v, _) = self.slide_move(world, self.center(), self.vel, dt, false);
            self.set_center(c);
            self.vel = v;
        }
        self.categorize(world);
        if !was_on_ground && self.on_ground {
            self.landed_speed = fall_speed.max(-self.vel.y).max(0.0);
        }
        self.push_touched(world);
    }

    fn set_center(&mut self, c: Vec3) {
        self.pos = c - Vec3::new(0.0, self.half().y, 0.0);
    }

    fn update_crouch(&mut self, world: &PhysicsWorld, want: bool) {
        if want && !self.crouched {
            self.crouched = true;
        } else if !want && self.crouched {
            let h = self.settings.half;
            let c = self.pos + Vec3::new(0.0, h.y + SKIN, 0.0);
            if !world.overlaps_box(c, h, QueryFilter::CHARACTER) {
                self.crouched = false;
            }
        }
    }

    fn categorize(&mut self, world: &PhysicsWorld) {
        if self.vel.y > 2.5 {
            self.on_ground = false;
            return;
        }
        let probe = Vec3::new(0.0, -0.06, 0.0);
        match world.sweep_box(self.center(), self.half(), probe, QueryFilter::CHARACTER) {
            Some(h) if h.normal.y >= self.settings.max_slope_cos => {
                self.on_ground = true;
                self.ground_normal = h.normal;
                let drop = (0.06 * h.t - SKIN).max(0.0);
                self.pos.y -= drop;
                if self.vel.y < 0.0 {
                    self.vel.y = 0.0;
                }
            }
            _ => self.on_ground = false,
        }
    }

    fn apply_friction(&mut self, dt: f32) {
        let s = &self.settings;
        let speed = Vec3::new(self.vel.x, 0.0, self.vel.z).length();
        if speed < 1e-4 {
            self.vel.x = 0.0;
            self.vel.z = 0.0;
            return;
        }
        let control = speed.max(s.stop_speed);
        let new_speed = (speed - control * s.friction * dt).max(0.0);
        let k = new_speed / speed;
        self.vel *= k;
    }

    fn accelerate(&mut self, dir: Vec3, wish_speed: f32, accel: f32, dt: f32) {
        if wish_speed <= 0.0 {
            return;
        }
        let current = self.vel.dot(dir);
        let add = wish_speed - current;
        if add <= 0.0 {
            return;
        }
        // Accel scales with the *uncapped* target in Quake; use walk speed as base.
        let step = (accel * dt * wish_speed.max(self.settings.walk_speed)).min(add);
        self.vel += dir * step;
    }

    fn walk_move(&mut self, world: &PhysicsWorld, dt: f32) {
        let s = self.settings;
        let start_c = self.center();
        let start_v = self.vel;
        let (c1, v1, blocked) = self.slide_move(world, start_c, start_v, dt, true);
        let mut c = c1;
        let mut v = v1;
        if blocked {
            // Try stepping up: lift, move, drop.
            let h = self.half();
            let up = Vec3::new(0.0, s.step_height, 0.0);
            let lift = world.sweep_box(start_c, h, up, QueryFilter::CHARACTER).map_or(1.0, |hit| hit.t);
            let up_c = start_c + up * (lift - SKIN / s.step_height).max(0.0);
            let (c2, v2, _) = self.slide_move(world, up_c, start_v, dt, true);
            let down = Vec3::new(0.0, -(s.step_height + 0.05), 0.0);
            if let Some(hit) = world.sweep_box(c2, h, down, QueryFilter::CHARACTER) {
                if hit.normal.y >= s.max_slope_cos {
                    let landed = c2 + down * (hit.t - SKIN / down.length()).max(0.0);
                    let d1 = Vec3::new(c1.x - start_c.x, 0.0, c1.z - start_c.z).length_sq();
                    let d2 = Vec3::new(landed.x - start_c.x, 0.0, landed.z - start_c.z).length_sq();
                    if d2 > d1 + 1e-6 {
                        c = landed;
                        v = Vec3::new(v2.x, 0.0, v2.z);
                        self.stepped = landed.y > start_c.y + 0.02;
                    }
                }
            }
        }
        // Stick to the ground when walking down slopes / steps.
        let down = Vec3::new(0.0, -s.step_height, 0.0);
        if let Some(hit) = world.sweep_box(c, self.half(), down, QueryFilter::CHARACTER) {
            if hit.normal.y >= s.max_slope_cos {
                c += down * (hit.t - SKIN / s.step_height).max(0.0);
            }
        }
        self.set_center(c);
        self.vel = v;
    }

    /// Collide-and-slide. Returns (centre, velocity, hit a non-walkable surface).
    fn slide_move(&mut self, world: &PhysicsWorld, mut c: Vec3, mut v: Vec3, dt: f32, grounded: bool) -> (Vec3, Vec3, bool) {
        let h = self.half();
        let orig = v;
        let mut planes = [Vec3::ZERO; 5];
        let mut np = 0;
        let mut time_left = dt;
        let mut blocked = false;
        for _ in 0..4 {
            let delta = v * time_left;
            let len = delta.length();
            if len < 1e-6 {
                break;
            }
            let Some(hit) = world.sweep_box(c, h, delta, QueryFilter::CHARACTER) else {
                c += delta;
                break;
            };
            let mt = (hit.t - SKIN / len).max(0.0);
            c += delta * mt;
            time_left *= 1.0 - hit.t;
            if let HitKind::Prop(id) = hit.kind {
                if self.n_touched < self.touched.len() {
                    self.touched[self.n_touched] = id;
                    self.n_touched += 1;
                }
            }
            let mut n = hit.normal;
            if n.y < self.settings.max_slope_cos {
                blocked = true;
                if grounded && n.y > -0.01 {
                    // Steep slopes are walls while walking.
                    let flat = Vec3::new(n.x, 0.0, n.z).normalize_or_zero();
                    if flat.length_sq() > 0.0 {
                        n = flat;
                    }
                }
            }
            if np == planes.len() {
                v = Vec3::ZERO;
                break;
            }
            planes[np] = n;
            np += 1;
            let mut found = false;
            for i in 0..np {
                let nv = v - planes[i] * v.dot(planes[i]);
                if (0..np).all(|j| j == i || nv.dot(planes[j]) >= -1e-4) {
                    v = nv;
                    found = true;
                    break;
                }
            }
            if !found {
                if np == 2 {
                    let dir = planes[0].cross(planes[1]).normalize_or_zero();
                    v = dir * dir.dot(v);
                } else {
                    v = Vec3::ZERO;
                    break;
                }
            }
            if v.dot(orig) <= 0.0 {
                v = Vec3::ZERO;
                break;
            }
        }
        (c, v, blocked)
    }

    fn push_touched(&mut self, world: &mut PhysicsWorld) {
        let speed = Vec3::new(self.vel.x, 0.0, self.vel.z);
        for k in 0..self.n_touched {
            let id = self.touched[k];
            let Some(p) = world.props().get(id as usize).copied() else { continue };
            let to = Vec3::new(p.pos.x - self.pos.x, 0.0, p.pos.z - self.pos.z).normalize_or_zero();
            // Use the intended direction even though our velocity got clipped.
            let target = self.settings.walk_speed * self.settings.push_strength;
            let along = p.vel.dot(to);
            let mut dir_push = to;
            if speed.length_sq() > 0.01 {
                dir_push = (to + speed.normalize_or_zero()).normalize_or_zero();
            }
            if along < target {
                world.push_prop(id, dir_push * ((target - along) * 0.25), Vec3::ZERO);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shapes::Obb;
    use crate::world::{PropDesc, Shape};
    use rail_math::Quat;

    const DT: f32 = 1.0 / 60.0;

    fn world() -> PhysicsWorld {
        let mut w = PhysicsWorld::new(16);
        w.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(50.0, 0.5, 50.0), 0); // floor
        w.add_box(Vec3::new(10.0, 2.0, 0.0), Vec3::new(0.5, 2.0, 50.0), 0); // wall at x = 9.5
        w.add_box(Vec3::new(0.0, 0.15, -5.0), Vec3::new(3.0, 0.15, 0.5), 0); // 0.3 step
        w.add_box(Vec3::new(0.0, 0.3, -10.0), Vec3::new(3.0, 0.3, 0.5), 0); // 0.6 ledge
        // 25° ramp rising toward +Z, centred at z = 8.
        let a = 25f32.to_radians();
        w.add_static(Shape::Obb(Obb::new(Vec3::new(-6.0, 0.0, 8.0), Vec3::new(1.5, 0.5, 4.0), Quat::from_axis_angle(Vec3::X, -a))), 0);
        // 60° slope rising toward -X.
        let b = 60f32.to_radians();
        w.add_static(Shape::Obb(Obb::new(Vec3::new(-15.0, 0.0, 0.0), Vec3::new(3.0, 0.5, 3.0), Quat::from_axis_angle(Vec3::Z, -b))), 0);
        w.finalize_statics();
        w
    }

    fn run(c: &mut CharacterController, w: &mut PhysicsWorld, input: MoveInput, steps: usize) {
        for _ in 0..steps {
            c.step(w, &input, DT);
        }
    }

    fn walk(dir: Vec3) -> MoveInput {
        MoveInput { wish_dir: dir, ..Default::default() }
    }

    #[test]
    fn falls_and_lands() {
        let mut w = world();
        let mut c = CharacterController::new(Vec3::new(0.0, 3.0, 0.0), MoveSettings::default());
        run(&mut c, &mut w, MoveInput::default(), 120);
        assert!(c.on_ground);
        assert!(c.pos.y.abs() < 0.02, "{}", c.pos.y);
    }

    #[test]
    fn reaches_walk_speed_and_friction_stops() {
        let mut w = world();
        let mut c = CharacterController::new(Vec3::ZERO, MoveSettings::default());
        run(&mut c, &mut w, walk(Vec3::new(0.0, 0.0, 1.0)), 60);
        let v = Vec3::new(c.vel.x, 0.0, c.vel.z).length();
        assert!((v - 4.5).abs() < 0.05, "{v}");
        run(&mut c, &mut w, MoveInput::default(), 30);
        assert!(c.vel.length() < 1e-3);
    }

    #[test]
    fn wall_stops_and_slides() {
        let mut w = world();
        let mut c = CharacterController::new(Vec3::new(8.0, 0.0, 0.0), MoveSettings::default());
        run(&mut c, &mut w, walk(Vec3::new(1.0, 0.0, 1.0)), 120);
        assert!(c.pos.x <= 9.5 - 0.3 + 1e-3, "x {}", c.pos.x);
        assert!(c.pos.z > 3.0, "slid along wall: z {}", c.pos.z);
    }

    #[test]
    fn steps_up_low_step_but_not_high_ledge() {
        let mut w = world();
        let mut c = CharacterController::new(Vec3::new(0.0, 0.0, -2.0), MoveSettings::default());
        run(&mut c, &mut w, walk(Vec3::new(0.0, 0.0, -1.0)), 60);
        assert!(c.pos.z < -5.5, "crossed the 0.3 m step: z {}", c.pos.z);
        let mut c = CharacterController::new(Vec3::new(0.0, 0.0, -7.0), MoveSettings::default());
        run(&mut c, &mut w, walk(Vec3::new(0.0, 0.0, -1.0)), 60);
        assert!(c.pos.z > -9.5 + 0.3 - 1e-3 && c.pos.y < 0.05, "blocked by 0.6 m ledge: {:?}", c.pos);
    }

    #[test]
    fn walks_up_walkable_ramp() {
        let mut w = world();
        let mut c = CharacterController::new(Vec3::new(-6.0, 0.0, 2.5), MoveSettings::default());
        run(&mut c, &mut w, walk(Vec3::new(0.0, 0.0, 1.0)), 110);
        assert!(c.pos.y > 1.2, "climbed: {:?}", c.pos);
        assert!(c.on_ground);
        let hs = Vec3::new(c.vel.x, 0.0, c.vel.z).length();
        assert!(hs > 3.8, "no big slowdown on a 25° ramp: {hs}");
    }

    #[test]
    fn cannot_climb_steep_slope() {
        let mut w = world();
        let mut c = CharacterController::new(Vec3::new(-10.0, 0.0, 0.0), MoveSettings::default());
        run(&mut c, &mut w, walk(Vec3::new(-1.0, 0.0, 0.0)), 180);
        assert!(c.pos.y < 0.6, "should not climb 60°: {:?}", c.pos);
    }

    #[test]
    fn jump_height_matches_ballistics() {
        let mut w = world();
        let mut c = CharacterController::new(Vec3::ZERO, MoveSettings::default());
        run(&mut c, &mut w, MoveInput::default(), 5);
        let mut peak: f32 = 0.0;
        c.step(&mut w, &MoveInput { jump: true, ..Default::default() }, DT);
        for _ in 0..90 {
            c.step(&mut w, &MoveInput { jump: true, ..Default::default() }, DT);
            peak = peak.max(c.pos.y);
        }
        let expect = 6.3f32 * 6.3 / (2.0 * 20.0);
        assert!((peak - expect).abs() < 0.12, "peak {peak} expect {expect}");
        assert!(c.on_ground, "no auto-bhop while holding jump");
    }

    #[test]
    fn crouch_needs_headroom() {
        let mut w = PhysicsWorld::new(4);
        w.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(50.0, 0.5, 50.0), 0);
        w.add_box(Vec3::new(0.0, 1.6, 0.0), Vec3::new(2.0, 0.2, 2.0), 0); // ceiling at 1.4
        w.finalize_statics();
        let mut c = CharacterController::new(Vec3::new(0.0, 0.0, 0.0), MoveSettings::default());
        c.crouched = true;
        run(&mut c, &mut w, MoveInput::default(), 10);
        assert!(c.crouched, "can't stand under a 1.4 m ceiling");
    }

    #[test]
    fn pushes_crates() {
        let mut w = world();
        let id = w
            .spawn_prop(
                &PropDesc { pos: Vec3::new(0.0, 0.4, 3.0), half: Vec3::splat(0.4), lock_rotation: true, solid_to_characters: true, ..Default::default() },
                false,
            )
            .unwrap();
        let mut c = CharacterController::new(Vec3::new(0.0, 0.0, 0.0), MoveSettings::default());
        for _ in 0..120 {
            c.step(&mut w, &walk(Vec3::new(0.0, 0.0, 1.0)), DT);
            w.step(DT);
        }
        let p = w.prop(id).unwrap();
        assert!(p.pos.z > 4.0, "crate pushed: {:?}", p.pos);
        assert!(c.pos.z < p.pos.z - 0.6, "character stays behind the crate");
    }
}
