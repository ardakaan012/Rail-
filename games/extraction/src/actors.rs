//! Humanoid actors: pre-split low-poly body meshes, per-part OBB hitboxes,
//! stump caps, walk swing and a cheap corpse fall.

use rail_fx::{split_mesh, BodyDef, BodyState, PartDef};
use rail_math::{smoothstep, Mat4, Quat, Vec3, PI};
use rail_physics::{ray_obb, Obb};
use rail_raster::{Mesh, Renderer, Shading};

pub mod humanoid {
    pub const TORSO: usize = 0;
    pub const HEAD: usize = 1;
    pub const ARM_L: usize = 2;
    pub const ARM_R: usize = 3;
    pub const LEG_L: usize = 4;
    pub const LEG_R: usize = 5;
}

/// Six-part low-poly humanoid, 1.85 m tall (the raid's body definition).
pub fn humanoid_def() -> BodyDef {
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

pub struct HumanoidMeshes {
    pub parts: Vec<Mesh>,
    pub stump: Mesh,
}

impl HumanoidMeshes {
    /// Build one body mesh from boxes, then split it per part (load time).
    pub fn new(def: &BodyDef, skin: Vec3, shirt: Vec3, pants: Vec3) -> Self {
        let mut m = Mesh::new();
        let bx = |m: &mut Mesh, c: Vec3, h: Vec3, col: Vec3| {
            m.push_box(c - h, c + h, [col * 0.9, col * 0.85, col * 1.1, col * 0.6, col * 0.8, col]);
        };
        // Torso + belt + vest.
        bx(&mut m, Vec3::new(0.0, 1.2, 0.0), Vec3::new(0.26, 0.3, 0.14), shirt);
        bx(&mut m, Vec3::new(0.0, 0.88, 0.0), Vec3::new(0.25, 0.05, 0.14), pants * 0.6);
        bx(&mut m, Vec3::new(0.0, 1.22, -0.12), Vec3::new(0.2, 0.2, 0.04), shirt * 0.7);
        // Head + eyes (front is -Z).
        bx(&mut m, Vec3::new(0.0, 1.68, 0.0), Vec3::splat(0.14), skin);
        bx(&mut m, Vec3::new(-0.05, 1.71, -0.14), Vec3::new(0.025, 0.02, 0.01), Vec3::splat(0.05));
        bx(&mut m, Vec3::new(0.05, 1.71, -0.14), Vec3::new(0.025, 0.02, 0.01), Vec3::splat(0.05));
        // Arms + hands.
        for s in [-1.0f32, 1.0] {
            bx(&mut m, Vec3::new(0.38 * s, 1.24, 0.0), Vec3::new(0.08, 0.22, 0.08), shirt);
            bx(&mut m, Vec3::new(0.38 * s, 0.94, 0.0), Vec3::new(0.06, 0.08, 0.06), skin);
        }
        // Legs + boots.
        for s in [-1.0f32, 1.0] {
            bx(&mut m, Vec3::new(0.13 * s, 0.47, 0.0), Vec3::new(0.1, 0.36, 0.1), pants);
            bx(&mut m, Vec3::new(0.13 * s, 0.07, -0.03), Vec3::new(0.1, 0.07, 0.13), Vec3::splat(0.12));
        }
        let classify = |c: Vec3| {
            let mut best = 0;
            let mut best_d = f32::MAX;
            for i in 0..def.count {
                let p = &def.parts[i];
                let d = (c - p.center).abs();
                let nd = (d.x / p.half.x).max(d.y / p.half.y).max(d.z / p.half.z);
                if nd < best_d {
                    best_d = nd;
                    best = i;
                }
            }
            best
        };
        let parts = split_mesh(&m.finish(), def.count, classify);
        let gore = Vec3::new(0.45, 0.03, 0.04);
        Self {
            parts,
            stump: Mesh::cuboid(Vec3::new(1.0, 0.25, 1.0), gore),
        }
    }
}

/// World matrix of a part with a simple walk swing (rotation about the joint).
pub fn part_matrix(def: &BodyDef, part: usize, body: &Mat4, swing: f32) -> Mat4 {
    use humanoid::*;
    let a = match part {
        ARM_L | LEG_R => swing,
        ARM_R | LEG_L => -swing,
        _ => 0.0,
    };
    if a == 0.0 {
        return *body;
    }
    let j = def.parts[part].joint;
    *body * Mat4::translation(j) * Mat4::rotation_x(a) * Mat4::translation(-j)
}

/// Body origin and rotation, including the corpse fall (0 = standing, 1 = lying).
pub fn body_xf(pos: Vec3, yaw: f32, fall: f32) -> (Vec3, Quat) {
    let q_yaw = Quat::from_axis_angle(Vec3::Y, yaw);
    if fall <= 0.0 {
        return (pos, q_yaw);
    }
    let t = smoothstep(fall);
    let q = q_yaw * Quat::from_axis_angle(Vec3::X, PI * 0.5 * t); // fall backwards
    (pos + Vec3::new(0.0, 0.16 * t, 0.0), q)
}

pub fn body_matrix(pos: Vec3, yaw: f32, fall: f32) -> (Mat4, Quat) {
    let (o, q) = body_xf(pos, yaw, fall);
    (Mat4::from_trs(o, q, Vec3::ONE), q)
}

pub fn draw_body(
    r: &mut Renderer,
    m: &HumanoidMeshes,
    def: &BodyDef,
    st: &BodyState,
    body: &Mat4,
    swing: f32,
    tint: Vec3,
) {
    let bloody = st.bloody;
    let t = tint.lerp(Vec3::new(0.8, 0.25, 0.25), bloody * 0.6);
    for i in 0..def.count {
        if st.is_attached(i) {
            r.draw_mesh(&m.parts[i], &part_matrix(def, i, body, swing), t, Shading::Flat);
        } else {
            let p = &def.parts[i];
            if p.parent >= 0 && st.is_attached(p.parent as usize) {
                // Stump cap at the joint, sized to the part's cross-section.
                let s = Vec3::new(p.half.x * 1.05, 0.04, p.half.z * 1.05);
                let xf = *body * Mat4::translation(p.joint) * Mat4::scale(s);
                r.draw_mesh(&m.stump, &xf, Vec3::ONE, Shading::Flat);
            }
        }
    }
}

/// Hitscan against the attached parts' OBBs. Returns (part, t, normal).
pub fn ray_vs_body(def: &BodyDef, st: &BodyState, pos: Vec3, rot: Quat, o: Vec3, d: Vec3, max_t: f32) -> Option<(usize, f32, Vec3)> {
    let mut best: Option<(usize, f32, Vec3)> = None;
    for i in 0..def.count {
        if !st.is_attached(i) {
            continue;
        }
        let p = &def.parts[i];
        let obb = Obb::new(pos + rot.rotate(p.center), p.half, rot);
        if let Some(h) = ray_obb(o, d, &obb, best.map_or(max_t, |b| b.1)) {
            best = Some((i, h.t, h.normal));
        }
    }
    best
}
