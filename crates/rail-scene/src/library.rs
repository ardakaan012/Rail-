//! `MeshLibrary`: the resource manager for scenes. Named meshes built from
//! descriptions (`Cuboid(..)`, `Sphere(..)`, `Grid(..)`, `ColorCube(..)`,
//! `Wedge(..)`) or imported from files (`Obj("x.obj")`, `Gltf("x.glb")`),
//! loaded once and shared by handle. Reloading a scene whose description
//! changed rebuilds the mesh in place (same handle, bumped version), which is
//! what hot reload needs.

use crate::serialize::SceneResources;
use rail_assets::Value;
use rail_math::Vec3;
use rail_render::{Mesh, MeshHandle, MeshStore};
use std::path::{Path, PathBuf};

pub struct MeshLibrary {
    base: PathBuf,
    meshes: Vec<(String, MeshHandle, Option<Value>)>,
    customs: Vec<String>,
    files: Vec<String>,
}

/// `MeshLibrary` + the `MeshStore` it fills, borrowed together.
pub struct Binder<'a> {
    pub lib: &'a mut MeshLibrary,
    pub store: &'a mut MeshStore,
}

fn col(v: Option<&Value>) -> Result<Vec3, String> {
    match v {
        None => Ok(Vec3::splat(0.8)),
        Some(v) => v.floats::<3>().map(|c| Vec3::new(c[0], c[1], c[2])).ok_or_else(|| "color must be (r, g, b)".into()),
    }
}

fn f(v: &Value, k: &str, def: f32) -> Result<f32, String> {
    match v.get(k) {
        None => Ok(def),
        Some(x) => x.as_f32().ok_or_else(|| format!("{k} must be a number")),
    }
}

fn vec3(v: &Value, k: &str, def: Vec3) -> Result<Vec3, String> {
    match v.get(k) {
        None => Ok(def),
        Some(x) => x.floats::<3>().map(|a| Vec3::new(a[0], a[1], a[2])).ok_or_else(|| format!("{k} must be (x, y, z)")),
    }
}

impl MeshLibrary {
    /// `base`: folder that relative file paths in descriptions resolve against.
    pub fn new(base: impl AsRef<Path>) -> Self {
        Self { base: base.as_ref().to_path_buf(), meshes: Vec::new(), customs: Vec::new(), files: Vec::new() }
    }

    pub fn bind<'a>(&'a mut self, store: &'a mut MeshStore) -> Binder<'a> {
        Binder { lib: self, store }
    }

    /// Register a mesh made in code under a name (no description: it is not
    /// written to scene files, which must then be loaded with the same code).
    pub fn insert(&mut self, store: &mut MeshStore, name: &str, mesh: Mesh) -> MeshHandle {
        let h = store.add(mesh);
        self.meshes.push((name.to_string(), h, None));
        h
    }

    /// Registered meshes: (name, handle).
    pub fn names(&self) -> impl Iterator<Item = (&str, MeshHandle)> {
        self.meshes.iter().map(|m| (m.0.as_str(), m.1))
    }

    /// Description a named mesh was built from (None for code-made meshes).
    pub fn desc(&self, name: &str) -> Option<&Value> {
        self.meshes.iter().find(|m| m.0 == name).and_then(|m| m.2.as_ref())
    }

    pub fn name_of(&self, h: MeshHandle) -> Option<&str> {
        self.meshes.iter().find(|m| m.1 == h).map(|m| m.0.as_str())
    }

    /// `base`, or `base_2`, `base_3`, ... whichever is not taken yet.
    pub fn unique_name(&self, base: &str) -> String {
        if self.find(base).is_none() {
            return base.to_string();
        }
        (2..).map(|i| format!("{base}_{i}")).find(|n| self.find(n).is_none()).expect("unbounded")
    }

    /// Base folder for relative file paths.
    pub fn base(&self) -> &Path {
        &self.base
    }

    pub fn find(&self, name: &str) -> Option<MeshHandle> {
        self.meshes.iter().find(|m| m.0 == name).map(|m| m.1)
    }

    /// Files imported so far (absolute or relative to the working dir), for
    /// hot-reload watching.
    pub fn files(&self) -> &[String] {
        &self.files
    }

    /// Build a mesh from a description.
    pub fn build(&mut self, desc: &Value) -> Result<Mesh, String> {
        let kind = desc.name().ok_or("mesh resource must be e.g. Cuboid(..) or Obj(\"file\")")?;
        let file = |s: &Self| -> Result<String, String> {
            let p = desc.items().first().and_then(|v| v.as_str()).ok_or_else(|| format!("{kind} needs a file name"))?;
            Ok(s.base.join(p).to_string_lossy().into_owned())
        };
        let mesh = match kind {
            "Cuboid" => Mesh::cuboid(vec3(desc, "half", Vec3::splat(0.5))?, col(desc.get("color"))?),
            "ColorCube" => Mesh::color_cube(f(desc, "half", 0.5)?),
            "Sphere" => {
                let n = |k: &str, d: u32| desc.get(k).and_then(|v| v.as_u32()).unwrap_or(d).clamp(3, 64) as usize;
                Mesh::sphere(f(desc, "radius", 0.5)?, n("rings", 8), n("segments", 12), col(desc.get("color"))?)
            }
            "Grid" => {
                let size = desc.get("size").and_then(|v| v.floats::<2>()).unwrap_or([10.0, 10.0]);
                let div = desc.get("div").and_then(|v| v.floats::<2>()).unwrap_or([10.0, 10.0]);
                Mesh::grid(size[0], size[1], div[0].clamp(1.0, 512.0) as usize, div[1].clamp(1.0, 512.0) as usize, col(desc.get("color"))?)
            }
            "Wedge" => Mesh::wedge(vec3(desc, "lo", Vec3::splat(-0.5))?, vec3(desc, "hi", Vec3::splat(0.5))?, col(desc.get("color"))?),
            "Obj" => {
                let p = file(self)?;
                self.note_file(&p);
                rail_assets::obj::load(&p)?
            }
            "Gltf" => {
                let p = file(self)?;
                self.note_file(&p);
                rail_assets::gltf::load(&p)?
            }
            other => return Err(format!("unknown mesh resource type '{other}'")),
        };
        Ok(mesh)
    }

    fn note_file(&mut self, p: &str) {
        if !self.files.iter().any(|f| f == p) {
            self.files.push(p.to_string());
        }
    }

    /// Rebuild every described mesh whose source file is `path` (hot reload).
    pub fn reload_file(&mut self, store: &mut MeshStore, path: &str) -> Result<usize, String> {
        let mut n = 0;
        for i in 0..self.meshes.len() {
            let Some(desc) = self.meshes[i].2.clone() else { continue };
            let p = desc.items().first().and_then(|v| v.as_str()).map(|p| self.base.join(p).to_string_lossy().into_owned());
            if p.as_deref() == Some(path) {
                let m = self.build(&desc)?;
                if let Some(slot) = store.get_mut(self.meshes[i].1) {
                    *slot = m;
                    n += 1;
                }
            }
        }
        Ok(n)
    }
}

impl SceneResources for Binder<'_> {
    fn mesh(&mut self, name: &str, desc: Option<&Value>) -> Result<MeshHandle, String> {
        if let Some(i) = self.lib.meshes.iter().position(|m| m.0 == name) {
            // Known name: rebuild in place if the description changed.
            if let Some(d) = desc {
                if self.lib.meshes[i].2.as_ref() != Some(d) {
                    let m = self.lib.build(d).map_err(|e| format!("resource '{name}': {e}"))?;
                    let h = self.lib.meshes[i].1;
                    if let Some(slot) = self.store.get_mut(h) {
                        *slot = m;
                    }
                    self.lib.meshes[i].2 = Some(d.clone());
                }
            }
            return Ok(self.lib.meshes[i].1);
        }
        let d = desc.ok_or_else(|| format!("mesh '{name}' is not in resources and not registered"))?;
        let m = self.lib.build(d).map_err(|e| format!("resource '{name}': {e}"))?;
        let h = self.store.add(m);
        self.lib.meshes.push((name.to_string(), h, Some(d.clone())));
        Ok(h)
    }

    fn mesh_name(&self, h: MeshHandle) -> Option<String> {
        self.lib.meshes.iter().find(|m| m.1 == h).map(|m| m.0.clone())
    }

    fn mesh_desc(&self, h: MeshHandle) -> Option<Value> {
        self.lib.meshes.iter().find(|m| m.1 == h).and_then(|m| m.2.clone())
    }

    fn custom_id(&mut self, name: &str) -> u32 {
        if let Some(i) = self.lib.customs.iter().position(|c| c == name) {
            return i as u32;
        }
        self.lib.customs.push(name.to_string());
        self.lib.customs.len() as u32 - 1
    }

    fn custom_name(&self, id: u32) -> Option<String> {
        self.lib.customs.get(id as usize).cloned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::serialize::SceneDoc;
    use crate::tree::{NodeKind, SceneTree};

    #[test]
    fn resources_load_once_and_hot_swap() {
        let dir = std::env::temp_dir().join(format!("rail-lib-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join("tri.obj"), "v 0 0 0\nv 1 0 0\nv 0 1 0\nf 1 2 3\n").unwrap();
        let src = |size: f32| {
            format!(
                r#"Scene(name: "t", resources: {{"box": Cuboid(half: ({size}, 1, 1), color: (1, 0, 0)), "tri": Obj("tri.obj")}},
                nodes: [(name: "r"), (name: "a", kind: MeshInstance(mesh: "box")), (name: "b", kind: MeshInstance(mesh: "box")),
                        (name: "c", kind: MeshInstance(mesh: "tri"))])"#
            )
        };
        let mut lib = MeshLibrary::new(&dir);
        let mut store = MeshStore::new();
        let doc = SceneDoc::parse(&src(1.0), &mut lib.bind(&mut store)).unwrap();
        assert_eq!(store.len(), 2, "box shared by two nodes");
        let NodeKind::MeshInstance { mesh: boxh, .. } = doc.prefab.nodes[1].kind else { panic!() };
        let v0 = store.version(boxh);
        // Same text again: nothing rebuilt.
        SceneDoc::parse(&src(1.0), &mut lib.bind(&mut store)).unwrap();
        assert_eq!(store.version(boxh), v0);
        // Changed description: rebuilt in place under the same handle.
        SceneDoc::parse(&src(3.0), &mut lib.bind(&mut store)).unwrap();
        assert_ne!(store.version(boxh), v0);
        assert!(store.get(boxh).unwrap().bounds_radius > 3.0);
        assert_eq!(store.len(), 2);
        // Saved file keeps the resource table.
        let mut tree = SceneTree::new(16);
        let root = tree.root();
        let ids = doc.instantiate(&mut tree, root).unwrap();
        let text = SceneDoc::capture(&mut tree, ids[0], "t").to_ron(&lib.bind(&mut store));
        assert!(text.contains("Cuboid(") && text.contains("Obj(\"tri.obj\")"), "{text}");
        // Source file edit → reload_file swaps the mesh.
        let tri = lib.find("tri").unwrap();
        std::fs::write(dir.join("tri.obj"), "v 0 0 0\nv 9 0 0\nv 0 9 0\nf 1 2 3\n").unwrap();
        let path = lib.files()[0].clone();
        assert_eq!(lib.reload_file(&mut store, &path).unwrap(), 1);
        assert!(store.get(tri).unwrap().bounds_radius > 4.0);
        let _ = std::fs::remove_dir_all(&dir);
    }
}
