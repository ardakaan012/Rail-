//! Blood particle pool: structure-of-arrays, packed live range, swap-remove.
//! Hard capacity fixed at construction; emits beyond it are dropped.

use rail_math::Vec3;
use rail_physics::{PhysicsWorld, QueryFilter};

pub struct ParticlePool {
    pub pos: Vec<Vec3>,
    pub vel: Vec<Vec3>,
    pub life: Vec<f32>,
    pub size: Vec<f32>,
    pub shade: Vec<f32>,
    /// Particles that hit the world produce a splat; drips don't.
    pub splats: Vec<bool>,
    count: usize,
    cap: usize,
    pub dropped: u32,
}

/// A particle that landed on world geometry this update.
#[derive(Clone, Copy, Debug)]
pub struct Impact {
    pub pos: Vec3,
    pub normal: Vec3,
    pub size: f32,
}

impl ParticlePool {
    pub fn new(cap: usize) -> Self {
        Self {
            pos: vec![Vec3::ZERO; cap],
            vel: vec![Vec3::ZERO; cap],
            life: vec![0.0; cap],
            size: vec![0.0; cap],
            shade: vec![0.0; cap],
            splats: vec![false; cap],
            count: 0,
            cap,
            dropped: 0,
        }
    }

    pub fn len(&self) -> usize {
        self.count
    }

    pub fn is_empty(&self) -> bool {
        self.count == 0
    }

    pub fn capacity(&self) -> usize {
        self.cap
    }

    /// Soft limit lets the LOD system use only part of the pool.
    pub fn emit(&mut self, pos: Vec3, vel: Vec3, life: f32, size: f32, shade: f32, splat: bool, soft_cap: usize) -> bool {
        if self.count >= self.cap.min(soft_cap) {
            self.dropped += 1;
            return false;
        }
        let i = self.count;
        self.pos[i] = pos;
        self.vel[i] = vel;
        self.life[i] = life;
        self.size[i] = size;
        self.shade[i] = shade;
        self.splats[i] = splat;
        self.count += 1;
        true
    }

    fn kill(&mut self, i: usize) {
        let last = self.count - 1;
        self.pos[i] = self.pos[last];
        self.vel[i] = self.vel[last];
        self.life[i] = self.life[last];
        self.size[i] = self.size[last];
        self.shade[i] = self.shade[last];
        self.splats[i] = self.splats[last];
        self.count = last;
    }

    /// Integrate and collide. `collide_stride` > 1 tests only every Nth
    /// particle per frame (cheaper on slow devices); the others fall
    /// through to a cheap ground-plane test at `ground_y`.
    pub fn update(
        &mut self,
        dt: f32,
        gravity: f32,
        world: &PhysicsWorld,
        frame: u32,
        collide_stride: u32,
        ground_y: f32,
        mut on_impact: impl FnMut(Impact),
    ) {
        let mut i = 0;
        while i < self.count {
            self.life[i] -= dt;
            if self.life[i] <= 0.0 {
                self.kill(i);
                continue;
            }
            let mut v = self.vel[i];
            v.y -= gravity * dt;
            v *= 1.0 - 0.6 * dt;
            let p = self.pos[i];
            let step = v * dt;
            let len = step.length();
            let mut hit = None;
            if len > 1e-5 {
                if (i as u32 + frame) % collide_stride.max(1) == 0 {
                    let d = step * (1.0 / len);
                    // Test twice the step so skipped frames still can't tunnel far.
                    if let Some(h) = world.raycast(p, d, len * collide_stride.max(1) as f32, QueryFilter::STATIC) {
                        hit = Some((h.point + h.normal * 0.01, h.normal));
                    }
                } else if p.y + step.y <= ground_y {
                    hit = Some((Vec3::new(p.x + step.x, ground_y + 0.01, p.z + step.z), Vec3::Y));
                }
            }
            if let Some((hp, n)) = hit {
                if self.splats[i] {
                    on_impact(Impact { pos: hp, normal: n, size: self.size[i] });
                }
                self.kill(i);
                continue;
            }
            self.pos[i] = p + step;
            self.vel[i] = v;
            i += 1;
        }
    }
}
