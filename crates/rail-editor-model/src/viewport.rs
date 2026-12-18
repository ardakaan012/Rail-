//! The editor's 3D view: an orbit camera, an off-screen render of the scene
//! with the engine's own software rasterizer, picking (which object is under
//! the mouse), and projection of 3D points for overlays (grid, gizmos).

use crate::scene::EditScene;
use rail_math::{Mat4, Vec3, Vec4};
use rail_raster::{replay, FrameParams, Framebuffer, Renderer, RendererConfig};
use rail_render::DrawList;
use rail_scene::{collect_draws, NodeId, NodeKind};

/// Godot-style editor camera: orbits around a target point.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct OrbitCamera {
    pub target: Vec3,
    /// Turn around the vertical axis (radians).
    pub yaw: f32,
    /// Look up/down (radians, negative = looking down).
    pub pitch: f32,
    pub distance: f32,
    /// Vertical field of view (radians).
    pub fov: f32,
}

impl Default for OrbitCamera {
    fn default() -> Self {
        OrbitCamera { target: Vec3::ZERO, yaw: 0.6, pitch: -0.45, distance: 9.0, fov: 1.0 }
    }
}

impl OrbitCamera {
    pub fn eye(&self) -> Vec3 {
        let (sy, cy) = self.yaw.sin_cos();
        let (sp, cp) = self.pitch.sin_cos();
        self.target + Vec3::new(sy * cp, -sp, cy * cp) * self.distance
    }

    pub fn forward(&self) -> Vec3 {
        (self.target - self.eye()).normalize_or_zero()
    }

    pub fn view(&self) -> Mat4 {
        Mat4::look_at_rh(self.eye(), self.target, Vec3::Y)
    }

    pub fn proj(&self, aspect: f32) -> Mat4 {
        Mat4::perspective_rh(self.fov, aspect.max(0.01), 0.05, 2000.0)
    }

    /// Orbit by a mouse drag of (dx, dy) pixels.
    pub fn orbit(&mut self, dx: f32, dy: f32) {
        self.yaw -= dx * 0.008;
        self.pitch = (self.pitch - dy * 0.008).clamp(-1.55, 1.55);
    }

    /// Slide the view by a mouse drag of (dx, dy) pixels in a view `height` px tall.
    pub fn pan(&mut self, dx: f32, dy: f32, height: f32) {
        let per_px = self.distance * 2.0 * (self.fov * 0.5).tan() / height.max(1.0);
        let fwd = self.forward();
        let right = fwd.cross(Vec3::Y).normalize_or_zero();
        let up = right.cross(fwd).normalize_or_zero();
        self.target += (right * -dx + up * dy) * per_px;
    }

    /// Zoom in (positive steps) or out (negative).
    pub fn zoom(&mut self, steps: f32) {
        self.distance = (self.distance * 0.88f32.powf(steps)).clamp(0.2, 5000.0);
    }

    /// Look at a point from a distance that shows `radius` around it.
    pub fn focus(&mut self, center: Vec3, radius: f32) {
        self.target = center;
        self.distance = (radius.max(0.25) * 3.0).clamp(1.5, 5000.0);
    }

    /// Ray through a point of the view. `(u, v)` in pixels from the top-left
    /// of a `w`×`h` view. Returns (origin, unit direction).
    pub fn ray(&self, u: f32, v: f32, w: f32, h: f32) -> (Vec3, Vec3) {
        let inv = (self.proj(w / h.max(1.0)) * self.view()).inverse();
        let nx = u / w.max(1.0) * 2.0 - 1.0;
        let ny = 1.0 - v / h.max(1.0) * 2.0;
        let unproject = |z: f32| {
            let p = inv.mul_vec4(Vec4::new(nx, ny, z, 1.0));
            Vec3::new(p.x, p.y, p.z) * (1.0 / p.w)
        };
        let a = unproject(0.0);
        let b = unproject(1.0);
        (self.eye(), (b - a).normalize_or_zero())
    }
}

/// Projects world points into a view's pixel coordinates.
#[derive(Clone, Copy, Debug)]
pub struct Projector {
    pub view_proj: Mat4,
    pub w: f32,
    pub h: f32,
}

impl Projector {
    pub fn new(cam: &OrbitCamera, w: f32, h: f32) -> Projector {
        Projector { view_proj: cam.proj(w / h.max(1.0)) * cam.view(), w, h }
    }

    fn clip(&self, p: Vec3) -> Vec4 {
        self.view_proj.mul_vec4(Vec4::new(p.x, p.y, p.z, 1.0))
    }

    fn screen_of(&self, c: Vec4) -> (f32, f32) {
        let inv = 1.0 / c.w;
        ((c.x * inv * 0.5 + 0.5) * self.w, (1.0 - (c.y * inv * 0.5 + 0.5)) * self.h)
    }

    /// Pixel position of a point, or None when it is behind the camera.
    pub fn point(&self, p: Vec3) -> Option<(f32, f32)> {
        let c = self.clip(p);
        (c.w > 0.05).then(|| self.screen_of(c))
    }

    /// A 3D line segment in pixels, cut where it goes behind the camera.
    pub fn segment(&self, a: Vec3, b: Vec3) -> Option<((f32, f32), (f32, f32))> {
        let (mut ca, mut cb) = (self.clip(a), self.clip(b));
        const NEAR: f32 = 0.05;
        if ca.w < NEAR && cb.w < NEAR {
            return None;
        }
        let lerp = |p: Vec4, q: Vec4, t: f32| p + (q - p) * t;
        if ca.w < NEAR {
            ca = lerp(ca, cb, (NEAR - ca.w) / (cb.w - ca.w));
        } else if cb.w < NEAR {
            cb = lerp(cb, ca, (NEAR - cb.w) / (ca.w - cb.w));
        }
        Some((self.screen_of(ca), self.screen_of(cb)))
    }
}

/// Off-screen renderer for the editor's view of a scene.
pub struct SceneView {
    fb: Framebuffer,
    r: Renderer,
    list: DrawList,
    xmap: Vec<u32>,
    /// Last rendered image, 0x00RRGGBB, `width * height`.
    pub pixels: Vec<u32>,
    pub width: usize,
    pub height: usize,
    /// Clear color, 0x00RRGGBB (the editor sets it from the theme).
    pub background: u32,
}

impl Default for SceneView {
    fn default() -> Self {
        Self::new()
    }
}

/// Default clear color (Rail Black's viewport background).
pub const BACKGROUND: u32 = 0x0016171a;

impl SceneView {
    pub fn new() -> SceneView {
        SceneView { fb: Framebuffer::new(64, 64, 1), r: Renderer::new(RendererConfig::default()), list: DrawList::with_capacity(4096), xmap: Vec::new(), pixels: Vec::new(), width: 0, height: 0, background: BACKGROUND }
    }

    /// Render `scene` as seen from `view`/`proj` into `pixels` (w×h).
    pub fn render(&mut self, scene: &EditScene, view: &Mat4, proj: &Mat4, w: usize, h: usize) {
        let (w, h) = (w.clamp(4, 4096), h.clamp(4, 4096));
        let (mw, mh) = self.fb.max_size();
        if w > mw || h > mh {
            self.fb = Framebuffer::new(w.max(mw), h.max(mh), 1);
        }
        self.fb.set_size(w, h);
        self.apply_lights(scene);
        let params = FrameParams { width: w, height: h, clear_color: self.background, fog_start: 400.0, fog_end: 2000.0, ..Default::default() };
        self.r.begin_frame(view, proj, params);
        self.list.clear();
        collect_draws(&scene.tree, &mut self.list);
        replay(&mut self.r, &scene.meshes, &self.list);
        self.r.flush(&mut self.fb);
        self.pixels.resize(w * h, 0);
        self.xmap.resize(w, 0);
        self.fb.blit_scaled(&mut self.pixels, w, h, &mut self.xmap);
        self.width = w;
        self.height = h;
    }

    /// Light the view with the scene's first DirectionalLight3D, or with a
    /// default editor light when the scene has none.
    fn apply_lights(&mut self, scene: &EditScene) {
        let sun = scene.subtree(scene.root).into_iter().find_map(|n| match scene.kind_of(n) {
            Some(NodeKind::Light { color, intensity, range }) if range <= 0.0 && scene.tree.get(n).is_some_and(|x| x.visible_in_tree()) => Some((n, color, intensity)),
            _ => None,
        });
        match sun {
            Some((n, color, intensity)) => {
                // A light shines along its -Z axis; the renderer wants the
                // direction towards the light.
                let fwd = scene.global(n).transform_vector(Vec3::new(0.0, 0.0, -1.0)).normalize_or_zero();
                self.r.light_dir = -fwd;
                self.r.light_color = color * intensity * 0.85;
                self.r.ambient = Vec3::splat(0.25);
            }
            None => {
                self.r.light_dir = Vec3::new(0.4, 0.8, 0.3).normalize();
                self.r.light_color = Vec3::splat(0.85);
                self.r.ambient = Vec3::splat(0.3);
            }
        }
    }
}

/// Ray vs triangle (Möller–Trumbore); distance along the ray.
fn ray_tri(o: Vec3, d: Vec3, a: Vec3, b: Vec3, c: Vec3) -> Option<f32> {
    let e1 = b - a;
    let e2 = c - a;
    let p = d.cross(e2);
    let det = e1.dot(p);
    if det.abs() < 1e-9 {
        return None;
    }
    let inv = 1.0 / det;
    let s = o - a;
    let u = s.dot(p) * inv;
    if !(0.0..=1.0).contains(&u) {
        return None;
    }
    let q = s.cross(e1);
    let v = d.dot(q) * inv;
    if v < 0.0 || u + v > 1.0 {
        return None;
    }
    let t = e2.dot(q) * inv;
    (t > 1e-5).then_some(t)
}

/// Ray vs box (-half..half); distance along the ray.
fn ray_box(o: Vec3, d: Vec3, half: Vec3) -> Option<f32> {
    let (mut t0, mut t1) = (0.0f32, f32::INFINITY);
    for i in 0..3 {
        let (oi, di, hi) = (o.get(i), d.get(i), half.get(i));
        if di.abs() < 1e-9 {
            if oi < -hi || oi > hi {
                return None;
            }
        } else {
            let (a, b) = ((-hi - oi) / di, (hi - oi) / di);
            t0 = t0.max(a.min(b));
            t1 = t1.min(a.max(b));
            if t0 > t1 {
                return None;
            }
        }
    }
    Some(t0)
}

/// The nearest visible mesh or area hit by a world-space ray.
pub fn pick(scene: &EditScene, origin: Vec3, dir: Vec3) -> Option<(NodeId, f32)> {
    let mut best: Option<(NodeId, f32)> = None;
    for n in scene.subtree(scene.root) {
        let Some(node) = scene.tree.get(n) else { continue };
        if !node.visible_in_tree() {
            continue;
        }
        let g = scene.global(n);
        let inv = g.inverse();
        let lo = inv.transform_point(origin);
        let ld = inv.transform_vector(dir);
        let local_hit = match node.kind {
            NodeKind::MeshInstance { mesh, .. } => {
                let Some(m) = scene.meshes.get(mesh) else { continue };
                // Quick reject with the bounding sphere.
                let oc = lo - m.bounds_center;
                let ldn = ld.normalize_or_zero();
                let b = oc.dot(ldn);
                if oc.dot(oc) - b * b > m.bounds_radius * m.bounds_radius + 1e-4 && oc.length() > m.bounds_radius {
                    continue;
                }
                let mut hit: Option<f32> = None;
                for tri in m.indices.chunks_exact(3) {
                    let v = |i: u32| m.vertices[i as usize].pos;
                    if let Some(t) = ray_tri(lo, ld, v(tri[0]), v(tri[1]), v(tri[2])) {
                        hit = Some(hit.map_or(t, |h: f32| h.min(t)));
                    }
                }
                hit
            }
            NodeKind::Area { half, .. } => ray_box(lo, ld, half),
            _ => None,
        };
        if let Some(t) = local_hit {
            let world = g.transform_point(lo + ld * t);
            let dist = (world - origin).length();
            if best.is_none_or(|(_, d)| dist < d) {
                best = Some((n, dist));
            }
        }
    }
    best
}

/// World-space box around a node (for focusing and the selection outline):
/// the 8 corners of its local bounds, transformed.
pub fn node_box(scene: &EditScene, n: NodeId) -> Option<[Vec3; 8]> {
    let (lo, hi) = match scene.kind_of(n)? {
        NodeKind::MeshInstance { mesh, .. } => {
            let m = scene.meshes.get(mesh)?;
            let mut lo = Vec3::splat(f32::INFINITY);
            let mut hi = Vec3::splat(f32::NEG_INFINITY);
            for v in &m.vertices {
                lo = Vec3::new(lo.x.min(v.pos.x), lo.y.min(v.pos.y), lo.z.min(v.pos.z));
                hi = Vec3::new(hi.x.max(v.pos.x), hi.y.max(v.pos.y), hi.z.max(v.pos.z));
            }
            if m.vertices.is_empty() {
                return None;
            }
            (lo, hi)
        }
        NodeKind::Area { half, .. } => (-half, half),
        _ => return None,
    };
    let g = scene.global(n);
    let mut out = [Vec3::ZERO; 8];
    for (i, o) in out.iter_mut().enumerate() {
        let p = Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z });
        *o = g.transform_point(p);
    }
    Some(out)
}

/// The 12 edges of a box from `node_box`, as corner index pairs.
pub const BOX_EDGES: [(usize, usize); 12] = [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)];

/// Center and rough size of a node, for "Focus" (F).
pub fn node_focus(scene: &EditScene, n: NodeId) -> (Vec3, f32) {
    match node_box(scene, n) {
        Some(c) => {
            let mut lo = c[0];
            let mut hi = c[0];
            for p in c {
                lo = Vec3::new(lo.x.min(p.x), lo.y.min(p.y), lo.z.min(p.z));
                hi = Vec3::new(hi.x.max(p.x), hi.y.max(p.y), hi.z.max(p.z));
            }
            ((lo + hi) * 0.5, (hi - lo).length() * 0.5)
        }
        None => (scene.global(n).transform_point(Vec3::ZERO), 1.0),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::nodes::{NewNode, Primitive};
    use crate::scene::SceneTemplate;

    #[test]
    fn renders_and_picks_a_cube() {
        let dir = std::env::temp_dir();
        let mut s = EditScene::new(SceneTemplate::ThreeD, &dir);
        let cube = s.add_node(s.root, NewNode::MeshInstance3D(Primitive::Box)).unwrap();
        let mut cam = OrbitCamera::default();
        cam.focus(Vec3::ZERO, 1.0);
        let (w, h) = (160usize, 120usize);
        let mut view = SceneView::new();
        view.render(&s, &cam.view(), &cam.proj(w as f32 / h as f32), w, h);
        assert_eq!(view.pixels.len(), w * h);
        assert_ne!(view.pixels[(h / 2) * w + w / 2], BACKGROUND, "cube covers the center");
        assert_eq!(view.pixels[0], BACKGROUND, "corner shows the background");

        // The center ray hits the cube; a corner ray misses.
        let (o, d) = cam.ray(w as f32 / 2.0, h as f32 / 2.0, w as f32, h as f32);
        assert_eq!(pick(&s, o, d).map(|p| p.0), Some(cube));
        let (o, d) = cam.ray(1.0, 1.0, w as f32, h as f32);
        assert_eq!(pick(&s, o, d), None);

        // Projection agrees with the ray: the target lands in the middle.
        let pr = Projector::new(&cam, w as f32, h as f32);
        let (x, y) = pr.point(Vec3::ZERO).unwrap();
        assert!((x - 80.0).abs() < 0.5 && (y - 60.0).abs() < 0.5, "{x} {y}");
        // A point behind the camera is not drawn; a segment through it is cut.
        let behind = cam.eye() - cam.forward() * 5.0;
        assert!(pr.point(behind).is_none());
        assert!(pr.segment(behind, Vec3::ZERO).is_some());

        // Moving the cube moves the pick result away from the center.
        let mut t = s.local(cube);
        t.pos.x = 50.0;
        s.set_local(cube, t, 1);
        let (o, d) = cam.ray(w as f32 / 2.0, h as f32 / 2.0, w as f32, h as f32);
        assert_eq!(pick(&s, o, d), None);
        let (c, r) = node_focus(&s, cube);
        assert!((c - Vec3::new(50.0, 0.0, 0.0)).length() < 1e-3 && r > 0.8);
    }

    #[test]
    fn camera_controls() {
        let mut c = OrbitCamera::default();
        let d0 = c.distance;
        c.zoom(2.0);
        assert!(c.distance < d0);
        c.zoom(-2.0);
        assert!((c.distance - d0).abs() < 1e-3);
        let t0 = c.target;
        c.pan(100.0, 0.0, 500.0);
        assert!((c.target - t0).length() > 0.1);
        c.orbit(0.0, 10_000.0);
        assert!(c.pitch >= -1.55 && c.pitch <= 1.55);
        c.focus(Vec3::new(1.0, 2.0, 3.0), 0.5);
        assert_eq!(c.target, Vec3::new(1.0, 2.0, 3.0));
    }

    #[test]
    fn directional_light_changes_shading() {
        let dir = std::env::temp_dir();
        let mut s = EditScene::new(SceneTemplate::ThreeD, &dir);
        s.add_node(s.root, NewNode::MeshInstance3D(Primitive::Box)).unwrap();
        let cam = OrbitCamera { distance: 3.0, ..Default::default() };
        let mut v = SceneView::new();
        v.render(&s, &cam.view(), &cam.proj(1.0), 64, 64);
        let before = v.pixels[32 * 64 + 32];
        let sun = s.add_node(s.root, NewNode::DirectionalLight3D).unwrap();
        if let Some(NodeKind::Light { range, .. }) = s.kind_of(sun) {
            s.set_kind(sun, NodeKind::Light { color: Vec3::new(1.0, 0.2, 0.2), intensity: 1.0, range }, 7);
        }
        v.render(&s, &cam.view(), &cam.proj(1.0), 64, 64);
        assert_ne!(v.pixels[32 * 64 + 32], before);
    }
}
