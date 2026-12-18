//! Joints between props (or a prop and a fixed world point), solved as
//! position constraints after `PhysicsWorld::step` (position-based dynamics:
//! correct positions by inverse mass, derive the velocity change from the
//! correction). Ropes are `Distance` joints with `min = 0`.

use crate::world::{PhysicsWorld, PropId};
use rail_math::Vec3;

#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JointKind {
    /// Keep anchor distance within `min..=max` (rod: min == max; rope: min 0).
    Distance { min: f32, max: f32 },
    /// Anchors coincide (ball-and-socket).
    Ball,
}

/// A body end: a prop with an anchor in its local frame, or a world point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JointEnd {
    Prop { id: PropId, local: Vec3 },
    World(Vec3),
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Joint {
    pub a: JointEnd,
    pub b: JointEnd,
    pub kind: JointKind,
    /// 0..1: fraction of the error removed per iteration (1 = rigid).
    pub stiffness: f32,
    pub enabled: bool,
}

pub struct JointSet {
    joints: Vec<Joint>,
    pub iterations: u32,
}

impl JointSet {
    pub fn new(max_joints: usize) -> Self {
        Self { joints: Vec::with_capacity(max_joints), iterations: 4 }
    }

    pub fn add(&mut self, j: Joint) -> Option<usize> {
        if self.joints.len() == self.joints.capacity() {
            return None;
        }
        self.joints.push(j);
        Some(self.joints.len() - 1)
    }

    pub fn get_mut(&mut self, i: usize) -> Option<&mut Joint> {
        self.joints.get_mut(i)
    }

    pub fn len(&self) -> usize {
        self.joints.len()
    }

    pub fn is_empty(&self) -> bool {
        self.joints.is_empty()
    }

    /// World anchor and inverse mass of a joint end (`None` = dead prop).
    fn end(w: &PhysicsWorld, e: &JointEnd) -> Option<(Vec3, f32)> {
        match *e {
            JointEnd::World(p) => Some((p, 0.0)),
            JointEnd::Prop { id, local } => {
                let p = w.prop(id)?;
                let r = if p.lock_rotation { local } else { p.rot.rotate(local) };
                Some((p.pos + r, p.inv_mass))
            }
        }
    }

    fn apply(w: &mut PhysicsWorld, e: &JointEnd, delta: Vec3, inv_dt: f32) {
        if let JointEnd::Prop { id, .. } = *e {
            if let Some(p) = w.prop_mut(id) {
                p.pos += delta;
                p.vel += delta * inv_dt;
                p.wake();
            }
        }
    }

    /// Enforce all joints. Call right after `PhysicsWorld::step(dt)`.
    pub fn solve(&self, w: &mut PhysicsWorld, dt: f32) {
        let inv_dt = 1.0 / dt.max(1e-6);
        for _ in 0..self.iterations {
            for j in self.joints.iter().filter(|j| j.enabled) {
                let (Some((pa, wa)), Some((pb, wb))) = (Self::end(w, &j.a), Self::end(w, &j.b)) else { continue };
                let wsum = wa + wb;
                if wsum <= 0.0 {
                    continue;
                }
                let d = pb - pa;
                let len = d.length();
                let err = match j.kind {
                    JointKind::Ball => len,
                    JointKind::Distance { min, max } => {
                        if len > max {
                            len - max
                        } else if len < min {
                            len - min
                        } else {
                            0.0
                        }
                    }
                };
                if err.abs() < 1e-6 || len < 1e-9 {
                    continue;
                }
                let n = d * (1.0 / len);
                let corr = n * (err * j.stiffness.clamp(0.0, 1.0) / wsum);
                Self::apply(w, &j.a, corr * wa, inv_dt);
                Self::apply(w, &j.b, -corr * wb, inv_dt);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::world::PropDesc;

    fn world() -> PhysicsWorld {
        let mut w = PhysicsWorld::new(8);
        w.add_box(Vec3::new(0.0, -1.0, 0.0), Vec3::new(50.0, 1.0, 50.0), 0);
        w.finalize_statics();
        w
    }

    #[test]
    fn pendulum_keeps_rope_length() {
        let mut w = world();
        let ball = w.spawn_prop(&PropDesc { pos: Vec3::new(3.0, 10.0, 0.0), half: Vec3::splat(0.2), ..Default::default() }, false).unwrap();
        let mut js = JointSet::new(4);
        let pivot = Vec3::new(0.0, 10.0, 0.0);
        js.add(Joint { a: JointEnd::World(pivot), b: JointEnd::Prop { id: ball, local: Vec3::ZERO }, kind: JointKind::Distance { min: 0.0, max: 3.0 }, stiffness: 1.0, enabled: true }).unwrap();
        let mut lowest = f32::MAX;
        let mut crossed = false;
        for _ in 0..240 {
            w.step(1.0 / 60.0);
            js.solve(&mut w, 1.0 / 60.0);
            let p = w.prop(ball).unwrap().pos;
            assert!((p - pivot).length() < 3.0 + 1e-3, "rope stretched to {}", (p - pivot).length());
            lowest = lowest.min(p.y);
            crossed |= p.x < -1.0;
        }
        assert!(lowest < 7.3, "ball swung down (lowest y {lowest})");
        assert!(crossed, "ball swung through to the other side");
    }

    #[test]
    fn ball_joint_links_two_props() {
        let mut w = world();
        let a = w.spawn_prop(&PropDesc { pos: Vec3::new(0.0, 5.0, 0.0), lock_rotation: true, ..Default::default() }, false).unwrap();
        let b = w.spawn_prop(&PropDesc { pos: Vec3::new(1.0, 5.0, 0.0), lock_rotation: true, ..Default::default() }, false).unwrap();
        let mut js = JointSet::new(2);
        js.add(Joint {
            a: JointEnd::Prop { id: a, local: Vec3::new(0.5, 0.0, 0.0) },
            b: JointEnd::Prop { id: b, local: Vec3::new(-0.5, 0.0, 0.0) },
            kind: JointKind::Ball,
            stiffness: 1.0,
            enabled: true,
        });
        w.prop_mut(b).unwrap().vel = Vec3::new(8.0, 0.0, 0.0);
        for _ in 0..30 {
            w.step(1.0 / 60.0);
            js.solve(&mut w, 1.0 / 60.0);
        }
        let (pa, pb) = (w.prop(a).unwrap().pos, w.prop(b).unwrap().pos);
        assert!(((pb - pa).length() - 1.0).abs() < 0.02, "gap {}", (pb - pa).length());
        assert!(pa.x > 0.3, "a was dragged along by b");
    }
}
