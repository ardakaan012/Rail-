//! Part damage / dismemberment: a small part hierarchy with per-part HP.
//! Games define their bodies (`BodyDef::new`); meshes are pre-split per part
//! at load time (`split_mesh`), so severing a part is a bitmask change plus
//! one debris spawn — no runtime mesh cutting.

use rail_math::Vec3;
use rail_raster::Mesh;

pub const MAX_PARTS: usize = 8;

#[derive(Clone, Copy, Debug, Default)]
pub struct PartDef {
    pub parent: i8,
    /// Where the part attaches to its parent (body space, feet at origin, facing -Z).
    pub joint: Vec3,
    /// Hitbox centre and half extents (body space).
    pub center: Vec3,
    pub half: Vec3,
    pub hp: f32,
    pub severable: bool,
    /// Losing this part kills (head).
    pub vital: bool,
    pub damage_mul: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct BodyDef {
    pub parts: [PartDef; MAX_PARTS],
    pub count: usize,
    /// For each part: bitmask of the part itself and all descendants.
    pub subtree: [u32; MAX_PARTS],
}


impl BodyDef {
    pub fn new(parts: &[PartDef]) -> Self {
        let mut p = [PartDef::default(); MAX_PARTS];
        let count = parts.len().min(MAX_PARTS);
        p[..count].copy_from_slice(&parts[..count]);
        let mut subtree = [0u32; MAX_PARTS];
        for i in 0..count {
            subtree[i] |= 1 << i;
            // Walk up the chain and add `i` to every ancestor.
            let mut a = p[i].parent;
            while a >= 0 {
                subtree[a as usize] |= 1 << i;
                a = p[a as usize].parent;
            }
        }
        Self { parts: p, count, subtree }
    }

    pub fn all_mask(&self) -> u32 {
        (1u32 << self.count) - 1
    }
}

#[derive(Clone, Copy, Debug)]
pub struct DamageResult {
    /// Parts severed by this hit (including descendants).
    pub severed: u32,
    /// A vital part was lost.
    pub fatal: bool,
    /// Damage after the part multiplier.
    pub dealt: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct BodyState {
    pub attached: u32,
    pub hp: [f32; MAX_PARTS],
    /// Seconds of stump spray left at each severed part's joint.
    pub stump_bleed: [f32; MAX_PARTS],
    /// 0..1 blood tint applied to the whole body.
    pub bloody: f32,
}

impl BodyState {
    pub fn new(def: &BodyDef) -> Self {
        let mut hp = [0.0; MAX_PARTS];
        for i in 0..def.count {
            hp[i] = def.parts[i].hp;
        }
        Self { attached: def.all_mask(), hp, stump_bleed: [0.0; MAX_PARTS], bloody: 0.0 }
    }

    #[inline]
    pub fn is_attached(&self, part: usize) -> bool {
        self.attached & (1 << part) != 0
    }

    /// Apply damage to a part. Severs it (and its subtree) when its HP runs out.
    pub fn damage(&mut self, def: &BodyDef, part: usize, dmg: f32) -> DamageResult {
        let mut r = DamageResult { severed: 0, fatal: false, dealt: 0.0 };
        if part >= def.count || !self.is_attached(part) {
            return r;
        }
        let d = &def.parts[part];
        r.dealt = dmg * d.damage_mul;
        self.hp[part] -= r.dealt;
        self.bloody = (self.bloody + r.dealt / 150.0).min(1.0);
        if d.severable && self.hp[part] <= 0.0 {
            r.severed = def.subtree[part] & self.attached;
            self.attached &= !r.severed;
            self.stump_bleed[part] = 2.5;
            r.fatal = (0..def.count).any(|i| r.severed & (1 << i) != 0 && def.parts[i].vital);
        }
        r
    }
}

/// Split one mesh into per-part meshes: each triangle goes to the part
/// returned by `classify(centroid)`. Done once at load time.
pub fn split_mesh(mesh: &Mesh, parts: usize, classify: impl Fn(Vec3) -> usize) -> Vec<Mesh> {
    let mut out: Vec<Mesh> = (0..parts).map(|_| Mesh::new()).collect();
    for t in mesh.indices.chunks_exact(3) {
        let v = [mesh.vertices[t[0] as usize], mesh.vertices[t[1] as usize], mesh.vertices[t[2] as usize]];
        let c = (v[0].pos + v[1].pos + v[2].pos) * (1.0 / 3.0);
        let p = classify(c).min(parts - 1);
        let m = &mut out[p];
        let base = m.vertices.len() as u32;
        m.vertices.extend_from_slice(&v);
        m.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }
    out.into_iter().map(|m| m.finish()).collect()
}

#[cfg(test)]
pub(crate) mod fixture {
    use super::*;

    #[allow(dead_code)] // full part list kept for readability
    pub mod parts {
        pub const TORSO: usize = 0;
        pub const HEAD: usize = 1;
        pub const ARM_L: usize = 2;
        pub const ARM_R: usize = 3;
        pub const LEG_L: usize = 4;
        pub const LEG_R: usize = 5;
    }

    /// Test fixture: a six-part body (torso, head, two arms, two legs).
    pub(crate) fn test_body() -> BodyDef {
        let part = |parent: i8, joint: Vec3, center: Vec3, half: Vec3, hp: f32, severable: bool, vital: bool, mul: f32| PartDef {
            parent,
            joint,
            center,
            half,
            hp,
            severable,
            vital,
            damage_mul: mul,
        };
        BodyDef::new(&[
            part(-1, Vec3::new(0.0, 0.82, 0.0), Vec3::new(0.0, 1.16, 0.0), Vec3::new(0.27, 0.34, 0.15), 1e9, false, true, 1.0),
            part(0, Vec3::new(0.0, 1.5, 0.0), Vec3::new(0.0, 1.68, 0.0), Vec3::splat(0.15), 35.0, true, true, 2.5),
            part(0, Vec3::new(-0.3, 1.44, 0.0), Vec3::new(-0.39, 1.16, 0.0), Vec3::new(0.09, 0.3, 0.09), 30.0, true, false, 0.7),
            part(0, Vec3::new(0.3, 1.44, 0.0), Vec3::new(0.39, 1.16, 0.0), Vec3::new(0.09, 0.3, 0.09), 30.0, true, false, 0.7),
            part(0, Vec3::new(-0.14, 0.82, 0.0), Vec3::new(-0.14, 0.41, 0.0), Vec3::new(0.11, 0.41, 0.11), 45.0, true, false, 0.8),
            part(0, Vec3::new(0.14, 0.82, 0.0), Vec3::new(0.14, 0.41, 0.0), Vec3::new(0.11, 0.41, 0.11), 45.0, true, false, 0.8),
        ])
    }
}

#[cfg(test)]
mod tests {
    use super::fixture::{parts::*, test_body};
    use super::*;

    #[test]
    fn subtree_masks() {
        let d = test_body();
        assert_eq!(d.subtree[TORSO], d.all_mask());
        assert_eq!(d.subtree[HEAD], 1 << HEAD);
    }

    #[test]
    fn severing_a_vital_part_is_fatal() {
        let d = test_body();
        let mut s = BodyState::new(&d);
        let r = s.damage(&d, HEAD, 10.0);
        assert_eq!(r.severed, 0);
        let r = s.damage(&d, HEAD, 10.0);
        assert_eq!(r.severed, 1 << HEAD, "25 + 25 > 35 hp");
        assert!(r.fatal);
        assert!(!s.is_attached(HEAD));
        // Hitting a missing part does nothing.
        assert_eq!(s.damage(&d, HEAD, 100.0).dealt, 0.0);
    }

    #[test]
    fn torso_never_severs() {
        let d = test_body();
        let mut s = BodyState::new(&d);
        let r = s.damage(&d, TORSO, 1e6);
        assert_eq!(r.severed, 0);
    }

    #[test]
    fn split_mesh_partitions_all_triangles() {
        let m = Mesh::sphere(1.0, 6, 8, Vec3::ONE);
        let parts = split_mesh(&m, 2, |c| if c.y > 0.0 { 0 } else { 1 });
        assert_eq!(parts[0].tri_count() + parts[1].tri_count(), m.tri_count());
        assert!(parts[0].tri_count() > 0 && parts[1].tri_count() > 0);
    }
}
