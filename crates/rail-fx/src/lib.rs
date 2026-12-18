//! rail-fx: cheap pooled effects for low-end devices. The default tuning is a
//! gore preset (blood particles, splats, stains, gibs, dismemberment); colors
//! and caps are settings, so the same pools serve sparks, debris, paint...
//!
//! - Particles and decals in preallocated pools with hard caps.
//! - Blood baked into vertex colors (`bake`), drained from a fixed splat queue.
//! - Gibs are low-poly physics props in a capped pool.
//! - Dismemberment through pre-split meshes (`dismember`).
//! - One `quality` scalar (0..1) scales everything; `auto_adjust` lowers it
//!   when frames run over budget and slowly restores it when there's headroom.
#![forbid(unsafe_code)]

pub mod bake;
pub mod decals;
pub mod dismember;
pub mod gibs;
pub mod particles;

pub use bake::{bake_splat, bake_splat_grid, BLOOD_COLOR};
pub use decals::{Decal, DecalPool};
pub use dismember::{split_mesh, BodyDef, BodyState, DamageResult, PartDef, MAX_PARTS};
pub use gibs::{gib_desc, Gib, GibPool, GIB_USER};
pub use particles::{Impact, ParticlePool};

use rail_math::{Quat, Rng, Vec3};
use rail_physics::PhysicsWorld;
use rail_raster::Renderer;

#[derive(Clone, Copy, Debug)]
pub struct GoreSettings {
    pub max_particles: usize,
    pub max_decals: usize,
    pub max_gibs: usize,
    pub decal_lifetime: f32,
    pub gib_lifetime: f32,
    /// Pending vertex-color bakes per frame (excess impacts only make decals).
    pub max_splats_per_frame: usize,
    pub ground_y: f32,
    /// Particle color (scaled by a per-particle shade).
    pub particle_color: Vec3,
    /// Decal color (scaled by a per-decal shade and fade).
    pub decal_color: Vec3,
}

impl Default for GoreSettings {
    fn default() -> Self {
        Self {
            max_particles: 1024,
            max_decals: 160,
            max_gibs: 40,
            decal_lifetime: 45.0,
            gib_lifetime: 25.0,
            max_splats_per_frame: 8,
            ground_y: 0.0,
            particle_color: Vec3::new(0.55, 0.03, 0.04),
            decal_color: Vec3::new(0.42, 0.02, 0.03),
        }
    }
}

/// Upper bound of the effects quality per engine tier (auto-reduction can
/// still go lower). Low-end tiers keep fewer particles, decals and debris.
pub fn tier_quality_cap(tier: rail_core::QualityTier) -> f32 {
    match tier {
        rail_core::QualityTier::Low => 0.35,
        rail_core::QualityTier::Medium => 0.7,
        _ => 1.0,
    }
}

impl GoreSystem {
    /// Clamp the current quality to the tier's budget.
    pub fn apply_tier(&mut self, tier: rail_core::QualityTier) {
        self.lod.quality = self.lod.quality.min(tier_quality_cap(tier));
    }
}

/// Level of detail controller.
#[derive(Clone, Copy, Debug)]
pub struct GoreLod {
    /// 0.1 (minimum) ..= 1.0 (full).
    pub quality: f32,
    pub auto: bool,
    ema_ms: f32,
}

impl Default for GoreLod {
    fn default() -> Self {
        Self { quality: 1.0, auto: true, ema_ms: 0.0 }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Splat {
    pub pos: Vec3,
    pub normal: Vec3,
    pub radius: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct GoreStats {
    pub particles: usize,
    pub decals: usize,
    pub gibs: usize,
    pub dropped_particles: u32,
    pub quality: f32,
}

const SPLAT_Q: usize = 32;

pub struct GoreSystem {
    pub settings: GoreSettings,
    pub lod: GoreLod,
    pub particles: ParticlePool,
    pub decals: DecalPool,
    pub gibs: GibPool,
    splats: [Splat; SPLAT_Q],
    n_splats: usize,
    rng: Rng,
    frame: u32,
}

impl GoreSystem {
    pub fn new(settings: GoreSettings, seed: u32) -> Self {
        Self {
            particles: ParticlePool::new(settings.max_particles),
            decals: DecalPool::new(settings.max_decals),
            gibs: GibPool::new(settings.max_gibs),
            settings,
            lod: GoreLod::default(),
            splats: [Splat { pos: Vec3::ZERO, normal: Vec3::Y, radius: 0.0 }; SPLAT_Q],
            n_splats: 0,
            rng: Rng::new(seed),
            frame: 0,
        }
    }

    #[inline]
    pub fn quality(&self) -> f32 {
        self.lod.quality
    }

    fn particle_soft_cap(&self) -> usize {
        (self.settings.max_particles as f32 * (0.25 + 0.75 * self.lod.quality)) as usize
    }

    fn collide_stride(&self) -> u32 {
        let q = self.lod.quality;
        if q > 0.66 {
            1
        } else if q > 0.33 {
            2
        } else {
            4
        }
    }

    /// Spray blood from `pos` along `dir`. `amount` ~1 for a body hit.
    pub fn blood_burst(&mut self, pos: Vec3, dir: Vec3, amount: f32) {
        let n = ((20.0 * amount * self.lod.quality) as usize).max(3);
        let cap = self.particle_soft_cap();
        let d = dir.normalize_or_zero();
        for _ in 0..n {
            let v = d * self.rng.range(1.5, 6.0) + self.rng.in_unit_sphere() * 2.2 + Vec3::new(0.0, 1.2, 0.0);
            let life = self.rng.range(1.0, 2.0);
            let size = self.rng.range(0.035, 0.07);
            let shade = self.rng.range(0.6, 1.0);
            if !self.particles.emit(pos, v, life, size, shade, true, cap) {
                break;
            }
        }
    }

    /// A few slow drips (stumps, gibs). Only some make splats.
    pub fn drip(&mut self, pos: Vec3, vel: Vec3) {
        let cap = self.particle_soft_cap();
        let v = vel * 0.3 + self.rng.in_unit_sphere() * 0.6;
        let splat = self.rng.f32() < 0.3 * self.lod.quality;
        self.particles.emit(pos, v, 1.5, 0.03, 0.7, splat, cap);
    }

    /// Sever parts from a body: spawns gibs for each severed part using the
    /// part hitbox, plus a burst at the joint. `xf` = body position/rotation.
    pub fn sever(
        &mut self,
        world: &mut PhysicsWorld,
        def: &BodyDef,
        severed: u32,
        pos: Vec3,
        rot: Quat,
        base_vel: Vec3,
        impulse: Vec3,
        kind: u16,
    ) {
        let gib_cap = (self.settings.max_gibs as f32 * (0.3 + 0.7 * self.lod.quality)) as usize;
        let life = self.settings.gib_lifetime * (0.4 + 0.6 * self.lod.quality);
        for i in 0..def.count {
            if severed & (1 << i) == 0 {
                continue;
            }
            let p = &def.parts[i];
            let c = pos + rot.rotate(p.center);
            let joint = pos + rot.rotate(p.joint);
            let away = (c - joint).normalize_or_zero();
            let vel = base_vel + impulse + away * 2.0 + Vec3::new(0.0, 2.5, 0.0) + self.rng.in_unit_sphere();
            let spin = self.rng.in_unit_sphere() * 9.0;
            self.gibs.spawn(world, &gib_desc(c, rot, p.half, vel, spin), i as u16, kind, 1.6, life, gib_cap);
            self.blood_burst(joint, away + impulse.normalize_or_zero(), 1.4);
        }
    }

    /// Stump spray for severed parts still attached to a living/dead body.
    pub fn bleed_body(&mut self, def: &BodyDef, state: &mut BodyState, pos: Vec3, rot: Quat, dt: f32) {
        for i in 0..def.count {
            if state.stump_bleed[i] > 0.0 {
                state.stump_bleed[i] -= dt;
                if self.rng.f32() < 0.5 * self.lod.quality + 0.1 {
                    let j = pos + rot.rotate(def.parts[i].joint);
                    let up = rot.rotate((def.parts[i].center - def.parts[i].joint).normalize_or_zero());
                    self.drip(j, up * 3.0);
                }
            }
        }
    }

    /// Advance particles, decals and gibs.
    pub fn update(&mut self, dt: f32, world: &mut PhysicsWorld) {
        self.frame = self.frame.wrapping_add(1);
        let stride = self.collide_stride();
        let decal_chance = 0.35 + 0.65 * self.lod.quality;
        let max_splats = self.settings.max_splats_per_frame.min(SPLAT_Q);
        // Split borrows: particles mutate, decals/splats receive impacts.
        let decals = &mut self.decals;
        let splats = &mut self.splats;
        let n_splats = &mut self.n_splats;
        let rng = &mut self.rng;
        self.particles.update(dt, world.gravity, world, self.frame, stride, self.settings.ground_y, |imp| {
            if rng.f32() < decal_chance {
                let size = imp.size * rng.range(2.5, 5.0);
                decals.add(imp.pos, imp.normal, size, rng.range(0.0, rail_math::TAU), rng.range(0.6, 1.0));
            }
            if *n_splats < max_splats {
                splats[*n_splats] = Splat { pos: imp.pos, normal: imp.normal, radius: imp.size * 18.0 };
                *n_splats += 1;
            }
        });
        let lifetime = self.settings.decal_lifetime * (0.3 + 0.7 * self.lod.quality);
        self.decals.update(dt, lifetime);
        // Gib drips: collect into a small fixed buffer, then emit.
        let mut drips = [(Vec3::ZERO, Vec3::ZERO); 16];
        let mut nd = 0;
        self.gibs.update(dt, world, |p, v| {
            if nd < drips.len() {
                drips[nd] = (p, v);
                nd += 1;
            }
        });
        for &(p, v) in &drips[..nd] {
            self.drip(p, v);
        }
    }

    /// Hand pending vertex-color bakes to the game (e.g. floor mesh), then clear.
    pub fn drain_splats(&mut self, mut f: impl FnMut(Splat)) {
        for s in &self.splats[..self.n_splats] {
            f(*s);
        }
        self.n_splats = 0;
    }

    /// Draw particles and decals.
    pub fn render(&self, r: &mut Renderer) {
        let lifetime = self.settings.decal_lifetime * (0.3 + 0.7 * self.lod.quality);
        self.decals.render(r, lifetime, self.lod.quality > 0.6, self.settings.decal_color);
        let p = &self.particles;
        for i in 0..p.len() {
            let s = p.shade[i];
            let c = self.settings.particle_color;
            r.draw_point(p.pos[i], p.size[i], Vec3::new(c.x * s, c.y, c.z));
        }
    }

    /// Feed the frame time; lowers quality when over budget, restores slowly.
    pub fn auto_adjust(&mut self, frame_ms: f32, budget_ms: f32) {
        if !self.lod.auto {
            return;
        }
        let l = &mut self.lod;
        l.ema_ms = if l.ema_ms == 0.0 { frame_ms } else { l.ema_ms + (frame_ms - l.ema_ms) * 0.08 };
        if l.ema_ms > budget_ms {
            l.quality = (l.quality - 0.03).max(0.1);
        } else if l.ema_ms < budget_ms * 0.75 {
            l.quality = (l.quality + 0.004).min(1.0);
        }
    }

    pub fn stats(&self) -> GoreStats {
        GoreStats {
            particles: self.particles.len(),
            decals: self.decals.live(),
            gibs: self.gibs.live(),
            dropped_particles: self.particles.dropped,
            quality: self.lod.quality,
        }
    }

    pub fn clear(&mut self, world: &mut PhysicsWorld) {
        while !self.particles.is_empty() {
            self.particles.update(1e3, 0.0, world, 0, 1, f32::MIN, |_| {});
        }
        self.decals.clear();
        self.gibs.clear(world);
        self.n_splats = 0;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_physics::PhysicsWorld;

    fn world() -> PhysicsWorld {
        let mut w = PhysicsWorld::new(64);
        w.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(20.0, 0.5, 20.0), 0);
        w.finalize_statics();
        w
    }

    #[test]
    fn particle_pool_hard_cap_never_grows() {
        let mut p = ParticlePool::new(100);
        let cap = p.pos.capacity();
        for _ in 0..250 {
            p.emit(Vec3::Y, Vec3::ZERO, 1.0, 0.05, 1.0, true, usize::MAX);
        }
        assert_eq!(p.len(), 100);
        assert_eq!(p.dropped, 150);
        assert_eq!(p.pos.capacity(), cap);
    }

    #[test]
    fn decal_ring_overwrites_oldest() {
        let mut d = DecalPool::new(16);
        for i in 0..40 {
            d.add(Vec3::new(i as f32 * 2.0, 0.0, 0.0), Vec3::Y, 0.2, 0.0, 1.0);
        }
        assert_eq!(d.live(), 16);
        assert!(d.iter().all(|x| x.pos.x >= 48.0));
    }

    #[test]
    fn burst_lands_and_makes_decals_and_splats() {
        let mut w = world();
        let mut g = GoreSystem::new(GoreSettings::default(), 3);
        g.blood_burst(Vec3::new(0.0, 1.2, 0.0), Vec3::X, 1.0);
        assert!(g.particles.len() >= 10);
        let mut splats = 0;
        for _ in 0..240 {
            g.update(1.0 / 60.0, &mut w);
            g.drain_splats(|_| splats += 1);
        }
        assert_eq!(g.particles.len(), 0);
        assert!(g.decals.live() > 0);
        assert!(splats > 0);
    }

    #[test]
    fn sever_spawns_gib_props_and_respects_cap() {
        let mut w = world();
        let mut g = GoreSystem::new(GoreSettings { max_gibs: 4, ..Default::default() }, 3);
        let def = dismember::fixture::test_body();
        for _ in 0..5 {
            let mut s = BodyState::new(&def);
            let r = s.damage(&def, dismember::fixture::parts::LEG_L, 100.0);
            g.sever(&mut w, &def, r.severed, Vec3::ZERO, Quat::IDENTITY, Vec3::ZERO, Vec3::X, 0);
        }
        assert_eq!(g.gibs.live(), 4);
        let props = w.props().iter().filter(|p| p.alive).count();
        assert_eq!(props, 4, "evicted gibs release their props");
        for _ in 0..120 {
            w.step(1.0 / 60.0);
            g.update(1.0 / 60.0, &mut w);
        }
        assert!(g.particles.len() + g.decals.live() > 0, "gibs bleed");
    }

    #[test]
    fn auto_reduction_drops_and_recovers() {
        let mut g = GoreSystem::new(GoreSettings::default(), 1);
        for _ in 0..60 {
            g.auto_adjust(40.0, 16.6);
        }
        let low = g.quality();
        assert!(low < 0.3, "{low}");
        for _ in 0..600 {
            g.auto_adjust(5.0, 16.6);
        }
        assert!(g.quality() > low + 0.5);
    }

    #[test]
    fn bake_changes_only_nearby_vertices() {
        let mut m = rail_raster::Mesh::grid(10.0, 10.0, 10, 10, Vec3::splat(0.5));
        let n = bake_splat_grid(&mut m, (10.0, 10.0), (10, 10), Vec3::ZERO, 1.5, 1.0);
        assert!(n > 0 && n < 20);
        let far = m.vertices[0].color;
        assert_eq!(far, Vec3::splat(0.5));
        let mut m2 = rail_raster::Mesh::grid(10.0, 10.0, 10, 10, Vec3::splat(0.5));
        assert_eq!(bake_splat(&mut m2, Vec3::ZERO, 1.5, 1.0), n, "fast path == generic");
    }
}
