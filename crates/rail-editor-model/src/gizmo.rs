//! Move / Rotate / Scale gizmos: which handle is under the mouse, and how
//! dragging it changes the node's transform (with optional snapping).
//!
//! Move and rotate use the world axes (like Godot's default); scale uses the
//! node's own axes. Handles are sized so they look the same on screen at any
//! distance.

use crate::scene::EditScene;
use crate::viewport::{OrbitCamera, Projector};
use rail_math::{Quat, Vec3};
use rail_scene::{NodeId, Transform};

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum GizmoMode {
    Move,
    Rotate,
    Scale,
}

/// A grabbable part of a gizmo.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Handle {
    /// Arrow along world axis 0/1/2 (Move) or node axis (Scale).
    Axis(usize),
    /// Move in the camera's view plane / scale all axes together.
    Center,
    /// Rotation ring around world axis 0/1/2.
    Ring(usize),
}

/// Snap steps, like Godot's defaults.
pub const SNAP_MOVE: f32 = 0.5;
pub const SNAP_ROTATE_DEG: f32 = 15.0;
pub const SNAP_SCALE: f32 = 0.1;

pub const AXES: [Vec3; 3] = [Vec3::X, Vec3::Y, Vec3::Z];

/// World length that covers about 90 screen pixels at `p`.
pub fn gizmo_size(cam: &OrbitCamera, p: Vec3, view_h: f32) -> f32 {
    let dist = (p - cam.eye()).dot(cam.forward()).max(0.05);
    dist * 2.0 * (cam.fov * 0.5).tan() * 90.0 / view_h.max(1.0)
}

/// Rotation part of a node's world transform (scale removed).
pub fn world_rotation(scene: &EditScene, id: NodeId) -> Quat {
    let g = scene.global(id);
    let x = g.transform_vector(Vec3::X).normalize_or_zero();
    let y = g.transform_vector(Vec3::Y).normalize_or_zero();
    let z = g.transform_vector(Vec3::Z).normalize_or_zero();
    crate::scene::quat_from_axes(x, y, z)
}

/// Axis directions of the gizmo for `mode`.
pub fn gizmo_axes(scene: &EditScene, id: NodeId, mode: GizmoMode) -> [Vec3; 3] {
    match mode {
        GizmoMode::Scale => {
            let r = world_rotation(scene, id);
            [r.rotate(Vec3::X), r.rotate(Vec3::Y), r.rotate(Vec3::Z)]
        }
        _ => AXES,
    }
}

fn dist_to_segment(p: (f32, f32), a: (f32, f32), b: (f32, f32)) -> f32 {
    let (dx, dy) = (b.0 - a.0, b.1 - a.1);
    let len2 = dx * dx + dy * dy;
    let t = if len2 < 1e-6 { 0.0 } else { (((p.0 - a.0) * dx + (p.1 - a.1) * dy) / len2).clamp(0.0, 1.0) };
    let (cx, cy) = (a.0 + dx * t, a.1 + dy * t);
    ((p.0 - cx).powi(2) + (p.1 - cy).powi(2)).sqrt()
}

/// Points of a rotation ring around `axis`, for drawing and hit tests.
pub fn ring_points(origin: Vec3, axis: Vec3, radius: f32, n: usize) -> Vec<Vec3> {
    let u = if axis.y.abs() > 0.9 { Vec3::X } else { Vec3::Y };
    let a = axis.cross(u).normalize_or_zero();
    let b = axis.cross(a).normalize_or_zero();
    (0..=n).map(|i| {
        let t = i as f32 / n as f32 * core::f32::consts::TAU;
        origin + (a * t.cos() + b * t.sin()) * radius
    }).collect()
}

/// The handle under the mouse at `mouse` (view pixels), if any.
pub fn hit_handle(scene: &EditScene, id: NodeId, mode: GizmoMode, cam: &OrbitCamera, pr: &Projector, mouse: (f32, f32)) -> Option<Handle> {
    let origin = scene.global(id).transform_point(Vec3::ZERO);
    let size = gizmo_size(cam, origin, pr.h);
    let axes = gizmo_axes(scene, id, mode);
    let o = pr.point(origin)?;
    const PICK: f32 = 9.0;
    match mode {
        GizmoMode::Move | GizmoMode::Scale => {
            if ((mouse.0 - o.0).powi(2) + (mouse.1 - o.1).powi(2)).sqrt() < PICK + 2.0 {
                return Some(Handle::Center);
            }
            let mut best: Option<(Handle, f32)> = None;
            for (i, a) in axes.iter().enumerate() {
                if let Some((s, e)) = pr.segment(origin + *a * (size * 0.15), origin + *a * size) {
                    let d = dist_to_segment(mouse, s, e);
                    if d < PICK && best.is_none_or(|(_, bd)| d < bd) {
                        best = Some((Handle::Axis(i), d));
                    }
                }
            }
            best.map(|b| b.0)
        }
        GizmoMode::Rotate => {
            let mut best: Option<(Handle, f32)> = None;
            for (i, a) in axes.iter().enumerate() {
                let pts = ring_points(origin, *a, size * 0.9, 48);
                for w in pts.windows(2) {
                    if let Some((s, e)) = pr.segment(w[0], w[1]) {
                        let d = dist_to_segment(mouse, s, e);
                        if d < PICK && best.is_none_or(|(_, bd)| d < bd) {
                            best = Some((Handle::Ring(i), d));
                        }
                    }
                }
            }
            best.map(|b| b.0)
        }
    }
}

/// Parameter along the line `origin + axis * t` closest to a ray.
pub fn axis_param(ray_o: Vec3, ray_d: Vec3, origin: Vec3, axis: Vec3) -> Option<f32> {
    let w0 = origin - ray_o;
    let a = axis.dot(axis);
    let b = axis.dot(ray_d);
    let c = ray_d.dot(ray_d);
    let d = axis.dot(w0);
    let e = ray_d.dot(w0);
    let denom = a * c - b * b;
    if denom.abs() < 1e-6 {
        return None; // looking straight down the axis
    }
    Some((b * e - c * d) / denom)
}

/// Where a ray meets the plane through `origin` with normal `n`.
pub fn plane_hit(ray_o: Vec3, ray_d: Vec3, origin: Vec3, n: Vec3) -> Option<Vec3> {
    let den = ray_d.dot(n);
    if den.abs() < 1e-6 {
        return None;
    }
    let t = (origin - ray_o).dot(n) / den;
    (t > 0.0).then(|| ray_o + ray_d * t)
}

/// State captured when a gizmo drag starts.
#[derive(Clone, Copy, Debug)]
pub struct GizmoDrag {
    pub node: NodeId,
    pub handle: Handle,
    pub mode: GizmoMode,
    start_local: Transform,
    start_world_pos: Vec3,
    start_world_rot: Quat,
    /// Axis parameter / point / angle where the mouse grabbed the handle.
    start_param: f32,
    start_point: Vec3,
    axis: Vec3,
    pub key: u64,
}

fn snap(v: f32, step: f32) -> f32 {
    (v / step).round() * step
}

impl GizmoDrag {
    /// Start dragging `handle` with the mouse ray (o, d). None if the ray
    /// cannot grab it (e.g. looking exactly along the axis).
    pub fn start(scene: &mut EditScene, id: NodeId, mode: GizmoMode, handle: Handle, cam: &OrbitCamera, o: Vec3, d: Vec3) -> Option<GizmoDrag> {
        let origin = scene.global(id).transform_point(Vec3::ZERO);
        let axes = gizmo_axes(scene, id, mode);
        let (axis, start_param, start_point) = match handle {
            Handle::Axis(i) => (axes[i], axis_param(o, d, origin, axes[i])?, Vec3::ZERO),
            Handle::Center => {
                let p = plane_hit(o, d, origin, cam.forward())?;
                (cam.forward(), 0.0, p)
            }
            Handle::Ring(i) => {
                let p = plane_hit(o, d, origin, axes[i])?;
                (axes[i], 0.0, p)
            }
        };
        let key = scene.fresh_key();
        Some(GizmoDrag { node: id, handle, mode, start_local: scene.local(id), start_world_pos: origin, start_world_rot: world_rotation(scene, id), start_param, start_point, axis, key })
    }

    /// The node's new local transform for the mouse ray (o, d).
    pub fn transform_for(&self, scene: &EditScene, o: Vec3, d: Vec3, snapping: bool) -> Option<Transform> {
        let parent_inv = scene.parent_of(self.node).map(|p| scene.global(p).inverse());
        let to_local_pos = |w: Vec3| parent_inv.map_or(w, |m| m.transform_point(w));
        let mut t = self.start_local;
        match (self.mode, self.handle) {
            (GizmoMode::Move, Handle::Axis(_)) => {
                let mut delta = axis_param(o, d, self.start_world_pos, self.axis)? - self.start_param;
                if snapping {
                    // Snap the resulting world coordinate on that axis.
                    let target = self.start_world_pos.dot(self.axis) + delta;
                    delta = snap(target, SNAP_MOVE) - self.start_world_pos.dot(self.axis);
                }
                t.pos = to_local_pos(self.start_world_pos + self.axis * delta);
            }
            (GizmoMode::Move, Handle::Center) => {
                let p = plane_hit(o, d, self.start_world_pos, self.axis)?;
                let mut w = self.start_world_pos + (p - self.start_point);
                if snapping {
                    w = Vec3::new(snap(w.x, SNAP_MOVE), snap(w.y, SNAP_MOVE), snap(w.z, SNAP_MOVE));
                }
                t.pos = to_local_pos(w);
            }
            (GizmoMode::Rotate, Handle::Ring(_)) => {
                let p = plane_hit(o, d, self.start_world_pos, self.axis)?;
                let a = (self.start_point - self.start_world_pos).normalize_or_zero();
                let b = (p - self.start_world_pos).normalize_or_zero();
                let mut angle = a.cross(b).dot(self.axis).atan2(a.dot(b));
                if snapping {
                    angle = snap(angle.to_degrees(), SNAP_ROTATE_DEG).to_radians();
                }
                let world = (Quat::from_axis_angle(self.axis, angle) * self.start_world_rot).normalize();
                let parent_rot = scene.parent_of(self.node).map(|p| world_rotation(scene, p)).unwrap_or(Quat::IDENTITY);
                t.rot = (parent_rot.conjugate() * world).normalize();
            }
            (GizmoMode::Scale, Handle::Axis(i)) => {
                let now = axis_param(o, d, self.start_world_pos, self.axis)?;
                if self.start_param.abs() < 1e-5 {
                    return None;
                }
                let mut f = (now / self.start_param).max(0.01);
                let mut s = self.start_local.scale;
                let v = s.get(i) * f;
                f = if snapping { snap(v, SNAP_SCALE).max(SNAP_SCALE) } else { v };
                s.set(i, f);
                t.scale = s;
            }
            (GizmoMode::Scale, Handle::Center) => {
                // Drag right/up (in the view plane) to grow, left/down to shrink.
                let p = plane_hit(o, d, self.start_world_pos, self.axis)?;
                let delta = p - self.start_point;
                let size = (self.start_point - self.start_world_pos).length().max(0.05);
                let mut f = (1.0 + (delta.x + delta.y + delta.z) / (size * 3.0)).max(0.01);
                if snapping {
                    f = snap(f, SNAP_SCALE).max(SNAP_SCALE);
                }
                t.scale = self.start_local.scale * f;
            }
            _ => return None,
        }
        Some(t)
    }

    /// Apply the drag for the mouse ray (one undo step per drag).
    pub fn update(&self, scene: &mut EditScene, o: Vec3, d: Vec3, snapping: bool) {
        if let Some(t) = self.transform_for(scene, o, d, snapping) {
            scene.set_local(self.node, t, self.key);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::{NewNode, Primitive};
    use crate::scene::SceneTemplate;

    fn setup() -> (EditScene, NodeId, OrbitCamera, Projector) {
        let mut s = EditScene::new(SceneTemplate::ThreeD, std::env::temp_dir());
        let cube = s.add_node(s.root, NewNode::MeshInstance3D(Primitive::Box)).unwrap();
        let cam = OrbitCamera::default();
        let pr = Projector::new(&cam, 800.0, 600.0);
        (s, cube, cam, pr)
    }

    fn screen_ray(cam: &OrbitCamera, pr: &Projector, p: Vec3) -> (Vec3, Vec3, (f32, f32)) {
        let sp = pr.point(p).unwrap();
        let (o, d) = cam.ray(sp.0, sp.1, pr.w, pr.h);
        (o, d, sp)
    }

    #[test]
    fn move_along_x_with_and_without_snap() {
        let (mut s, cube, cam, pr) = setup();
        let size = gizmo_size(&cam, Vec3::ZERO, pr.h);
        // Grab the X arrow near its tip.
        let (o, d, sp) = screen_ray(&cam, &pr, Vec3::X * (size * 0.8));
        assert_eq!(hit_handle(&s, cube, GizmoMode::Move, &cam, &pr, sp), Some(Handle::Axis(0)));
        let drag = GizmoDrag::start(&mut s, cube, GizmoMode::Move, Handle::Axis(0), &cam, o, d).unwrap();
        // Move the mouse to where x = size*0.8 + 1.3 is on screen.
        let (o2, d2, _) = screen_ray(&cam, &pr, Vec3::X * (size * 0.8 + 1.3));
        drag.update(&mut s, o2, d2, false);
        let p = s.local(cube).pos;
        assert!((p.x - 1.3).abs() < 1e-2 && p.y.abs() < 1e-3 && p.z.abs() < 1e-3, "{p:?}");
        let snapped = drag.transform_for(&s, o2, d2, true).unwrap();
        assert!((snapped.pos.x - 1.5).abs() < 1e-3, "{:?}", snapped.pos);
        // The whole drag is one undo step.
        s.end_change();
        assert!(s.undo());
        assert_eq!(s.local(s.children(s.root)[0]).pos, Vec3::ZERO);
    }

    #[test]
    fn center_handle_and_misses() {
        let (s, cube, cam, pr) = setup();
        let o = pr.point(Vec3::ZERO).unwrap();
        assert_eq!(hit_handle(&s, cube, GizmoMode::Move, &cam, &pr, o), Some(Handle::Center));
        assert_eq!(hit_handle(&s, cube, GizmoMode::Move, &cam, &pr, (5.0, 5.0)), None);
    }

    #[test]
    fn rotate_ring_y_quarter_turn() {
        let (mut s, cube, cam, pr) = setup();
        let size = gizmo_size(&cam, Vec3::ZERO, pr.h);
        let r = size * 0.9;
        // Grab the Y ring at +X, drag to +Z ... the cube turns about Y.
        let (o, d, sp) = screen_ray(&cam, &pr, Vec3::X * r);
        assert_eq!(hit_handle(&s, cube, GizmoMode::Rotate, &cam, &pr, sp), Some(Handle::Ring(1)));
        let drag = GizmoDrag::start(&mut s, cube, GizmoMode::Rotate, Handle::Ring(1), &cam, o, d).unwrap();
        let (o2, d2, _) = screen_ray(&cam, &pr, Vec3::new(r * core::f32::consts::FRAC_1_SQRT_2, 0.0, -r * core::f32::consts::FRAC_1_SQRT_2));
        let t = drag.transform_for(&s, o2, d2, false).unwrap();
        let fwd = t.rot.rotate(Vec3::X);
        assert!((fwd - Vec3::new(core::f32::consts::FRAC_1_SQRT_2, 0.0, -core::f32::consts::FRAC_1_SQRT_2)).length() < 0.02, "{fwd:?}");
        let ts = drag.transform_for(&s, o2, d2, true).unwrap();
        let deg = crate::euler::to_degrees(crate::euler::to_euler(ts.rot));
        assert!((deg.y - 45.0).abs() < 0.5, "{deg:?}");
    }

    #[test]
    fn scale_axis_and_parent_space() {
        let (mut s, cube, cam, pr) = setup();
        let size = gizmo_size(&cam, Vec3::ZERO, pr.h);
        let (o, d, _) = screen_ray(&cam, &pr, Vec3::Y * (size * 0.5));
        let drag = GizmoDrag::start(&mut s, cube, GizmoMode::Scale, Handle::Axis(1), &cam, o, d).unwrap();
        let (o2, d2, _) = screen_ray(&cam, &pr, Vec3::Y * size);
        let t = drag.transform_for(&s, o2, d2, false).unwrap();
        assert!((t.scale.y - 2.0).abs() < 0.02 && (t.scale.x - 1.0).abs() < 1e-4, "{:?}", t.scale);

        // Moving a child of a moved parent: world motion, local result.
        let group = s.add_node(s.root, NewNode::Node3D).unwrap();
        let mut g = s.local(group);
        g.pos = Vec3::new(10.0, 0.0, 0.0);
        s.set_local(group, g, 99);
        s.end_change();
        let child = s.add_node(group, NewNode::MeshInstance3D(Primitive::Box)).unwrap();
        let world = s.global(child).transform_point(Vec3::ZERO);
        let pr2 = Projector::new(&cam, 800.0, 600.0);
        let size2 = gizmo_size(&cam, world, pr2.h);
        let (o, d, _) = screen_ray(&cam, &pr2, world + Vec3::Z * (size2 * 0.7));
        let drag = GizmoDrag::start(&mut s, child, GizmoMode::Move, Handle::Axis(2), &cam, o, d).unwrap();
        let (o2, d2, _) = screen_ray(&cam, &pr2, world + Vec3::Z * (size2 * 0.7 + 2.0));
        let t = drag.transform_for(&s, o2, d2, false).unwrap();
        assert!((t.pos - Vec3::new(0.0, 0.0, 2.0)).length() < 0.05, "{:?}", t.pos);
    }
}
