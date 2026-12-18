//! Gibs: severed parts and chunks living as low-poly physics props.
//! Fixed slot pool; when full, the oldest gib is removed to make room.

use rail_math::{Quat, Vec3};
use rail_physics::{PhysicsWorld, PropDesc, PropId};

/// Prop `user` values >= this mark gibs (so the game can skip them).
pub const GIB_USER: u32 = 0x4000_0000;

#[derive(Clone, Copy, Debug)]
pub struct Gib {
    pub prop: PropId,
    /// Which mesh to draw (part index, or a generic chunk id chosen by the game).
    pub mesh: u16,
    /// Game-defined body kind (which mesh set).
    pub kind: u16,
    pub bleed: f32,
    pub life: f32,
    pub alive: bool,
    drip_timer: f32,
}

pub struct GibPool {
    gibs: Vec<Gib>,
}

impl GibPool {
    pub fn new(cap: usize) -> Self {
        let dead = Gib { prop: PropId { index: 0, gen: 0 }, mesh: 0, kind: 0, bleed: 0.0, life: 0.0, alive: false, drip_timer: 0.0 };
        Self { gibs: vec![dead; cap.max(1)] }
    }

    pub fn capacity(&self) -> usize {
        self.gibs.len()
    }

    pub fn live(&self) -> usize {
        self.gibs.iter().filter(|g| g.alive).count()
    }

    pub fn iter(&self) -> impl Iterator<Item = &Gib> {
        self.gibs.iter().filter(|g| g.alive)
    }

    /// Spawn a gib prop. `soft_cap` (<= capacity) is the LOD-scaled limit.
    pub fn spawn(
        &mut self,
        world: &mut PhysicsWorld,
        desc: &PropDesc,
        mesh: u16,
        kind: u16,
        bleed: f32,
        life: f32,
        soft_cap: usize,
    ) -> bool {
        let soft = soft_cap.clamp(1, self.gibs.len());
        if self.live() >= soft {
            // Evict the gib with the least life left.
            if let Some(i) = (0..self.gibs.len())
                .filter(|&i| self.gibs[i].alive)
                .min_by(|&a, &b| self.gibs[a].life.total_cmp(&self.gibs[b].life))
            {
                world.remove_prop(self.gibs[i].prop);
                self.gibs[i].alive = false;
            }
        }
        let Some(slot) = self.gibs.iter().position(|g| !g.alive) else { return false };
        let mut d = *desc;
        d.user = GIB_USER + slot as u32;
        let Some(prop) = world.spawn_prop(&d, false) else { return false };
        self.gibs[slot] = Gib { prop, mesh, kind, bleed, life, alive: true, drip_timer: 0.0 };
        true
    }

    /// Age gibs, despawn expired ones, and report drip positions while bleeding.
    pub fn update(&mut self, dt: f32, world: &mut PhysicsWorld, mut drip: impl FnMut(Vec3, Vec3)) {
        for g in self.gibs.iter_mut().filter(|g| g.alive) {
            g.life -= dt;
            let Some(p) = world.prop(g.prop) else {
                g.alive = false; // recycled elsewhere
                continue;
            };
            if g.life <= 0.0 {
                world.remove_prop(g.prop);
                g.alive = false;
                continue;
            }
            if g.bleed > 0.0 {
                g.bleed -= dt;
                g.drip_timer -= dt;
                if g.drip_timer <= 0.0 {
                    g.drip_timer = 0.06;
                    drip(p.pos, p.vel);
                }
            }
        }
    }

    pub fn clear(&mut self, world: &mut PhysicsWorld) {
        for g in self.gibs.iter_mut().filter(|g| g.alive) {
            world.remove_prop(g.prop);
            g.alive = false;
        }
    }
}

/// Convenience: prop description for a box-shaped gib.
pub fn gib_desc(pos: Vec3, rot: Quat, half: Vec3, vel: Vec3, ang_vel: Vec3) -> PropDesc {
    PropDesc {
        pos,
        rot,
        half,
        vel,
        ang_vel,
        mass: 4.0,
        restitution: 0.2,
        friction: 0.7,
        lock_rotation: false,
        solid_to_characters: false,
        user: GIB_USER,
    }
}
