//! Editor operations on resources and files: built-in primitives, mesh
//! parameters, model import, prefabs; plus viewport helpers (grid, node
//! gizmos, bounds) and the fly camera.

use crate::{Editor, Gizmo};
use rail_assets::Value;
use rail_input::Key;
use rail_math::{Mat4, Vec3};
use rail_render::{MeshHandle, Shading};
use rail_scene::{NodeId, NodeKind, Prefab, SceneDoc, SceneResources};
use rail_ui::Canvas;

/// Built-in primitives offered in the asset panel: (label, base name, description).
pub fn primitive(kind: &str) -> Option<(&'static str, Value)> {
    let col = |r: f32, g: f32, b: f32| Value::tup(&[r, g, b]);
    Some(match kind {
        "cube" => ("cube", Value::st("Cuboid", vec![("half", Value::tup(&[0.5, 0.5, 0.5])), ("color", col(0.8, 0.55, 0.35))])),
        "sphere" => ("sphere", Value::st("Sphere", vec![("radius", Value::num(0.5)), ("rings", Value::num(8)), ("segments", Value::num(12)), ("color", col(0.35, 0.55, 0.9))])),
        "ramp" => ("ramp", Value::st("Wedge", vec![("lo", Value::tup(&[-1.0, 0.0, -1.0])), ("hi", Value::tup(&[1.0, 1.0, 1.0])), ("color", col(0.6, 0.55, 0.5))])),
        "plane" => ("plane", Value::st("Grid", vec![("size", Value::tup(&[10.0, 10.0])), ("div", Value::tup(&[10.0, 10.0])), ("color", col(0.4, 0.45, 0.38))])),
        _ => return None,
    })
}

/// Numeric parameters of a mesh description that the inspector edits:
/// (field, component count, labels).
pub fn mesh_params(desc: &Value) -> &'static [(&'static str, usize, &'static [&'static str])] {
    match desc.name() {
        Some("Cuboid") => &[("half", 3, &["HX", "HY", "HZ"]), ("color", 3, &["R", "G", "B"])],
        Some("Sphere") => &[("radius", 1, &["RADIUS"]), ("color", 3, &["R", "G", "B"])],
        Some("Grid") => &[("size", 2, &["W", "D"]), ("color", 3, &["R", "G", "B"])],
        Some("Wedge") => &[("lo", 3, &["LX", "LY", "LZ"]), ("hi", 3, &["HX", "HY", "HZ"]), ("color", 3, &["R", "G", "B"])],
        _ => &[],
    }
}

/// Read component `i` of field `f` (numbers or tuples).
pub fn param_get(desc: &Value, f: &str, i: usize) -> f32 {
    match desc.get(f) {
        Some(Value::Num(n)) => *n as f32,
        Some(v) => v.items().get(i).and_then(|x| x.as_f32()).unwrap_or(0.0),
        None => 0.0,
    }
}

/// Copy of `desc` with component `i` of field `f` set to `v`.
pub fn param_set(desc: &Value, f: &str, n: usize, i: usize, v: f32) -> Value {
    let mut out = desc.clone();
    if let Value::Struct(_, fields) = &mut out {
        let new = if n == 1 {
            Value::num(v)
        } else {
            let mut vals: Vec<f32> = (0..n).map(|k| param_get(desc, f, k)).collect();
            vals[i] = v;
            Value::tup(&vals)
        };
        match fields.iter_mut().find(|(k, _)| k == f) {
            Some(slot) => slot.1 = new,
            None => fields.push((f.to_string(), new)),
        }
    }
    out
}

impl Editor {
    /// Create a named mesh resource from a description (unique name).
    pub fn create_resource(&mut self, base: &str, desc: &Value) -> Result<(String, MeshHandle), String> {
        let name = self.lib.unique_name(base);
        let h = self.lib.bind(&mut self.meshes).mesh(&name, Some(desc))?;
        Ok((name, h))
    }

    /// Add a node showing a new built-in primitive (`cube`, `sphere`, ...).
    pub fn add_primitive(&mut self, kind: &str) -> Option<NodeId> {
        let (base, desc) = primitive(kind)?;
        match self.create_resource(base, &desc) {
            Ok((name, h)) => {
                let id = self.add_node(&name, NodeKind::MeshInstance { mesh: h, tint: Vec3::ONE, shading: Shading::Flat })?;
                self.place_in_view(id);
                Some(id)
            }
            Err(e) => {
                self.console.push(format!("ERROR {e}"));
                None
            }
        }
    }

    /// New nodes appear at the camera's focus point (on the ground).
    fn place_in_view(&mut self, id: NodeId) {
        let target = self.cam.3;
        let parent_inv = self.tree.get(id).and_then(|n| n.parent()).and_then(|p| self.tree.global(p)).map(|m| m.inverse()).unwrap_or(Mat4::IDENTITY);
        if let Some(mut t) = self.tree.local(id) {
            t.pos = parent_inv.transform_point(Vec3::new(target.x, target.y.max(0.0), target.z));
            self.tree.set_local(id, t);
            self.tree.update_transforms();
        }
    }

    /// Change one parameter of a mesh resource; every node using it updates.
    pub fn set_mesh_param(&mut self, h: MeshHandle, field: &str, n: usize, i: usize, v: f32) -> bool {
        let Some(name) = self.lib.name_of(h).map(str::to_string) else { return false };
        let Some(desc) = self.lib.desc(&name).cloned() else { return false };
        let new = param_set(&desc, field, n, i, v);
        match self.lib.bind(&mut self.meshes).mesh(&name, Some(&new)) {
            Ok(_) => {
                self.dirty = true;
                true
            }
            Err(e) => {
                self.console.push(format!("ERROR {e}"));
                false
            }
        }
    }

    /// Import a model file (path relative to the project) as a resource and
    /// add a node for it.
    pub fn import_model(&mut self, rel: &str) -> Option<NodeId> {
        let lower = rel.to_lowercase();
        let ty = if lower.ends_with(".obj") {
            "Obj"
        } else if lower.ends_with(".gltf") || lower.ends_with(".glb") {
            "Gltf"
        } else {
            return None;
        };
        let stem = std::path::Path::new(rel).file_stem().and_then(|s| s.to_str()).unwrap_or("model").to_string();
        let desc = Value::Tuple(Some(ty.into()), vec![Value::str(rel)]);
        match self.create_resource(&stem, &desc) {
            Ok((name, h)) => {
                let id = self.add_node(&name, NodeKind::MeshInstance { mesh: h, tint: Vec3::ONE, shading: Shading::Flat })?;
                self.place_in_view(id);
                self.console.push(format!("imported {rel}"));
                Some(id)
            }
            Err(e) => {
                self.console.push(format!("ERROR {e}"));
                None
            }
        }
    }

    /// Save the selected subtree as `prefabs/<name>.rscn`.
    pub fn save_prefab(&mut self) -> Result<String, String> {
        let id = self.selected.ok_or("select a node first")?;
        let (prefab, ids) = Prefab::from_subtree_with_ids(&mut self.tree, id);
        let data = self.data.iter().filter_map(|(n, v)| ids.iter().position(|i| i == n).map(|i| (i, v.clone()))).collect();
        let name = self.tree.get(id).map(|n| n.name.as_str().to_string()).unwrap_or_else(|| "prefab".into());
        let doc = SceneDoc { name: name.clone(), prefab, data };
        let rel = format!("prefabs/{name}.rscn");
        let path = self.base.join(&rel);
        std::fs::create_dir_all(path.parent().expect("has parent")).map_err(|e| e.to_string())?;
        let text = format!("// Prefab saved by the Rail editor.\n{}", doc.to_ron(&self.lib.bind(&mut self.meshes)));
        std::fs::write(&path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        if !self.files.contains(&rel) {
            self.files.push(rel.clone());
        }
        self.console.push(format!("saved prefab {rel}"));
        Ok(rel)
    }

    /// Add an instance of a scene / prefab file under the selection.
    pub fn instance_scene(&mut self, rel: &str) -> Result<NodeId, String> {
        let path = self.base.join(rel);
        if path.canonicalize().ok() == self.path.canonicalize().ok() {
            return Err("a scene cannot contain itself".into());
        }
        let doc = SceneDoc::load(&path.to_string_lossy(), &mut self.lib.bind(&mut self.meshes))?;
        self.push_undo();
        let parent = self.selected.unwrap_or(self.scene_root);
        let ids = doc.instantiate(&mut self.tree, parent).ok_or("scene is full")?;
        for (i, v) in &doc.data {
            if let Some(n) = ids.get(*i) {
                self.data.push((*n, v.clone()));
            }
        }
        self.tree.update_transforms();
        self.select(Some(ids[0]), false);
        self.console.push(format!("instanced {rel}"));
        Ok(ids[0])
    }

    /// Click on a file in the FILES tab.
    pub fn open_file(&mut self, rel: &str) {
        let lower = rel.to_lowercase();
        if lower.ends_with(".obj") || lower.ends_with(".gltf") || lower.ends_with(".glb") {
            self.import_model(rel);
        } else if lower.ends_with(".rscn") {
            if let Err(e) = self.instance_scene(rel) {
                self.console.push(format!("ERROR {e}"));
            }
        } else if crate::script_ops::is_script_file(&lower) {
            self.open_script(rel);
        } else {
            self.console.push(format!("{rel}: nothing to do for this file type"));
        }
    }

    // ------------------------------------------------------------ camera

    pub(crate) fn eye(&self) -> Vec3 {
        let (yaw, pitch, dist, target) = self.cam;
        target + Vec3::new(yaw.sin() * pitch.cos(), -pitch.sin(), yaw.cos() * pitch.cos()) * dist
    }

    /// Right mouse held over the viewport: look around (eye fixed) and fly
    /// with W/A/S/D, Q/E down/up, Shift faster. Alt + right mouse orbits.
    /// The wheel zooms toward the focus point.
    pub(crate) fn camera_controls(&mut self, dt: f32) {
        let over = self.lay.viewport.contains(self.ui.input.mx, self.ui.input.my) && !self.ui.over_ui;
        if over && self.raw.wheel != 0.0 {
            self.cam.2 = (self.cam.2 * 0.85f32.powf(self.raw.wheel)).clamp(0.5, 500.0);
        }
        if !(self.raw.is_down(Key::MouseRight) && (over || self.flying)) {
            self.flying = false;
            return;
        }
        self.flying = true;
        let (dx, dy) = (self.raw.mouse_dx, self.raw.mouse_dy);
        if self.raw.is_down(Key::Alt) {
            self.cam.0 -= dx * 0.01;
            self.cam.1 = (self.cam.1 - dy * 0.01).clamp(-1.5, 1.5);
            return;
        }
        let eye = self.eye();
        self.cam.0 -= dx * 0.006;
        self.cam.1 = (self.cam.1 + dy * 0.006).clamp(-1.5, 1.5);
        let back = (self.eye() - self.cam.3).normalize_or_zero();
        let fwd = -back;
        let right = fwd.cross(Vec3::Y).normalize_or_zero();
        let mut mv = Vec3::ZERO;
        let k = |key: Key| if self.raw.is_down(key) { 1.0 } else { 0.0 };
        mv += fwd * (k(Key::W) - k(Key::S));
        mv += right * (k(Key::D) - k(Key::A));
        mv += Vec3::Y * (k(Key::E) - k(Key::Q));
        let speed = (self.cam.2 * 0.8).clamp(2.0, 60.0) * if self.raw.is_down(Key::Shift) { 3.0 } else { 1.0 };
        // Keep the eye where it was after the look change, then fly.
        self.cam.3 = eye - back * self.cam.2 + mv * (speed * dt);
    }

    // ------------------------------------------------------------ helpers

    pub(crate) fn line3(&self, c: &mut Canvas, a: Vec3, b: Vec3, col: u32) {
        if let (Some(p), Some(q)) = (self.project(a), self.project(b)) {
            c.line(p.0 as i32, p.1 as i32, q.0 as i32, q.1 as i32, col);
        }
    }

    fn box_lines(&self, c: &mut Canvas, m: &Mat4, lo: Vec3, hi: Vec3, col: u32) {
        let corner = |i: usize| m.transform_point(Vec3::new(if i & 1 == 0 { lo.x } else { hi.x }, if i & 2 == 0 { lo.y } else { hi.y }, if i & 4 == 0 { lo.z } else { hi.z }));
        for (a, b) in [(0, 1), (2, 3), (4, 5), (6, 7), (0, 2), (1, 3), (4, 6), (5, 7), (0, 4), (1, 5), (2, 6), (3, 7)] {
            self.line3(c, corner(a), corner(b), col);
        }
    }

    /// Ground grid (1 m, brighter every 5 m) and the world X / Z axes.
    pub(crate) fn draw_grid(&self, c: &mut Canvas) {
        let t = self.cam.3;
        let (cx, cz) = (t.x.round(), t.z.round());
        let n = (self.cam.2 * 1.5).clamp(10.0, 60.0) as i32;
        for i in -n..=n {
            let (x, z) = (cx + i as f32, cz + i as f32);
            let colx = if (x as i32) == 0 { 0x5080ff } else if (x as i32) % 5 == 0 { 0x50565e } else { 0x383d44 };
            let colz = if (z as i32) == 0 { 0xe05050 } else if (z as i32) % 5 == 0 { 0x50565e } else { 0x383d44 };
            self.line3(c, Vec3::new(x, 0.0, cz - n as f32), Vec3::new(x, 0.0, cz + n as f32), colx);
            self.line3(c, Vec3::new(cx - n as f32, 0.0, z), Vec3::new(cx + n as f32, 0.0, z), colz);
        }
    }

    /// Wireframes for cameras, lights, areas and the selected meshes' bounds.
    pub(crate) fn draw_helpers(&self, c: &mut Canvas) {
        for &id in self.tree.ordered() {
            let (Some(n), Some(m)) = (self.tree.get(id), self.tree.global(id)) else { continue };
            let o = m.transform_point(Vec3::ZERO);
            match n.kind {
                NodeKind::Camera { fov, current, .. } => {
                    let col = if current { 0xffd040 } else { 0xa0a0a0 };
                    let h = (fov * 0.5).tan();
                    let corners = [(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)].map(|(x, y)| m.transform_point(Vec3::new(x * h * 1.6, y * h * 0.9, -1.0)));
                    for k in 0..4 {
                        self.line3(c, o, corners[k], col);
                        self.line3(c, corners[k], corners[(k + 1) % 4], col);
                    }
                }
                NodeKind::Light { .. } => {
                    for d in [Vec3::new(0.4, 0.0, 0.0), Vec3::new(0.0, 0.4, 0.0), Vec3::new(0.0, 0.0, 0.4)] {
                        self.line3(c, o - d, o + d, 0xfff080);
                    }
                }
                NodeKind::Area { half, .. } => self.box_lines(c, &m, -half, half, 0x40e0c0),
                NodeKind::MeshInstance { mesh, .. } if self.is_selected(id) => {
                    if let Some(mesh) = self.meshes.get(mesh) {
                        let (mut lo, mut hi) = (Vec3::splat(f32::MAX), Vec3::splat(f32::MIN));
                        for v in &mesh.vertices {
                            lo = lo.min(v.pos);
                            hi = hi.max(v.pos);
                        }
                        if lo.x <= hi.x {
                            self.box_lines(c, &m, lo, hi, 0xffa020);
                        }
                    }
                }
                _ => {}
            }
        }
    }

    /// World direction of gizmo axis `a` (local axes follow the node).
    pub(crate) fn axis_dir(&self, a: usize) -> Vec3 {
        let mut d = Vec3::ZERO;
        d.set(a, 1.0);
        if self.local && self.gizmo != Gizmo::Scale {
            if let Some(m) = self.selected.and_then(|s| self.tree.global(s)) {
                let w = m.transform_vector(d).normalize_or_zero();
                if w != Vec3::ZERO {
                    return w;
                }
            }
        }
        if self.gizmo == Gizmo::Scale {
            if let Some(m) = self.selected.and_then(|s| self.tree.global(s)) {
                let w = m.transform_vector(d).normalize_or_zero();
                if w != Vec3::ZERO {
                    return w;
                }
            }
        }
        d
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn params_round_trip() {
        let (_, d) = primitive("cube").unwrap();
        assert_eq!(mesh_params(&d).len(), 2);
        let d2 = param_set(&d, "half", 3, 1, 2.0);
        assert_eq!(param_get(&d2, "half", 1), 2.0);
        assert_eq!(param_get(&d2, "half", 0), 0.5);
        let (_, s) = primitive("sphere").unwrap();
        assert_eq!(param_get(&param_set(&s, "radius", 1, 0, 1.5), "radius", 0), 1.5);
    }
}
