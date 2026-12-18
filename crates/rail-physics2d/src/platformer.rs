//! Platformer character controller: a kinematic box moved with
//! axis-separated sweeps against the world's solid bodies (move-and-slide),
//! with coyote time, jump buffering, variable jump height, terminal fall
//! speed and ceiling bumps. Deterministic at a fixed timestep.

use crate::world::{BodyId, World2D};
use rail_math::Vec2;

#[derive(Clone, Copy, Debug)]
pub struct PlatformerSettings {
    pub run_speed: f32,
    pub ground_accel: f32,
    pub air_accel: f32,
    pub gravity: f32,
    /// Extra gravity multiplier while rising with jump released (short hops).
    pub jump_cut: f32,
    pub jump_speed: f32,
    pub max_fall: f32,
    pub coyote_time: f32,
    pub jump_buffer: f32,
    /// Layers that block the character.
    pub solid_mask: u32,
}

impl Default for PlatformerSettings {
    fn default() -> Self {
        Self {
            run_speed: 7.0,
            ground_accel: 60.0,
            air_accel: 30.0,
            gravity: 40.0,
            jump_cut: 2.5,
            jump_speed: 14.0,
            max_fall: 22.0,
            coyote_time: 0.1,
            jump_buffer: 0.12,
            solid_mask: u32::MAX,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PlatformerInput {
    /// -1..1
    pub move_x: f32,
    pub jump_pressed: bool,
    pub jump_held: bool,
}

#[derive(Clone, Copy, Debug)]
pub struct PlatformerController {
    pub pos: Vec2,
    pub prev_pos: Vec2,
    pub vel: Vec2,
    pub half: Vec2,
    pub on_ground: bool,
    pub hit_ceiling: bool,
    pub hit_wall: bool,
    pub facing: f32,
    pub settings: PlatformerSettings,
    coyote: f32,
    buffer: f32,
    jumping: bool,
    /// The controller's own body in the world (ignored by its sweeps), if any.
    pub body: Option<BodyId>,
}

impl PlatformerController {
    pub fn new(pos: Vec2, half: Vec2, settings: PlatformerSettings) -> Self {
        Self {
            pos,
            prev_pos: pos,
            vel: Vec2::ZERO,
            half,
            on_ground: false,
            hit_ceiling: false,
            hit_wall: false,
            facing: 1.0,
            settings,
            coyote: 0.0,
            buffer: 0.0,
            jumping: false,
            body: None,
        }
    }

    pub fn render_pos(&self, alpha: f32) -> Vec2 {
        self.prev_pos.lerp(self.pos, alpha)
    }

    /// Move along one axis by `delta`, stopping at the first blocking body.
    /// Binary-searches the free distance (robust for any shape mix).
    fn move_axis(&mut self, w: &World2D, delta: Vec2) -> bool {
        let m = self.settings.solid_mask;
        let target = self.pos + delta;
        if w.box_free(target, self.half, m, self.body) {
            self.pos = target;
            return false;
        }
        let (mut lo, mut hi) = (0.0f32, 1.0f32);
        for _ in 0..12 {
            let mid = (lo + hi) * 0.5;
            if w.box_free(self.pos + delta * mid, self.half, m, self.body) {
                lo = mid;
            } else {
                hi = mid;
            }
        }
        self.pos += delta * lo;
        true
    }

    /// If something moved into the character, push it out to the nearest
    /// free spot (up first, then sideways, then down) instead of sticking.
    fn depenetrate(&mut self, w: &World2D) {
        let m = self.settings.solid_mask;
        if w.box_free(self.pos, self.half, m, self.body) {
            return;
        }
        for k in 1..=40 {
            let d = k as f32 * 0.05;
            for off in [Vec2::new(0.0, d), Vec2::new(-d, 0.0), Vec2::new(d, 0.0), Vec2::new(0.0, -d)] {
                if w.box_free(self.pos + off, self.half, m, self.body) {
                    self.pos += off;
                    return;
                }
            }
        }
    }

    pub fn step(&mut self, w: &World2D, input: PlatformerInput, dt: f32) {
        let s = self.settings;
        self.prev_pos = self.pos;
        self.depenetrate(w);
        // Horizontal.
        let target = input.move_x.clamp(-1.0, 1.0) * s.run_speed;
        let accel = if self.on_ground { s.ground_accel } else { s.air_accel };
        let dv = (target - self.vel.x).clamp(-accel * dt, accel * dt);
        self.vel.x += dv;
        if input.move_x.abs() > 0.1 {
            self.facing = input.move_x.signum();
        }
        // Jump timers.
        self.coyote = if self.on_ground { s.coyote_time } else { (self.coyote - dt).max(0.0) };
        self.buffer = if input.jump_pressed { s.jump_buffer } else { (self.buffer - dt).max(0.0) };
        if self.buffer > 0.0 && self.coyote > 0.0 {
            self.vel.y = s.jump_speed;
            self.buffer = 0.0;
            self.coyote = 0.0;
            self.jumping = true;
        }
        // Gravity (stronger when the jump is released early).
        let mut g = s.gravity;
        if self.jumping && self.vel.y > 0.0 && !input.jump_held {
            g *= s.jump_cut;
        }
        self.vel.y = (self.vel.y - g * dt).max(-s.max_fall);
        if self.vel.y <= 0.0 {
            self.jumping = false;
        }
        // Move: X then Y.
        self.hit_wall = self.move_axis(w, Vec2::new(self.vel.x * dt, 0.0));
        if self.hit_wall {
            self.vel.x = 0.0;
        }
        let blocked_y = self.move_axis(w, Vec2::new(0.0, self.vel.y * dt));
        self.hit_ceiling = blocked_y && self.vel.y > 0.0;
        if blocked_y {
            self.vel.y = 0.0;
        }
        // Ground probe: 2 cm below.
        self.on_ground = self.vel.y <= 0.0 && !w.box_free(self.pos - Vec2::new(0.0, 0.02), self.half, s.solid_mask, self.body);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::{BodyDesc, BodyKind, Shape2D};

    fn level() -> World2D {
        // Row 0 is the top; origin top-left at y = 6.
        let rows = ["..........", "..........", "......##..", "..........", "..........", "##########"];
        let mut w = World2D::new(32, 32, 0);
        w.add_grid_solids(10, 6, 1.0, Vec2::new(0.0, 6.0), |x, y| rows[y].as_bytes()[x] == b'#', 0);
        w
    }

    fn run(c: &mut PlatformerController, w: &World2D, frames: usize, f: impl Fn(usize) -> PlatformerInput) {
        for i in 0..frames {
            c.step(w, f(i), 1.0 / 60.0);
        }
    }

    #[test]
    fn lands_runs_and_jumps() {
        let w = level();
        let mut c = PlatformerController::new(Vec2::new(1.5, 3.0), Vec2::new(0.3, 0.45), PlatformerSettings::default());
        run(&mut c, &w, 60, |_| PlatformerInput::default());
        assert!(c.on_ground);
        assert!((c.pos.y - 1.45).abs() < 0.01, "standing on the floor top (y=1): {}", c.pos.y);
        run(&mut c, &w, 30, |_| PlatformerInput { move_x: 1.0, ..Default::default() });
        assert!(c.pos.x > 4.0 && c.on_ground);
        // Full jump vs short hop.
        let y0 = c.pos.y;
        let mut full = c;
        let mut peak_full: f32 = 0.0;
        for i in 0..40 {
            full.step(&w, PlatformerInput { jump_pressed: i == 0, jump_held: true, ..Default::default() }, 1.0 / 60.0);
            peak_full = peak_full.max(full.pos.y);
        }
        let mut hop = c;
        let mut peak_hop: f32 = 0.0;
        for i in 0..40 {
            hop.step(&w, PlatformerInput { jump_pressed: i == 0, jump_held: i < 4, ..Default::default() }, 1.0 / 60.0);
            peak_hop = peak_hop.max(hop.pos.y);
        }
        assert!(peak_full - y0 > 2.0, "full jump height {}", peak_full - y0);
        assert!(peak_hop < peak_full - 0.8, "short hop {} vs full {}", peak_hop - y0, peak_full - y0);
    }

    #[test]
    fn embedded_character_is_pushed_out() {
        let w = level();
        // Start inside the floor block row (y = 0.5 is inside the solid row).
        let mut c = PlatformerController::new(Vec2::new(2.5, 0.6), Vec2::new(0.3, 0.45), PlatformerSettings::default());
        run(&mut c, &w, 30, |_| PlatformerInput { move_x: 1.0, ..Default::default() });
        assert!(c.pos.y >= 1.44 && c.pos.x > 2.6, "escaped and walking: {:?}", c.pos);
    }

    #[test]
    fn ceiling_bump_coyote_and_buffer() {
        let w = level();
        // Under the block at x=6..8 (bottom at y=3).
        let mut c = PlatformerController::new(Vec2::new(7.0, 1.45), Vec2::new(0.3, 0.45), PlatformerSettings::default());
        run(&mut c, &w, 2, |_| PlatformerInput::default());
        let mut bumped = false;
        for i in 0..30 {
            c.step(&w, PlatformerInput { jump_pressed: i == 0, jump_held: true, ..Default::default() }, 1.0 / 60.0);
            bumped |= c.hit_ceiling;
            assert!(c.pos.y + c.half.y <= 3.0 + 1e-3);
        }
        assert!(bumped);
        // Coyote: walk off a ledge and jump a few frames later.
        let mut w2 = World2D::new(8, 8, 0);
        w2.add(&BodyDesc { kind: BodyKind::Static, shape: Shape2D::Box { half: Vec2::new(2.0, 0.5) }, pos: Vec2::new(0.0, -0.5), ..Default::default() });
        let mut c = PlatformerController::new(Vec2::new(1.8, 0.45), Vec2::new(0.3, 0.45), PlatformerSettings::default());
        run(&mut c, &w2, 1, |_| PlatformerInput::default());
        let mut left_ground_at = None;
        let mut jumped = false;
        for i in 0..40 {
            let press = left_ground_at.is_some_and(|f: usize| i == f + 3);
            c.step(&w2, PlatformerInput { move_x: 1.0, jump_pressed: press, jump_held: true }, 1.0 / 60.0);
            if !c.on_ground && left_ground_at.is_none() {
                left_ground_at = Some(i);
            }
            jumped |= c.vel.y > 5.0;
        }
        assert!(jumped, "coyote jump after leaving the ledge");
        // Buffer: press jump just before landing.
        let mut c = PlatformerController::new(Vec2::new(1.5, 1.9), Vec2::new(0.3, 0.45), PlatformerSettings::default());
        let mut rejumped = false;
        let mut landed_once = false;
        for i in 0..60 {
            c.step(&w, PlatformerInput { jump_pressed: i == 4, jump_held: true, ..Default::default() }, 1.0 / 60.0);
            landed_once |= c.on_ground;
            rejumped |= landed_once && c.vel.y > 5.0;
        }
        assert!(rejumped, "buffered jump fired on landing");
    }
}
