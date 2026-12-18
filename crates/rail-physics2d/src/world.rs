//! 2D rigid bodies: circles and axis-aligned boxes, impulse solver with
//! restitution and friction, sort-and-sweep broadphase, sensors with
//! enter/exit events, raycasts, distance joints. +Y is up.
//! Fixed capacity: no allocation after `World2D::new`.

use rail_math::Vec2;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape2D {
    Circle { r: f32 },
    /// Axis-aligned box (does not rotate).
    Box { half: Vec2 },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyKind {
    Static,
    Dynamic,
    /// Moved by the game (velocity integrated, unaffected by contacts).
    Kinematic,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct BodyId {
    pub index: u32,
    pub gen: u32,
}

#[derive(Clone, Copy, Debug)]
pub struct BodyDesc {
    pub kind: BodyKind,
    pub shape: Shape2D,
    pub pos: Vec2,
    pub vel: Vec2,
    pub mass: f32,
    pub restitution: f32,
    pub friction: f32,
    pub gravity_scale: f32,
    /// Reports overlaps, no collision response.
    pub sensor: bool,
    /// Collision layer bits / which layers this body collides with.
    pub layer: u32,
    pub mask: u32,
    pub user: u32,
}

impl Default for BodyDesc {
    fn default() -> Self {
        Self {
            kind: BodyKind::Dynamic,
            shape: Shape2D::Box { half: Vec2::splat(0.5) },
            pos: Vec2::ZERO,
            vel: Vec2::ZERO,
            mass: 1.0,
            restitution: 0.1,
            friction: 0.5,
            gravity_scale: 1.0,
            sensor: false,
            layer: 1,
            mask: u32::MAX,
            user: 0,
        }
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Body2D {
    pub alive: bool,
    pub gen: u32,
    pub kind: BodyKind,
    pub shape: Shape2D,
    pub pos: Vec2,
    pub prev_pos: Vec2,
    pub vel: Vec2,
    pub inv_mass: f32,
    pub restitution: f32,
    pub friction: f32,
    pub gravity_scale: f32,
    pub sensor: bool,
    pub layer: u32,
    pub mask: u32,
    pub user: u32,
    /// Touching something below (normal mostly +Y) this step.
    pub grounded: bool,
}

impl Body2D {
    fn empty() -> Self {
        Self {
            alive: false,
            gen: 0,
            kind: BodyKind::Static,
            shape: Shape2D::Circle { r: 0.0 },
            pos: Vec2::ZERO,
            prev_pos: Vec2::ZERO,
            vel: Vec2::ZERO,
            inv_mass: 0.0,
            restitution: 0.0,
            friction: 0.0,
            gravity_scale: 0.0,
            sensor: false,
            layer: 0,
            mask: 0,
            user: 0,
            grounded: false,
        }
    }

    pub fn half_extents(&self) -> Vec2 {
        match self.shape {
            Shape2D::Circle { r } => Vec2::splat(r),
            Shape2D::Box { half } => half,
        }
    }

    pub fn aabb(&self) -> (Vec2, Vec2) {
        let h = self.half_extents();
        (self.pos - h, self.pos + h)
    }

    /// Interpolated position for rendering between fixed steps.
    pub fn render_pos(&self, alpha: f32) -> Vec2 {
        self.prev_pos.lerp(self.pos, alpha)
    }
}

#[derive(Clone, Copy, Debug)]
pub struct Contact {
    pub a: u32,
    pub b: u32,
    /// From a to b.
    pub normal: Vec2,
    pub depth: f32,
    pub point: Vec2,
    /// Accumulated normal / tangent impulse (solver state).
    pub jn: f32,
    pub jt: f32,
    target_vn: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SensorEvent {
    Enter { sensor: u32, body: u32 },
    Exit { sensor: u32, body: u32 },
}

#[derive(Clone, Copy, Debug)]
pub struct RayHit2D {
    pub body: BodyId,
    pub t: f32,
    pub point: Vec2,
    pub normal: Vec2,
}

#[derive(Clone, Copy, Debug)]
pub struct DistanceJoint2D {
    pub a: BodyId,
    /// `None` = world anchor `anchor_b`.
    pub b: Option<BodyId>,
    pub anchor_b: Vec2,
    pub min: f32,
    pub max: f32,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct Stats2D {
    pub bodies: u32,
    pub pairs_tested: u32,
    pub contacts: u32,
}

pub struct World2D {
    pub gravity: Vec2,
    pub iterations: u32,
    bodies: Vec<Body2D>,
    free: Vec<u32>,
    order: Vec<u32>,
    contacts: Vec<Contact>,
    /// Previous step's impulses per pair, sorted (warm starting).
    warm: Vec<(u32, u32, f32, f32)>,
    sensor_now: Vec<(u32, u32)>,
    sensor_prev: Vec<(u32, u32)>,
    events: Vec<SensorEvent>,
    joints: Vec<DistanceJoint2D>,
    pub stats: Stats2D,
}

fn overlap(a: &Body2D, b: &Body2D) -> Option<(Vec2, f32, Vec2)> {
    match (a.shape, b.shape) {
        (Shape2D::Circle { r: ra }, Shape2D::Circle { r: rb }) => {
            let d = b.pos - a.pos;
            let l2 = d.length_sq();
            let rs = ra + rb;
            if l2 >= rs * rs {
                return None;
            }
            let l = l2.sqrt();
            let n = if l > 1e-6 { d * (1.0 / l) } else { Vec2::new(0.0, 1.0) };
            Some((n, rs - l, a.pos + n * ra))
        }
        (Shape2D::Box { half: ha }, Shape2D::Box { half: hb }) => {
            let d = b.pos - a.pos;
            let ox = ha.x + hb.x - d.x.abs();
            let oy = ha.y + hb.y - d.y.abs();
            if ox <= 0.0 || oy <= 0.0 {
                return None;
            }
            let lo = (a.pos - ha).max(b.pos - hb);
            let hi = (a.pos + ha).min(b.pos + hb);
            let p = (lo + hi) * 0.5;
            if ox < oy {
                Some((Vec2::new(d.x.signum(), 0.0), ox, p))
            } else {
                Some((Vec2::new(0.0, if d.y >= 0.0 { 1.0 } else { -1.0 }), oy, p))
            }
        }
        (Shape2D::Box { half }, Shape2D::Circle { r }) => box_circle(a.pos, half, b.pos, r),
        (Shape2D::Circle { r }, Shape2D::Box { half }) => box_circle(b.pos, half, a.pos, r).map(|(n, d, p)| (-n, d, p)),
    }
}

/// Box at `bp` vs circle at `cp`; normal from box to circle.
fn box_circle(bp: Vec2, half: Vec2, cp: Vec2, r: f32) -> Option<(Vec2, f32, Vec2)> {
    let d = cp - bp;
    let cl = Vec2::new(d.x.clamp(-half.x, half.x), d.y.clamp(-half.y, half.y));
    let inside = cl == d;
    if inside {
        // Centre inside the box: push out along the shallowest axis.
        let ox = half.x - d.x.abs();
        let oy = half.y - d.y.abs();
        return if ox < oy {
            let n = Vec2::new(d.x.signum(), 0.0);
            Some((n, ox + r, bp + Vec2::new(half.x * n.x, d.y)))
        } else {
            let n = Vec2::new(0.0, if d.y >= 0.0 { 1.0 } else { -1.0 });
            Some((n, oy + r, bp + Vec2::new(d.x, half.y * n.y)))
        };
    }
    let diff = d - cl;
    let l2 = diff.length_sq();
    if l2 >= r * r {
        return None;
    }
    let l = l2.sqrt();
    Some((diff * (1.0 / l.max(1e-6)), r - l, bp + cl))
}

impl World2D {
    pub fn new(max_bodies: usize, max_contacts: usize, max_joints: usize) -> Self {
        Self {
            gravity: Vec2::new(0.0, -30.0),
            iterations: 6,
            bodies: vec![Body2D::empty(); max_bodies],
            free: (0..max_bodies as u32).rev().collect(),
            order: Vec::with_capacity(max_bodies),
            contacts: Vec::with_capacity(max_contacts),
            warm: Vec::with_capacity(max_contacts),
            sensor_now: Vec::with_capacity(max_contacts),
            sensor_prev: Vec::with_capacity(max_contacts),
            events: Vec::with_capacity(max_contacts),
            joints: Vec::with_capacity(max_joints),
            stats: Stats2D::default(),
        }
    }

    pub fn add(&mut self, d: &BodyDesc) -> Option<BodyId> {
        let i = self.free.pop()?;
        let b = &mut self.bodies[i as usize];
        let gen = b.gen.wrapping_add(1);
        *b = Body2D {
            alive: true,
            gen,
            kind: d.kind,
            shape: d.shape,
            pos: d.pos,
            prev_pos: d.pos,
            vel: d.vel,
            inv_mass: if d.kind == BodyKind::Dynamic && d.mass > 0.0 { 1.0 / d.mass } else { 0.0 },
            restitution: d.restitution,
            friction: d.friction,
            gravity_scale: d.gravity_scale,
            sensor: d.sensor,
            layer: d.layer,
            mask: d.mask,
            user: d.user,
            grounded: false,
        };
        self.order.push(i);
        Some(BodyId { index: i, gen })
    }

    /// Static boxes for every run of solid cells in a grid (`solid(x, y)`,
    /// row 0 at the top). Cells are `tile` wide; `origin` is the top-left
    /// corner in world space. Returns the number of boxes added.
    pub fn add_grid_solids(&mut self, w: usize, h: usize, tile: f32, origin: Vec2, solid: impl Fn(usize, usize) -> bool, user: u32) -> usize {
        let mut n = 0;
        for y in 0..h {
            let mut x = 0;
            while x < w {
                if !solid(x, y) {
                    x += 1;
                    continue;
                }
                let x0 = x;
                while x < w && solid(x, y) {
                    x += 1;
                }
                let len = (x - x0) as f32 * tile;
                let center = Vec2::new(origin.x + x0 as f32 * tile + len * 0.5, origin.y - (y as f32 + 0.5) * tile);
                let d = BodyDesc { kind: BodyKind::Static, shape: Shape2D::Box { half: Vec2::new(len * 0.5, tile * 0.5) }, pos: center, user, ..Default::default() };
                if self.add(&d).is_some() {
                    n += 1;
                }
            }
        }
        n
    }

    pub fn remove(&mut self, id: BodyId) {
        if let Some(b) = self.bodies.get_mut(id.index as usize) {
            if b.alive && b.gen == id.gen {
                b.alive = false;
                self.free.push(id.index);
                if let Some(p) = self.order.iter().position(|&o| o == id.index) {
                    self.order.swap_remove(p);
                }
                self.joints.retain(|j| j.a != id && j.b != Some(id));
            }
        }
    }

    pub fn get(&self, id: BodyId) -> Option<&Body2D> {
        self.bodies.get(id.index as usize).filter(|b| b.alive && b.gen == id.gen)
    }

    pub fn get_mut(&mut self, id: BodyId) -> Option<&mut Body2D> {
        self.bodies.get_mut(id.index as usize).filter(|b| b.alive && b.gen == id.gen)
    }

    pub fn id_of(&self, index: u32) -> Option<BodyId> {
        self.bodies.get(index as usize).filter(|b| b.alive).map(|b| BodyId { index, gen: b.gen })
    }

    pub fn add_joint(&mut self, j: DistanceJoint2D) -> bool {
        if self.joints.len() == self.joints.capacity() {
            return false;
        }
        self.joints.push(j);
        true
    }

    pub fn contacts(&self) -> &[Contact] {
        &self.contacts
    }

    pub fn sensor_events(&self) -> &[SensorEvent] {
        &self.events
    }

    /// Advance one fixed step.
    pub fn step(&mut self, dt: f32) {
        // Integrate.
        for &i in &self.order {
            let b = &mut self.bodies[i as usize];
            b.prev_pos = b.pos;
            b.grounded = false;
            if b.kind == BodyKind::Dynamic {
                b.vel += self.gravity * (b.gravity_scale * dt);
            }
            if b.kind != BodyKind::Static {
                b.pos += b.vel * dt;
            }
        }
        // Broadphase: sort by min x, sweep.
        let bodies = &self.bodies;
        self.order.sort_unstable_by(|&a, &b| {
            let (ax, bx) = (bodies[a as usize].aabb().0.x, bodies[b as usize].aabb().0.x);
            ax.total_cmp(&bx)
        });
        self.contacts.clear();
        std::mem::swap(&mut self.sensor_prev, &mut self.sensor_now);
        self.sensor_now.clear();
        let mut stats = Stats2D { bodies: self.order.len() as u32, ..Default::default() };
        for oi in 0..self.order.len() {
            let ia = self.order[oi] as usize;
            let a = self.bodies[ia];
            let (_, amax) = a.aabb();
            for &ib in &self.order[oi + 1..] {
                let b = &self.bodies[ib as usize];
                let (bmin, bmax) = b.aabb();
                if bmin.x > amax.x {
                    break;
                }
                if bmax.y < a.aabb().0.y || bmin.y > amax.y {
                    continue;
                }
                if a.layer & b.mask == 0 || b.layer & a.mask == 0 {
                    continue;
                }
                if a.kind == BodyKind::Static && b.kind == BodyKind::Static {
                    continue;
                }
                let movable = a.kind == BodyKind::Dynamic || b.kind == BodyKind::Dynamic;
                let sensor = a.sensor || b.sensor;
                if !movable && !sensor {
                    continue;
                }
                stats.pairs_tested += 1;
                let Some((n, depth, p)) = overlap(&a, b) else { continue };
                if sensor {
                    let (s, o) = if a.sensor { (ia as u32, ib) } else { (ib, ia as u32) };
                    if self.sensor_now.len() < self.sensor_now.capacity() {
                        self.sensor_now.push((s, o));
                    }
                    continue;
                }
                if self.contacts.len() < self.contacts.capacity() {
                    let vn0 = (b.vel - a.vel).dot(n);
                    let e = if vn0 < -1.0 { a.restitution.max(b.restitution) } else { 0.0 };
                    let (pa, pb) = (ia as u32, ib);
                    let (jn, jt) = match self.warm.binary_search_by(|w| (w.0, w.1).cmp(&(pa.min(pb), pa.max(pb)))) {
                        // A swapped pair also swaps the normal, so both impulses keep their sign.
                        Ok(k) if e == 0.0 => (self.warm[k].2 * 0.9, self.warm[k].3 * 0.9),
                        _ => (0.0, 0.0),
                    };
                    self.contacts.push(Contact { a: pa, b: pb, normal: n, depth, point: p, jn, jt, target_vn: -e * vn0 });
                }
            }
        }
        stats.contacts = self.contacts.len() as u32;
        // Warm start: apply last step's impulses first.
        for c in &self.contacts {
            let imp = c.normal * c.jn + c.normal.perp() * c.jt;
            let (wa, wb) = (self.bodies[c.a as usize].inv_mass, self.bodies[c.b as usize].inv_mass);
            self.bodies[c.a as usize].vel -= imp * wa;
            self.bodies[c.b as usize].vel += imp * wb;
        }
        // Resolve velocities: sequential impulses with accumulated clamping.
        for _ in 0..self.iterations {
            for c in 0..self.contacts.len() {
                let ct = self.contacts[c];
                let (a, b, n) = (ct.a as usize, ct.b as usize, ct.normal);
                let (wa, wb) = (self.bodies[a].inv_mass, self.bodies[b].inv_mass);
                let wsum = wa + wb;
                if wsum <= 0.0 {
                    continue;
                }
                let rv = self.bodies[b].vel - self.bodies[a].vel;
                let vn = rv.dot(n);
                let new_jn = (ct.jn + (ct.target_vn - vn) / wsum).max(0.0);
                let dj = new_jn - ct.jn;
                let mut imp = n * dj;
                // Coulomb friction along the tangent, bounded by the normal impulse.
                let t = n.perp();
                let vt = (rv + n * (dj * wsum)).dot(t);
                let mu = (self.bodies[a].friction * self.bodies[b].friction).sqrt();
                let new_jt = (ct.jt - vt / wsum).clamp(-new_jn * mu, new_jn * mu);
                imp += t * (new_jt - ct.jt);
                self.contacts[c].jn = new_jn;
                self.contacts[c].jt = new_jt;
                self.bodies[a].vel -= imp * wa;
                self.bodies[b].vel += imp * wb;
            }
        }
        self.warm.clear();
        for c in &self.contacts {
            self.warm.push((c.a.min(c.b), c.a.max(c.b), c.jn, c.jt));
        }
        self.warm.sort_unstable_by_key(|x| (x.0, x.1));
        // Positional correction (iterated, depth re-measured) + grounded flags.
        for _ in 0..4 {
            for c in 0..self.contacts.len() {
                let Contact { a, b, .. } = self.contacts[c];
                let (ba, bb) = (self.bodies[a as usize], self.bodies[b as usize]);
                let wsum = ba.inv_mass + bb.inv_mass;
                if wsum <= 0.0 {
                    continue;
                }
                let Some((n, depth, _)) = overlap(&ba, &bb) else { continue };
                let corr = n * ((depth - 0.005).max(0.0) * 0.6 / wsum);
                self.bodies[a as usize].pos -= corr * ba.inv_mass;
                self.bodies[b as usize].pos += corr * bb.inv_mass;
            }
        }
        for c in 0..self.contacts.len() {
            let Contact { a, b, normal: n, .. } = self.contacts[c];
            if n.y > 0.7 {
                self.bodies[b as usize].grounded = true;
            }
            if n.y < -0.7 {
                self.bodies[a as usize].grounded = true;
            }
        }
        // Joints.
        for _ in 0..self.iterations {
            for k in 0..self.joints.len() {
                let j = self.joints[k];
                let Some(pa) = self.get(j.a).map(|b| (b.pos, b.inv_mass)) else { continue };
                let pb = match j.b {
                    Some(id) => match self.get(id) {
                        Some(b) => (b.pos, b.inv_mass),
                        None => continue,
                    },
                    None => (j.anchor_b, 0.0),
                };
                let d = pb.0 - pa.0;
                let len = d.length();
                let err = if len > j.max { len - j.max } else if len < j.min { len - j.min } else { 0.0 };
                let wsum = pa.1 + pb.1;
                if err.abs() < 1e-6 || wsum <= 0.0 || len < 1e-9 {
                    continue;
                }
                let corr = d * (err / len / wsum);
                let inv_dt = 1.0 / dt;
                if let Some(b) = self.get_mut(j.a) {
                    b.pos += corr * pa.1;
                    b.vel += corr * (pa.1 * inv_dt);
                }
                if let Some(id) = j.b {
                    if let Some(b) = self.get_mut(id) {
                        b.pos -= corr * pb.1;
                        b.vel -= corr * (pb.1 * inv_dt);
                    }
                }
            }
        }
        // Sensor events: diff of sorted pair lists.
        self.sensor_now.sort_unstable();
        self.sensor_now.dedup();
        self.events.clear();
        let (mut i, mut k) = (0, 0);
        while i < self.sensor_now.len() || k < self.sensor_prev.len() {
            let now = self.sensor_now.get(i).copied();
            let prev = self.sensor_prev.get(k).copied();
            let ev = match (now, prev) {
                (Some(a), Some(b)) if a == b => {
                    i += 1;
                    k += 1;
                    None
                }
                (Some(a), Some(b)) if a < b => {
                    i += 1;
                    Some(SensorEvent::Enter { sensor: a.0, body: a.1 })
                }
                (Some(a), None) => {
                    i += 1;
                    Some(SensorEvent::Enter { sensor: a.0, body: a.1 })
                }
                (_, Some(b)) => {
                    k += 1;
                    Some(SensorEvent::Exit { sensor: b.0, body: b.1 })
                }
                (None, None) => break,
            };
            if let Some(e) = ev {
                if self.events.len() < self.events.capacity() {
                    self.events.push(e);
                }
            }
        }
        self.stats = stats;
    }

    /// Closest body hit by the ray `o + d * t`, `t` in `0..max_t` (`d` unit).
    pub fn raycast(&self, o: Vec2, d: Vec2, max_t: f32, mask: u32, ignore: Option<BodyId>) -> Option<RayHit2D> {
        let mut best: Option<RayHit2D> = None;
        for &i in &self.order {
            let b = &self.bodies[i as usize];
            if b.sensor || b.layer & mask == 0 || ignore.is_some_and(|g| g.index == i) {
                continue;
            }
            let lim = best.map(|h| h.t).unwrap_or(max_t);
            let hit = match b.shape {
                Shape2D::Circle { r } => {
                    let m = o - b.pos;
                    let bq = m.dot(d);
                    let c = m.length_sq() - r * r;
                    if c > 0.0 && bq > 0.0 {
                        None
                    } else {
                        let disc = bq * bq - c;
                        if disc < 0.0 {
                            None
                        } else {
                            let t = (-bq - disc.sqrt()).max(0.0);
                            let p = o + d * t;
                            (t < lim).then(|| (t, p, (p - b.pos).normalize_or_zero()))
                        }
                    }
                }
                Shape2D::Box { half } => {
                    let (lo, hi) = (b.pos - half, b.pos + half);
                    let (mut t0, mut t1, mut n) = (0.0f32, lim, Vec2::ZERO);
                    let mut ok = true;
                    for ax in 0..2 {
                        let (oa, da, l, h) = if ax == 0 { (o.x, d.x, lo.x, hi.x) } else { (o.y, d.y, lo.y, hi.y) };
                        if da.abs() < 1e-9 {
                            if oa < l || oa > h {
                                ok = false;
                            }
                            continue;
                        }
                        let inv = 1.0 / da;
                        let (mut ta, mut tb) = ((l - oa) * inv, (h - oa) * inv);
                        let mut sign = -1.0;
                        if ta > tb {
                            std::mem::swap(&mut ta, &mut tb);
                            sign = 1.0;
                        }
                        if ta > t0 {
                            t0 = ta;
                            n = if ax == 0 { Vec2::new(sign, 0.0) } else { Vec2::new(0.0, sign) };
                        }
                        t1 = t1.min(tb);
                        if t0 > t1 {
                            ok = false;
                        }
                    }
                    (ok && t0 < lim).then(|| (t0, o + d * t0, n))
                }
            };
            if let Some((t, point, normal)) = hit {
                best = Some(RayHit2D { body: BodyId { index: i, gen: b.gen }, t, point, normal });
            }
        }
        best
    }

    /// Is the box free of non-sensor bodies matching `mask`?
    pub fn box_free(&self, center: Vec2, half: Vec2, mask: u32, ignore: Option<BodyId>) -> bool {
        let probe = Body2D { shape: Shape2D::Box { half }, pos: center, ..Body2D::empty() };
        !self.order.iter().any(|&i| {
            let b = &self.bodies[i as usize];
            !b.sensor && b.layer & mask != 0 && ignore.is_none_or(|g| g.index != i) && overlap(&probe, b).is_some_and(|o| o.1 > 1e-4)
        })
    }

    pub fn bodies(&self) -> impl Iterator<Item = (BodyId, &Body2D)> {
        self.order.iter().map(|&i| {
            let b = &self.bodies[i as usize];
            (BodyId { index: i, gen: b.gen }, b)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn ground(w: &mut World2D) {
        w.add(&BodyDesc { kind: BodyKind::Static, shape: Shape2D::Box { half: Vec2::new(50.0, 1.0) }, pos: Vec2::new(0.0, -1.0), ..Default::default() }).unwrap();
    }

    #[test]
    fn boxes_stack_and_rest() {
        let mut w = World2D::new(16, 64, 4);
        ground(&mut w);
        let ids: Vec<BodyId> = (0..4).map(|i| w.add(&BodyDesc { pos: Vec2::new(0.0, 0.6 + i as f32 * 1.2), ..Default::default() }).unwrap()).collect();
        for _ in 0..240 {
            w.step(1.0 / 60.0);
        }
        for (i, id) in ids.iter().enumerate() {
            let b = w.get(*id).unwrap();
            assert!((b.pos.y - (0.5 + i as f32)).abs() < 0.08, "box {i} at {}", b.pos.y);
            assert!(b.vel.length() < 0.2, "box {i} vel {:?}", b.vel);
            assert!(b.pos.x.abs() < 0.05);
        }
        assert!(w.get(ids[0]).unwrap().grounded);
    }

    #[test]
    fn ball_bounces_and_rolls_off_sensor() {
        let mut w = World2D::new(8, 32, 0);
        ground(&mut w);
        let zone = w.add(&BodyDesc { kind: BodyKind::Static, sensor: true, shape: Shape2D::Box { half: Vec2::new(1.0, 5.0) }, pos: Vec2::new(4.0, 2.0), ..Default::default() }).unwrap();
        let ball = w.add(&BodyDesc { shape: Shape2D::Circle { r: 0.5 }, pos: Vec2::new(0.0, 6.0), vel: Vec2::new(4.0, 0.0), restitution: 0.6, friction: 0.0, ..Default::default() }).unwrap();
        let (mut entered, mut exited, mut bounced, mut was_down) = (false, false, false, false);
        for _ in 0..200 {
            w.step(1.0 / 60.0);
            let b = *w.get(ball).unwrap();
            if b.pos.y < 0.6 {
                was_down = true;
            }
            if was_down && b.vel.y > 2.0 {
                bounced = true;
            }
            for e in w.sensor_events() {
                match *e {
                    SensorEvent::Enter { sensor, body } if sensor == zone.index && body == ball.index => entered = true,
                    SensorEvent::Exit { sensor, body } if sensor == zone.index && body == ball.index => exited = true,
                    _ => {}
                }
            }
        }
        assert!(bounced && entered && exited, "bounced {bounced} entered {entered} exited {exited}");
        assert!(w.get(ball).unwrap().pos.y > 0.4, "ball did not fall through the ground");
    }

    #[test]
    fn raycasts_and_box_queries() {
        let mut w = World2D::new(8, 8, 0);
        ground(&mut w);
        let c = w.add(&BodyDesc { kind: BodyKind::Static, shape: Shape2D::Circle { r: 1.0 }, pos: Vec2::new(5.0, 3.0), ..Default::default() }).unwrap();
        let h = w.raycast(Vec2::new(0.0, 3.0), Vec2::new(1.0, 0.0), 100.0, u32::MAX, None).unwrap();
        assert_eq!(h.body, c);
        assert!((h.t - 4.0).abs() < 1e-4 && (h.normal.x + 1.0).abs() < 1e-4);
        let g = w.raycast(Vec2::new(0.0, 3.0), Vec2::new(0.0, -1.0), 100.0, u32::MAX, None).unwrap();
        assert!((g.t - 3.0).abs() < 1e-4 && (g.normal.y - 1.0).abs() < 1e-4);
        assert!(w.raycast(Vec2::new(0.0, 3.0), Vec2::new(0.0, 1.0), 100.0, u32::MAX, None).is_none());
        assert!(w.box_free(Vec2::new(0.0, 2.0), Vec2::splat(0.5), u32::MAX, None));
        assert!(!w.box_free(Vec2::new(0.0, 0.2), Vec2::splat(0.5), u32::MAX, None));
    }

    #[test]
    fn grid_solids_merge_runs_and_joint_holds() {
        let rows = ["####..##", "........", "########"];
        let mut w = World2D::new(32, 32, 2);
        let n = w.add_grid_solids(8, 3, 1.0, Vec2::new(0.0, 3.0), |x, y| rows[y].as_bytes()[x] == b'#', 9);
        assert_eq!(n, 3);
        let ball = w.add(&BodyDesc { shape: Shape2D::Circle { r: 0.2 }, pos: Vec2::new(10.0, 10.0), ..Default::default() }).unwrap();
        assert!(w.add_joint(DistanceJoint2D { a: ball, b: None, anchor_b: Vec2::new(10.0, 12.0), min: 0.0, max: 2.0 }));
        for _ in 0..120 {
            w.step(1.0 / 60.0);
            assert!((w.get(ball).unwrap().pos - Vec2::new(10.0, 12.0)).length() <= 2.0 + 1e-3);
        }
        w.remove(ball);
        assert!(w.get(ball).is_none());
    }
}
