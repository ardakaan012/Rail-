//! Physics world: static colliders (AABB/OBB) in a spatial hash, a fixed pool
//! of rigid-body props, ray and box-sweep queries.
//!
//! Props are deliberately cheap (Source-style "physics props" for a low-end
//! budget): swept AABB vs world for tunnelling-free motion, OBB depenetration,
//! restitution + friction, rolling spin from tangential impacts, sleeping, and
//! impulse-based prop-prop separation. No contact manifolds or stacking solver.

use crate::broadphase::SpatialHash;
use crate::shapes::{
    extents, obb_obb_mtv, ray_aabb, ray_obb, sweep_aabb_aabb, sweep_aabb_obb, Aabb, Hit, Obb,
};
use rail_math::{Quat, Vec3};

#[derive(Clone, Copy, Debug)]
pub enum Shape {
    Aabb(Aabb),
    Obb(Obb),
}

impl Shape {
    pub fn bounds(&self) -> Aabb {
        match self {
            Shape::Aabb(b) => *b,
            Shape::Obb(o) => o.aabb(),
        }
    }
    pub fn as_obb(&self) -> Obb {
        match self {
            Shape::Aabb(b) => Obb::from_aabb(b),
            Shape::Obb(o) => *o,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct StaticBody {
    pub shape: Shape,
    pub user: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct PropDesc {
    pub pos: Vec3,
    pub rot: Quat,
    pub half: Vec3,
    pub vel: Vec3,
    pub ang_vel: Vec3,
    pub mass: f32,
    pub restitution: f32,
    pub friction: f32,
    /// Keep upright (crates); otherwise tumbles (gibs, debris).
    pub lock_rotation: bool,
    /// Blocks characters (crates) or not (small gibs).
    pub solid_to_characters: bool,
    pub user: u32,
}

impl Default for PropDesc {
    fn default() -> Self {
        Self {
            pos: Vec3::ZERO,
            rot: Quat::IDENTITY,
            half: Vec3::splat(0.25),
            vel: Vec3::ZERO,
            ang_vel: Vec3::ZERO,
            mass: 10.0,
            restitution: 0.25,
            friction: 0.4,
            lock_rotation: false,
            solid_to_characters: false,
            user: 0,
        }
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Prop {
    pub alive: bool,
    pub gen: u32,
    pub pos: Vec3,
    pub prev_pos: Vec3,
    pub rot: Quat,
    pub prev_rot: Quat,
    pub half: Vec3,
    pub vel: Vec3,
    pub ang_vel: Vec3,
    pub inv_mass: f32,
    pub restitution: f32,
    pub friction: f32,
    pub lock_rotation: bool,
    pub solid_to_characters: bool,
    pub sleeping: bool,
    pub grounded: bool,
    sleep_time: f32,
    pub age: f32,
    pub user: u32,
}

impl Prop {
    pub fn obb(&self) -> Obb {
        Obb::new(self.pos, self.half, if self.lock_rotation { Quat::IDENTITY } else { self.rot })
    }
    fn ext(&self) -> Vec3 {
        if self.lock_rotation {
            self.half
        } else {
            extents(&self.rot.axes(), self.half)
        }
    }
    pub fn bounds(&self) -> Aabb {
        Aabb::from_center_half(self.pos, self.ext())
    }
    pub fn wake(&mut self) {
        self.sleeping = false;
        self.sleep_time = 0.0;
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PropId {
    pub index: u32,
    pub gen: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HitKind {
    Static(u32),
    Prop(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct RayHit {
    pub t: f32,
    pub point: Vec3,
    pub normal: Vec3,
    pub kind: HitKind,
}

#[derive(Clone, Copy, Debug)]
pub struct SweepHit {
    /// Fraction of the requested motion travelled (0..1).
    pub t: f32,
    pub normal: Vec3,
    pub kind: HitKind,
}

pub const Q_STATIC: u32 = 1;
/// All live props.
pub const Q_PROPS: u32 = 2;
/// Only props flagged `solid_to_characters`.
pub const Q_SOLID_PROPS: u32 = 4;

#[derive(Clone, Copy, Debug)]
pub struct QueryFilter {
    pub mask: u32,
    pub ignore_prop: u32,
}

impl QueryFilter {
    pub const STATIC: QueryFilter = QueryFilter { mask: Q_STATIC, ignore_prop: u32::MAX };
    pub const ALL: QueryFilter = QueryFilter { mask: Q_STATIC | Q_PROPS, ignore_prop: u32::MAX };
    pub const CHARACTER: QueryFilter = QueryFilter { mask: Q_STATIC | Q_SOLID_PROPS, ignore_prop: u32::MAX };
}

#[derive(Clone, Copy, Debug, Default)]
pub struct PhysicsStats {
    pub props_alive: u32,
    pub props_awake: u32,
    pub prop_contacts: u32,
}

pub struct PhysicsWorld {
    pub gravity: f32,
    statics: Vec<StaticBody>,
    static_bounds: Vec<Aabb>,
    static_hash: SpatialHash,
    props: Vec<Prop>,
    prop_bounds: Vec<Aabb>,
    prop_hash: SpatialHash,
    pub stats: PhysicsStats,
}

impl PhysicsWorld {
    /// `max_props` is a hard cap; the pool never grows.
    pub fn new(max_props: usize) -> Self {
        Self {
            gravity: 20.0,
            statics: Vec::new(),
            static_bounds: Vec::new(),
            static_hash: SpatialHash::new(4.0, 16, 1, 1),
            props: vec![Prop::default(); max_props],
            prop_bounds: vec![Aabb::new(Vec3::ZERO, Vec3::ZERO); max_props],
            prop_hash: SpatialHash::new(2.0, (max_props * 4).max(64), max_props, max_props * 8),
            stats: PhysicsStats::default(),
        }
    }

    // ------------------------------------------------------------ statics

    /// Load-time only. Call `finalize_statics` afterwards.
    pub fn add_static(&mut self, shape: Shape, user: u32) -> u32 {
        self.statics.push(StaticBody { shape, user });
        self.static_bounds.push(shape.bounds());
        (self.statics.len() - 1) as u32
    }

    pub fn add_box(&mut self, center: Vec3, half: Vec3, user: u32) -> u32 {
        self.add_static(Shape::Aabb(Aabb::from_center_half(center, half)), user)
    }

    /// Build the static broadphase. Call once after loading the level.
    pub fn finalize_statics(&mut self) {
        let n = self.statics.len().max(1);
        self.static_hash = SpatialHash::new(4.0, (n * 8).max(256), n, n * 64);
        self.static_hash.build(&self.static_bounds, |_| true);
    }

    pub fn statics(&self) -> &[StaticBody] {
        &self.statics
    }

    // ------------------------------------------------------------ props

    pub fn props(&self) -> &[Prop] {
        &self.props
    }

    pub fn prop(&self, id: PropId) -> Option<&Prop> {
        self.props.get(id.index as usize).filter(|p| p.alive && p.gen == id.gen)
    }

    pub fn prop_mut(&mut self, id: PropId) -> Option<&mut Prop> {
        self.props.get_mut(id.index as usize).filter(|p| p.alive && p.gen == id.gen)
    }

    /// Spawn a prop. When the pool is full and `recycle` is set, the oldest
    /// prop is replaced; otherwise `None`.
    pub fn spawn_prop(&mut self, d: &PropDesc, recycle: bool) -> Option<PropId> {
        let slot = match self.props.iter().position(|p| !p.alive) {
            Some(i) => i,
            None if recycle => {
                let mut oldest = 0;
                for (i, p) in self.props.iter().enumerate() {
                    if p.age > self.props[oldest].age {
                        oldest = i;
                    }
                }
                oldest
            }
            None => return None,
        };
        let gen = self.props[slot].gen.wrapping_add(1);
        self.props[slot] = Prop {
            alive: true,
            gen,
            pos: d.pos,
            prev_pos: d.pos,
            rot: d.rot,
            prev_rot: d.rot,
            half: d.half,
            vel: d.vel,
            ang_vel: d.ang_vel,
            inv_mass: if d.mass > 0.0 { 1.0 / d.mass } else { 0.0 },
            restitution: d.restitution,
            friction: d.friction,
            lock_rotation: d.lock_rotation,
            solid_to_characters: d.solid_to_characters,
            sleeping: false,
            grounded: false,
            sleep_time: 0.0,
            age: 0.0,
            user: d.user,
        };
        self.prop_bounds[slot] = self.props[slot].bounds();
        self.rebuild_prop_hash();
        Some(PropId { index: slot as u32, gen })
    }

    pub fn remove_prop(&mut self, id: PropId) {
        if let Some(p) = self.prop_mut(id) {
            p.alive = false;
            self.rebuild_prop_hash();
        }
    }

    /// Apply a velocity change to a prop (explosions, impacts, character pushes).
    pub fn push_prop(&mut self, index: u32, dv: Vec3, dw: Vec3) {
        if let Some(p) = self.props.get_mut(index as usize) {
            if p.alive && p.inv_mass > 0.0 {
                p.vel += dv;
                p.ang_vel += dw;
                p.wake();
            }
        }
    }

    fn rebuild_prop_hash(&mut self) {
        let props = &self.props;
        self.prop_hash.build(&self.prop_bounds, |i| props[i].alive);
    }

    // ------------------------------------------------------------ queries

    pub fn raycast(&self, o: Vec3, d: Vec3, max_t: f32, f: QueryFilter) -> Option<RayHit> {
        let mut best: Option<(HitKind, Hit)> = None;
        if f.mask & Q_STATIC != 0 {
            let statics = &self.statics;
            let ray = |id: u32| match &statics[id as usize].shape {
                Shape::Aabb(b) => ray_aabb(o, d, b, max_t),
                Shape::Obb(b) => ray_obb(o, d, b, max_t),
            };
            if let Some((id, _)) = self.static_hash.raycast(o, d, max_t, |id| ray(id).map(|h| h.t)) {
                if let Some(h) = ray(id) {
                    best = Some((HitKind::Static(id), h));
                }
            }
        }
        if f.mask & (Q_PROPS | Q_SOLID_PROPS) != 0 {
            let props = &self.props;
            let lim = best.map(|b| b.1.t).unwrap_or(max_t);
            if let Some((id, _)) = self.prop_hash.raycast(o, d, lim, |id| {
                let p = &props[id as usize];
                if !p.alive || id == f.ignore_prop || (f.mask & Q_PROPS == 0 && !p.solid_to_characters) {
                    return None;
                }
                ray_obb(o, d, &p.obb(), lim).map(|h| h.t)
            }) {
                if let Some(h) = ray_obb(o, d, &props[id as usize].obb(), lim) {
                    best = Some((HitKind::Prop(id), h));
                }
            }
        }
        best.map(|(kind, h)| RayHit { t: h.t, point: o + d * h.t, normal: h.normal, kind })
    }

    /// Sweep an axis-aligned box (centre `c`, half `h`) by `delta`.
    pub fn sweep_box(&self, c: Vec3, h: Vec3, delta: Vec3, f: QueryFilter) -> Option<SweepHit> {
        let swept = Aabb::from_center_half(c, h).swept(delta);
        let mut best: Option<SweepHit> = None;
        let mut consider = |hit: Option<Hit>, kind: HitKind| {
            if let Some(hit) = hit {
                let better = match &best {
                    None => true,
                    // Prefer the earlier hit; on ties prefer the more opposing normal.
                    Some(b) => hit.t < b.t - 1e-6 || (hit.t <= b.t + 1e-6 && hit.normal.dot(delta) < b.normal.dot(delta)),
                };
                if better {
                    best = Some(SweepHit { t: hit.t, normal: hit.normal, kind });
                }
            }
        };
        if f.mask & Q_STATIC != 0 {
            let statics = &self.statics;
            let bounds = &self.static_bounds;
            self.static_hash.query(&swept, |id| {
                if !bounds[id as usize].overlaps(&swept) {
                    return;
                }
                let hit = match &statics[id as usize].shape {
                    Shape::Aabb(b) => sweep_aabb_aabb(c, h, delta, b),
                    Shape::Obb(b) => sweep_aabb_obb(c, h, delta, b),
                };
                consider(hit, HitKind::Static(id));
            });
        }
        if f.mask & (Q_PROPS | Q_SOLID_PROPS) != 0 {
            let props = &self.props;
            self.prop_hash.query(&swept, |id| {
                let p = &props[id as usize];
                if !p.alive || id == f.ignore_prop || (f.mask & Q_PROPS == 0 && !p.solid_to_characters) {
                    return;
                }
                let b = p.bounds();
                if b.overlaps(&swept) {
                    consider(sweep_aabb_aabb(c, h, delta, &b), HitKind::Prop(id));
                }
            });
        }
        best
    }

    /// True if the box overlaps anything matching the filter.
    pub fn overlaps_box(&self, c: Vec3, h: Vec3, f: QueryFilter) -> bool {
        let b = Aabb::from_center_half(c, h);
        let probe = Obb::from_aabb(&b);
        let mut hit = false;
        if f.mask & Q_STATIC != 0 {
            let statics = &self.statics;
            let bounds = &self.static_bounds;
            self.static_hash.query(&b, |id| {
                if !hit && bounds[id as usize].overlaps(&b) {
                    hit = obb_obb_mtv(&statics[id as usize].shape.as_obb(), &probe).is_some_and(|m| m.1 > 1e-3);
                }
            });
        }
        if !hit && f.mask & (Q_PROPS | Q_SOLID_PROPS) != 0 {
            let props = &self.props;
            self.prop_hash.query(&b, |id| {
                let p = &props[id as usize];
                if !hit && p.alive && (f.mask & Q_PROPS != 0 || p.solid_to_characters) && id != f.ignore_prop {
                    hit = p.bounds().overlaps(&b);
                }
            });
        }
        hit
    }

    // ------------------------------------------------------------ simulation

    /// Advance all props by one fixed step.
    pub fn step(&mut self, dt: f32) {
        let mut stats = PhysicsStats::default();
        for i in 0..self.props.len() {
            let mut p = self.props[i];
            if !p.alive {
                continue;
            }
            stats.props_alive += 1;
            p.age += dt;
            p.prev_pos = p.pos;
            p.prev_rot = p.rot;
            if p.sleeping {
                self.props[i] = p;
                continue;
            }
            stats.props_awake += 1;
            p.vel.y -= self.gravity * dt;
            let ext = p.ext();
            let mut remaining = p.vel * dt;
            p.grounded = false;
            for _ in 0..3 {
                let len = remaining.length();
                if len < 1e-6 {
                    break;
                }
                match self.sweep_box(p.pos, ext, remaining, QueryFilter::STATIC) {
                    None => {
                        p.pos += remaining;
                        break;
                    }
                    Some(h) => {
                        let mt = (h.t - 1e-3 / len).max(0.0);
                        p.pos += remaining * mt;
                        let n = h.normal;
                        let vn = p.vel.dot(n);
                        if vn < 0.0 {
                            let vt = p.vel - n * vn;
                            let bounce = if -vn > 2.0 { p.restitution } else { 0.0 };
                            p.vel = vt * (1.0 - p.friction.min(1.0) * 0.5) - n * (vn * bounce);
                            if !p.lock_rotation {
                                let r = (p.half.x + p.half.y + p.half.z) / 3.0;
                                p.ang_vel += n.cross(vt) * (0.5 / r.max(0.05));
                            }
                        }
                        if n.y > 0.7 {
                            p.grounded = true;
                        }
                        remaining *= 1.0 - mt;
                        remaining = remaining - n * remaining.dot(n);
                    }
                }
            }
            if p.grounded {
                let k = (1.0 - 5.0 * dt * p.friction.max(0.2) * 2.0).max(0.0);
                p.vel.x *= k;
                p.vel.z *= k;
                p.ang_vel *= (1.0 - 8.0 * dt).max(0.0);
            }
            p.ang_vel *= (1.0 - 0.3 * dt).max(0.0);
            if !p.lock_rotation {
                p.rot = p.rot.integrate(p.ang_vel, dt);
            }
            self.depenetrate_static(&mut p);
            if p.grounded && p.vel.length_sq() < 0.01 && p.ang_vel.length_sq() < 0.05 {
                p.sleep_time += dt;
                if p.sleep_time > 0.4 {
                    p.sleeping = true;
                    p.vel = Vec3::ZERO;
                    p.ang_vel = Vec3::ZERO;
                }
            } else {
                p.sleep_time = 0.0;
            }
            self.props[i] = p;
            self.prop_bounds[i] = p.bounds();
        }
        self.rebuild_prop_hash();
        stats.prop_contacts = self.solve_prop_pairs();
        self.stats = stats;
    }

    fn depenetrate_static(&self, p: &mut Prop) {
        let b = p.bounds();
        let obb = p.obb();
        let statics = &self.statics;
        let bounds = &self.static_bounds;
        // Resolve the deepest overlap this step; others resolve on later steps.
        let mut push = Vec3::ZERO;
        let mut deepest = 1e-4;
        self.static_hash.query(&b, |id| {
            if !bounds[id as usize].overlaps(&b) {
                return;
            }
            if let Some((n, depth)) = obb_obb_mtv(&statics[id as usize].shape.as_obb(), &obb) {
                if depth > deepest {
                    deepest = depth;
                    push = n * depth;
                }
            }
        });
        if push.length_sq() > 0.0 {
            p.pos += push;
            let n = push.normalize_or_zero();
            let vn = p.vel.dot(n);
            if vn < 0.0 {
                p.vel -= n * vn;
            }
            if n.y > 0.7 {
                p.grounded = true;
            }
        }
    }

    fn solve_prop_pairs(&mut self) -> u32 {
        let mut contacts = 0;
        let hash = &self.prop_hash;
        let props = &mut self.props;
        let bounds = &self.prop_bounds;
        for i in 0..props.len() {
            if !props[i].alive {
                continue;
            }
            hash.query(&bounds[i], |j| {
                let j = j as usize;
                if j <= i || !props[j].alive || (props[i].sleeping && props[j].sleeping) {
                    return;
                }
                let (a, b) = (bounds[i], bounds[j]);
                if !a.overlaps(&b) {
                    return;
                }
                // AABB minimum translation axis.
                let d = b.center() - a.center();
                let o = a.half() + b.half() - d.abs();
                let (axis, depth) = if o.x < o.y && o.x < o.z {
                    (0, o.x)
                } else if o.y < o.z {
                    (1, o.y)
                } else {
                    (2, o.z)
                };
                if depth <= 0.0 {
                    return;
                }
                let mut n = Vec3::ZERO;
                n.set(axis, if d.get(axis) < 0.0 { -1.0 } else { 1.0 });
                let (ia, ib) = (props[i].inv_mass, props[j].inv_mass);
                let sum = ia + ib;
                if sum <= 0.0 {
                    return;
                }
                contacts += 1;
                props[i].pos -= n * (depth * ia / sum);
                props[j].pos += n * (depth * ib / sum);
                let rel = (props[j].vel - props[i].vel).dot(n);
                if rel < 0.0 {
                    let e = props[i].restitution.min(props[j].restitution);
                    let jimp = -(1.0 + e) * rel / sum;
                    props[i].vel -= n * (jimp * ia);
                    props[j].vel += n * (jimp * ib);
                    props[i].wake();
                    props[j].wake();
                }
            });
        }
        contacts
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn floor_world() -> PhysicsWorld {
        let mut w = PhysicsWorld::new(8);
        w.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(50.0, 0.5, 50.0), 0);
        w.finalize_statics();
        w
    }

    #[test]
    fn raycast_hits_floor_and_props() {
        let mut w = floor_world();
        let h = w.raycast(Vec3::new(0.0, 5.0, 0.0), -Vec3::Y, 100.0, QueryFilter::ALL).unwrap();
        assert!((h.t - 5.0).abs() < 1e-4);
        assert_eq!(h.normal, Vec3::Y);
        w.spawn_prop(&PropDesc { pos: Vec3::new(0.0, 2.0, 0.0), ..Default::default() }, false).unwrap();
        let h = w.raycast(Vec3::new(0.0, 5.0, 0.0), -Vec3::Y, 100.0, QueryFilter::ALL).unwrap();
        assert!(matches!(h.kind, HitKind::Prop(_)));
        let h = w.raycast(Vec3::new(0.0, 5.0, 0.0), -Vec3::Y, 100.0, QueryFilter::STATIC).unwrap();
        assert!(matches!(h.kind, HitKind::Static(_)));
    }

    #[test]
    fn prop_falls_rests_and_sleeps() {
        let mut w = floor_world();
        let id = w
            .spawn_prop(
                &PropDesc {
                    pos: Vec3::new(0.0, 5.0, 0.0),
                    ang_vel: Vec3::new(3.0, 1.0, 0.0),
                    vel: Vec3::new(2.0, 0.0, 0.0),
                    ..Default::default()
                },
                false,
            )
            .unwrap();
        for _ in 0..600 {
            w.step(1.0 / 60.0);
        }
        let p = w.prop(id).unwrap();
        assert!(p.sleeping, "{p:?}");
        // Resting on the floor: OBB bottom near y = 0, not sunk or floating much.
        let low = p.obb().aabb().min.y;
        assert!(low > -0.05 && low < 0.2, "low {low}");
    }

    #[test]
    fn pool_is_capped_and_recycles() {
        let mut w = floor_world();
        for i in 0..8 {
            assert!(w.spawn_prop(&PropDesc { pos: Vec3::new(i as f32, 1.0, 0.0), ..Default::default() }, false).is_some());
            w.step(1.0 / 60.0);
        }
        assert!(w.spawn_prop(&PropDesc::default(), false).is_none());
        let id = w.spawn_prop(&PropDesc::default(), true).unwrap();
        assert_eq!(id.index, 0, "oldest recycled");
        assert_eq!(w.props().len(), 8);
    }

    #[test]
    fn props_do_not_overlap_after_stacking() {
        let mut w = floor_world();
        for k in 0..2 {
            w.spawn_prop(
                &PropDesc { pos: Vec3::new(0.0, 0.5 + k as f32 * 0.6, 0.0), half: Vec3::splat(0.5), lock_rotation: true, ..Default::default() },
                false,
            );
        }
        for _ in 0..240 {
            w.step(1.0 / 60.0);
        }
        let a = w.props()[0].bounds();
        let b = w.props()[1].bounds();
        let pen = (a.max.y.min(b.max.y) - a.min.y.max(b.min.y)).max(0.0);
        let sep_x = (a.center().x - b.center().x).abs();
        assert!(pen < 0.05 || sep_x > 0.95, "pen {pen} sep {sep_x}");
    }
}
