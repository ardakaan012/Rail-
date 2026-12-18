//! Collision shapes and narrow-phase queries: ray/sweep vs AABB and OBB,
//! OBB-OBB separating axis test with minimum translation vector.

use rail_math::{Quat, Vec3};

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Aabb {
    pub min: Vec3,
    pub max: Vec3,
}

impl Aabb {
    pub const fn new(min: Vec3, max: Vec3) -> Self {
        Self { min, max }
    }
    pub fn from_center_half(c: Vec3, h: Vec3) -> Self {
        Self { min: c - h, max: c + h }
    }
    pub fn center(&self) -> Vec3 {
        (self.min + self.max) * 0.5
    }
    pub fn half(&self) -> Vec3 {
        (self.max - self.min) * 0.5
    }
    pub fn overlaps(&self, o: &Aabb) -> bool {
        self.min.x <= o.max.x
            && self.max.x >= o.min.x
            && self.min.y <= o.max.y
            && self.max.y >= o.min.y
            && self.min.z <= o.max.z
            && self.max.z >= o.min.z
    }
    pub fn expand(&self, h: Vec3) -> Aabb {
        Aabb { min: self.min - h, max: self.max + h }
    }
    pub fn union(&self, o: &Aabb) -> Aabb {
        Aabb { min: self.min.min(o.min), max: self.max.max(o.max) }
    }
    pub fn contains(&self, p: Vec3) -> bool {
        p.x > self.min.x && p.x < self.max.x && p.y > self.min.y && p.y < self.max.y && p.z > self.min.z && p.z < self.max.z
    }
    /// Box swept from its position by `d`.
    pub fn swept(&self, d: Vec3) -> Aabb {
        Aabb { min: self.min.min(self.min + d), max: self.max.max(self.max + d) }
    }
}

/// Oriented box.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Obb {
    pub center: Vec3,
    pub half: Vec3,
    pub rot: Quat,
    pub axes: [Vec3; 3],
}

impl Obb {
    pub fn new(center: Vec3, half: Vec3, rot: Quat) -> Self {
        Self { center, half, rot, axes: rot.axes() }
    }

    pub fn from_aabb(b: &Aabb) -> Self {
        Self::new(b.center(), b.half(), Quat::IDENTITY)
    }

    /// World AABB enclosing the box.
    pub fn aabb(&self) -> Aabb {
        Aabb::from_center_half(self.center, extents(&self.axes, self.half))
    }

    #[inline]
    fn local_vec(&self, v: Vec3) -> Vec3 {
        Vec3::new(v.dot(self.axes[0]), v.dot(self.axes[1]), v.dot(self.axes[2]))
    }

    #[inline]
    fn world_vec(&self, v: Vec3) -> Vec3 {
        self.axes[0] * v.x + self.axes[1] * v.y + self.axes[2] * v.z
    }
}

/// Half extents of the world AABB of a rotated box.
#[inline]
pub fn extents(axes: &[Vec3; 3], h: Vec3) -> Vec3 {
    Vec3::new(
        axes[0].x.abs() * h.x + axes[1].x.abs() * h.y + axes[2].x.abs() * h.z,
        axes[0].y.abs() * h.x + axes[1].y.abs() * h.y + axes[2].y.abs() * h.z,
        axes[0].z.abs() * h.x + axes[1].z.abs() * h.y + axes[2].z.abs() * h.z,
    )
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Hit {
    /// Parameter along the ray/sweep (units of `dir`/`delta`).
    pub t: f32,
    pub normal: Vec3,
}

/// Slab test of a ray against the box `lo..hi`. Starting inside returns `None`.
pub fn ray_box(o: Vec3, d: Vec3, lo: Vec3, hi: Vec3, max_t: f32) -> Option<Hit> {
    let mut t0 = f32::NEG_INFINITY;
    let mut t1 = f32::INFINITY;
    let mut n = Vec3::ZERO;
    for a in 0..3 {
        let (oa, da, l, h) = (o.get(a), d.get(a), lo.get(a), hi.get(a));
        if da.abs() < 1e-12 {
            if oa < l || oa > h {
                return None;
            }
            continue;
        }
        let inv = 1.0 / da;
        let mut ta = (l - oa) * inv;
        let mut tb = (h - oa) * inv;
        let mut sign = -1.0;
        if ta > tb {
            core::mem::swap(&mut ta, &mut tb);
            sign = 1.0;
        }
        if ta > t0 {
            t0 = ta;
            n = Vec3::ZERO;
            n.set(a, sign);
        }
        t1 = t1.min(tb);
        if t0 > t1 {
            return None;
        }
    }
    if t0 < 0.0 || t0 > max_t {
        return None;
    }
    Some(Hit { t: t0, normal: n })
}

/// If `p` is inside `lo..hi`, the face normal of least penetration and its depth.
pub fn point_penetration(p: Vec3, lo: Vec3, hi: Vec3) -> Option<(Vec3, f32)> {
    let mut best = f32::INFINITY;
    let mut n = Vec3::ZERO;
    for a in 0..3 {
        let (pa, l, h) = (p.get(a), lo.get(a), hi.get(a));
        if pa <= l || pa >= h {
            return None;
        }
        let dl = pa - l;
        let dh = h - pa;
        if dl < best {
            best = dl;
            n = Vec3::ZERO;
            n.set(a, -1.0);
        }
        if dh < best {
            best = dh;
            n = Vec3::ZERO;
            n.set(a, 1.0);
        }
    }
    Some((n, best))
}

pub fn ray_aabb(o: Vec3, d: Vec3, b: &Aabb, max_t: f32) -> Option<Hit> {
    ray_box(o, d, b.min, b.max, max_t)
}

pub fn ray_obb(o: Vec3, d: Vec3, b: &Obb, max_t: f32) -> Option<Hit> {
    let lo = b.local_vec(o - b.center);
    let ld = b.local_vec(d);
    ray_box(lo, ld, -b.half, b.half, max_t).map(|h| Hit { t: h.t, normal: b.world_vec(h.normal) })
}

/// Shared sweep logic in a box's local frame (Minkowski-expanded to `h`).
fn sweep_local(c: Vec3, d: Vec3, h: Vec3) -> Option<Hit> {
    if let Some((n, _)) = point_penetration(c, -h, h) {
        // Already touching/overlapping: block only motion that goes deeper.
        return if d.dot(n) < 0.0 { Some(Hit { t: 0.0, normal: n }) } else { None };
    }
    ray_box(c, d, -h, h, 1.0)
}

/// Sweep an axis-aligned box (centre `c`, half `h`) by `delta` against an AABB.
/// `t` is the fraction of `delta` travelled (0..1).
pub fn sweep_aabb_aabb(c: Vec3, h: Vec3, delta: Vec3, b: &Aabb) -> Option<Hit> {
    let bc = b.center();
    sweep_local(c - bc, delta, b.half() + h)
}

/// Sweep an axis-aligned box against an OBB. The Minkowski sum is approximated
/// by an OBB grown by the AABB's projected radius on each OBB axis: exact on
/// faces (ramps behave correctly), slightly conservative on edges and corners.
pub fn sweep_aabb_obb(c: Vec3, h: Vec3, delta: Vec3, b: &Obb) -> Option<Hit> {
    let mut grow = Vec3::ZERO;
    for i in 0..3 {
        let a = b.axes[i];
        grow.set(i, a.x.abs() * h.x + a.y.abs() * h.y + a.z.abs() * h.z);
    }
    let lc = b.local_vec(c - b.center);
    let ld = b.local_vec(delta);
    sweep_local(lc, ld, b.half + grow).map(|hit| Hit { t: hit.t, normal: b.world_vec(hit.normal) })
}

/// Separating axis test between two OBBs. Returns the minimum translation
/// (unit normal pointing from `a` to `b`, depth) when they overlap.
pub fn obb_obb_mtv(a: &Obb, b: &Obb) -> Option<(Vec3, f32)> {
    let d = b.center - a.center;
    let mut best = f32::INFINITY;
    let mut best_n = Vec3::Y;
    let mut test = |l: Vec3| -> bool {
        let len2 = l.length_sq();
        if len2 < 1e-8 {
            return true; // parallel edges: axis already covered by face axes
        }
        let l = l * (1.0 / len2.sqrt());
        let ra = a.half.x * a.axes[0].dot(l).abs() + a.half.y * a.axes[1].dot(l).abs() + a.half.z * a.axes[2].dot(l).abs();
        let rb = b.half.x * b.axes[0].dot(l).abs() + b.half.y * b.axes[1].dot(l).abs() + b.half.z * b.axes[2].dot(l).abs();
        let dist = d.dot(l);
        let overlap = ra + rb - dist.abs();
        if overlap <= 0.0 {
            return false;
        }
        if overlap < best {
            best = overlap;
            best_n = if dist < 0.0 { -l } else { l };
        }
        true
    };
    for i in 0..3 {
        if !test(a.axes[i]) || !test(b.axes[i]) {
            return None;
        }
    }
    for i in 0..3 {
        for j in 0..3 {
            if !test(a.axes[i].cross(b.axes[j])) {
                return None;
            }
        }
    }
    Some((best_n, best))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ray_hits_box_face() {
        let b = Aabb::new(Vec3::new(1.0, -1.0, -1.0), Vec3::new(2.0, 1.0, 1.0));
        let h = ray_aabb(Vec3::ZERO, Vec3::X, &b, 10.0).unwrap();
        assert!((h.t - 1.0).abs() < 1e-6);
        assert_eq!(h.normal, Vec3::new(-1.0, 0.0, 0.0));
        assert!(ray_aabb(Vec3::ZERO, -Vec3::X, &b, 10.0).is_none());
        assert!(ray_aabb(Vec3::ZERO, Vec3::X, &b, 0.5).is_none());
        // From inside: no hit.
        assert!(ray_aabb(b.center(), Vec3::X, &b, 10.0).is_none());
    }

    #[test]
    fn ray_hits_rotated_box() {
        let b = Obb::new(Vec3::new(5.0, 0.0, 0.0), Vec3::new(1.0, 1.0, 1.0), Quat::from_axis_angle(Vec3::Y, rail_math::PI / 4.0));
        let h = ray_obb(Vec3::ZERO, Vec3::X, &b, 10.0).unwrap();
        // Diamond corner points at the ray: hit at 5 - sqrt(2).
        assert!((h.t - (5.0 - 2f32.sqrt())).abs() < 1e-4, "{}", h.t);
    }

    #[test]
    fn sweep_box_against_wall() {
        let wall = Aabb::new(Vec3::new(2.0, -5.0, -5.0), Vec3::new(3.0, 5.0, 5.0));
        let h = sweep_aabb_aabb(Vec3::ZERO, Vec3::splat(0.5), Vec3::new(4.0, 0.0, 0.0), &wall).unwrap();
        assert!((h.t - 1.5 / 4.0).abs() < 1e-5);
        assert_eq!(h.normal, Vec3::new(-1.0, 0.0, 0.0));
        // Touching and moving away: free.
        assert!(sweep_aabb_aabb(Vec3::new(1.5, 0.0, 0.0), Vec3::splat(0.5), Vec3::new(-1.0, 0.0, 0.0), &wall).is_none());
    }

    #[test]
    fn sweep_onto_ramp_gets_slope_normal() {
        let ramp = Obb::new(Vec3::ZERO, Vec3::new(4.0, 0.5, 4.0), Quat::from_axis_angle(Vec3::Z, 0.4));
        let h = sweep_aabb_obb(Vec3::new(0.0, 5.0, 0.0), Vec3::splat(0.3), Vec3::new(0.0, -10.0, 0.0), &ramp).unwrap();
        assert!((h.normal.y - 0.4f32.cos()).abs() < 1e-4, "{:?}", h.normal);
    }

    #[test]
    fn sat_overlap_and_separation() {
        let a = Obb::new(Vec3::ZERO, Vec3::ONE, Quat::IDENTITY);
        let b = Obb::new(Vec3::new(1.5, 0.0, 0.0), Vec3::ONE, Quat::from_axis_angle(Vec3::Y, 0.3));
        let (n, d) = obb_obb_mtv(&a, &b).unwrap();
        assert!(n.x > 0.9 && d > 0.0);
        let c = Obb::new(Vec3::new(3.5, 0.0, 0.0), Vec3::ONE, Quat::from_axis_angle(Vec3::Y, 0.3));
        assert!(obb_obb_mtv(&a, &c).is_none());
    }
}
