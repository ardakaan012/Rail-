//! Scene files: a node tree saved as human-readable RON.
//!
//! ```text
//! Scene(
//!     name: "Yard",
//!     resources: {
//!         "crate": Cuboid(half: (0.5, 0.5, 0.5), color: (0.6, 0.45, 0.25)),
//!         "statue": Obj("models/statue.obj"),
//!     },
//!     nodes: [
//!         (name: "Yard", kind: Node3D),
//!         (name: "Props", kind: Node3D),
//!         (name: "Crate", parent: "Props", pos: (2, 0.5, 0),
//!          kind: MeshInstance(mesh: "crate", tint: (1, 1, 1), shading: Flat)),
//!         (name: "Grid", kind: Custom("GridMap"), data: GridMap(cell: 2, rows: ["#.#"])),
//!     ],
//! )
//! ```
//!
//! The first node is the scene root; every other node names its parent by a
//! path relative to the root (`"."` = root, the default) or by index. Fields
//! at their defaults are omitted when saving. `data:` holds free-form game
//! data for a node (Godot's exported properties); the engine keeps it next
//! to the tree and hands it to the game. A scene file is also a prefab:
//! instance it any number of times.

use crate::prefab::{Prefab, PrefabNode};
use crate::tree::{Name, NodeId, NodeKind, SceneTree, Transform};
use rail_assets::{parse_ron, to_ron, Value};
use rail_math::{Quat, Vec2, Vec3};
use rail_render::{MeshHandle, Shading};

/// Name ↔ handle mapping for things a scene refers to.
pub trait SceneResources {
    /// Resolve (and if needed create) the mesh `name`; `desc` is its entry in
    /// the file's `resources` table, if any.
    fn mesh(&mut self, name: &str, desc: Option<&Value>) -> Result<MeshHandle, String>;
    fn mesh_name(&self, h: MeshHandle) -> Option<String>;
    /// Description to write into `resources` when saving (None = omit).
    fn mesh_desc(&self, h: MeshHandle) -> Option<Value>;
    /// Stable id for a custom node type name.
    fn custom_id(&mut self, name: &str) -> u32;
    fn custom_name(&self, id: u32) -> Option<String>;
}

/// A parsed scene: nodes as a prefab plus per-node game data.
#[derive(Clone, Debug, Default)]
pub struct SceneDoc {
    pub name: String,
    pub prefab: Prefab,
    /// `(node index, data)` for nodes with a `data:` field.
    pub data: Vec<(usize, Value)>,
}

fn v3(v: Vec3) -> Value {
    Value::tup(&[v.x, v.y, v.z])
}

fn read_v3(v: Option<&Value>, def: Vec3) -> Result<Vec3, String> {
    match v {
        None => Ok(def),
        Some(v) => v.floats::<3>().map(|a| Vec3::new(a[0], a[1], a[2])).ok_or_else(|| "expected (x, y, z)".to_string()),
    }
}

fn num(v: Option<&Value>, def: f32) -> Result<f32, String> {
    match v {
        None => Ok(def),
        Some(v) => v.as_f32().ok_or_else(|| "expected a number".to_string()),
    }
}

fn int(v: Option<&Value>, def: u32) -> Result<u32, String> {
    match v {
        None => Ok(def),
        Some(v) => v.as_u32().ok_or_else(|| "expected a non-negative integer".to_string()),
    }
}

fn shading_name(s: Shading) -> &'static str {
    match s {
        Shading::Flat => "Flat",
        Shading::Vertex => "Vertex",
        Shading::Unlit => "Unlit",
    }
}

fn kind_to_value(k: &NodeKind, res: &dyn SceneResources) -> Value {
    match *k {
        NodeKind::Node => Value::ident("Node"),
        NodeKind::Node3D => Value::ident("Node3D"),
        NodeKind::Node2D => Value::ident("Node2D"),
        NodeKind::MeshInstance { mesh, tint, shading } => Value::st(
            "MeshInstance",
            vec![
                ("mesh", res.mesh_name(mesh).map(|n| Value::str(&n)).unwrap_or(Value::num(mesh.0))),
                ("tint", v3(tint)),
                ("shading", Value::ident(shading_name(shading))),
            ],
        ),
        NodeKind::Camera { fov, near, far, current } => Value::st(
            "Camera",
            vec![("fov", Value::num(fov)), ("near", Value::num(near)), ("far", Value::num(far)), ("current", Value::Bool(current))],
        ),
        NodeKind::Light { color, intensity, range } => {
            Value::st("Light", vec![("color", v3(color)), ("intensity", Value::num(intensity)), ("range", Value::num(range))])
        }
        NodeKind::StaticBody { collider } => Value::st("StaticBody", vec![("collider", Value::num(collider))]),
        NodeKind::RigidBody { prop } => Value::st("RigidBody", vec![("prop", Value::num(prop))]),
        NodeKind::CharacterBody { slot } => Value::st("CharacterBody", vec![("slot", Value::num(slot))]),
        NodeKind::Area { half, mask } => Value::st("Area", vec![("half", v3(half)), ("mask", Value::num(mask))]),
        NodeKind::Sprite2D { texture, size, color } => Value::st(
            "Sprite2D",
            vec![("texture", Value::num(texture)), ("size", Value::tup(&[size.x, size.y])), ("color", v3(color))],
        ),
        NodeKind::AudioSource { sound, volume } => {
            Value::st("AudioSource", vec![("sound", Value::num(sound)), ("volume", Value::num(volume))])
        }
        NodeKind::Custom(id) => match res.custom_name(id) {
            Some(n) => Value::Tuple(Some("Custom".into()), vec![Value::str(&n)]),
            None => Value::Tuple(Some("Custom".into()), vec![Value::num(id)]),
        },
    }
}

fn kind_from_value(v: &Value, res: &mut dyn SceneResources, resources: Option<&Value>) -> Result<NodeKind, String> {
    let name = v.name().ok_or("kind must be a name like Node3D or MeshInstance(..)")?;
    let f = |k: &str| v.get(k);
    Ok(match name {
        "Node" => NodeKind::Node,
        "Node3D" => NodeKind::Node3D,
        "Node2D" => NodeKind::Node2D,
        "MeshInstance" => {
            let mesh = match f("mesh") {
                Some(Value::Str(n)) => res.mesh(n, resources.and_then(|r| r.get(n)))?,
                Some(Value::Num(n)) => MeshHandle(*n as u32),
                _ => return Err("MeshInstance needs mesh: \"name\"".into()),
            };
            let shading = match f("shading").and_then(|s| s.as_ident()).unwrap_or("Flat") {
                "Flat" => Shading::Flat,
                "Vertex" => Shading::Vertex,
                "Unlit" => Shading::Unlit,
                s => return Err(format!("unknown shading '{s}'")),
            };
            NodeKind::MeshInstance { mesh, tint: read_v3(f("tint"), Vec3::ONE)?, shading }
        }
        "Camera" => NodeKind::Camera {
            fov: num(f("fov"), 1.0)?,
            near: num(f("near"), 0.1)?,
            far: num(f("far"), 100.0)?,
            current: f("current").and_then(|b| b.as_bool()).unwrap_or(false),
        },
        "Light" => NodeKind::Light { color: read_v3(f("color"), Vec3::ONE)?, intensity: num(f("intensity"), 1.0)?, range: num(f("range"), 0.0)? },
        "StaticBody" => NodeKind::StaticBody { collider: int(f("collider"), 0)? },
        "RigidBody" => NodeKind::RigidBody { prop: int(f("prop"), 0)? },
        "CharacterBody" => NodeKind::CharacterBody { slot: int(f("slot"), 0)? },
        "Area" => NodeKind::Area { half: read_v3(f("half"), Vec3::splat(0.5))?, mask: int(f("mask"), u32::MAX)? },
        "Sprite2D" => {
            let size = match f("size") {
                Some(s) => s.floats::<2>().map(|a| Vec2::new(a[0], a[1])).ok_or("size must be (w, h)")?,
                None => Vec2::new(1.0, 1.0),
            };
            NodeKind::Sprite2D { texture: int(f("texture"), u32::MAX)?, size, color: read_v3(f("color"), Vec3::ONE)? }
        }
        "AudioSource" => NodeKind::AudioSource { sound: int(f("sound"), 0)?.min(u16::MAX as u32) as u16, volume: num(f("volume"), 1.0)? },
        "Custom" => match v.items().first() {
            Some(Value::Str(n)) => NodeKind::Custom(res.custom_id(n)),
            Some(Value::Num(n)) => NodeKind::Custom(*n as u32),
            _ => return Err("Custom needs a type name or id".into()),
        },
        other => return Err(format!("unknown node kind '{other}'")),
    })
}

impl SceneDoc {
    /// Capture `root` and its subtree.
    pub fn capture(tree: &mut SceneTree, root: NodeId, name: &str) -> SceneDoc {
        SceneDoc { name: name.to_string(), prefab: Prefab::from_subtree(tree, root), data: Vec::new() }
    }

    pub fn node_index(&self, name: &str) -> Option<usize> {
        self.prefab.nodes.iter().position(|n| n.name.as_str() == name)
    }

    pub fn data(&self, index: usize) -> Option<&Value> {
        self.data.iter().find(|(i, _)| *i == index).map(|(_, v)| v)
    }

    /// Game data of the first node named `name`.
    pub fn data_by_name(&self, name: &str) -> Option<&Value> {
        self.data(self.node_index(name)?)
    }

    /// Path of node `i` relative to the root (`"."` for the root).
    fn path_of(&self, i: usize) -> String {
        let mut parts = Vec::new();
        let mut cur = i;
        while let Some(p) = self.prefab.nodes[cur].parent {
            parts.push(self.prefab.nodes[cur].name.as_str());
            cur = p as usize;
        }
        if parts.is_empty() {
            return ".".into();
        }
        parts.reverse();
        parts.join("/")
    }

    fn resolve(&self, upto: usize, path: &str) -> Option<usize> {
        let mut cur = 0usize;
        for part in path.split('/').filter(|p| !p.is_empty() && *p != ".") {
            cur = (1..upto).find(|&j| self.prefab.nodes[j].parent == Some(cur as u16) && self.prefab.nodes[j].name.as_str() == part)?;
        }
        Some(cur)
    }

    pub fn to_value(&self, res: &dyn SceneResources) -> Value {
        let mut nodes = Vec::with_capacity(self.prefab.nodes.len());
        let mut used: Vec<MeshHandle> = Vec::new();
        for (i, n) in self.prefab.nodes.iter().enumerate() {
            let mut f: Vec<(&str, Value)> = vec![("name", Value::str(n.name.as_str()))];
            if let Some(p) = n.parent {
                let path = self.path_of(p as usize);
                // Paths must resolve uniquely; otherwise write the index.
                if self.resolve(i, &path) == Some(p as usize) {
                    if path != "." {
                        f.push(("parent", Value::Str(path)));
                    }
                } else {
                    f.push(("parent", Value::num(p)));
                }
            }
            f.push(("kind", kind_to_value(&n.kind, res)));
            if let NodeKind::MeshInstance { mesh, .. } = n.kind {
                if !used.contains(&mesh) {
                    used.push(mesh);
                }
            }
            let t = &n.local;
            if t.pos != Vec3::ZERO {
                f.push(("pos", v3(t.pos)));
            }
            if t.rot != Quat::IDENTITY {
                f.push(("rot", Value::tup(&[t.rot.x, t.rot.y, t.rot.z, t.rot.w])));
            }
            if t.scale != Vec3::ONE {
                f.push(("scale", v3(t.scale)));
            }
            if !n.visible {
                f.push(("visible", Value::Bool(false)));
            }
            if let Some(d) = self.data(i) {
                f.push(("data", d.clone()));
            }
            nodes.push(Value::Struct(None, f.into_iter().map(|(k, v)| (k.to_string(), v)).collect()));
        }
        let mut resources = Vec::new();
        for h in used {
            if let (Some(name), Some(desc)) = (res.mesh_name(h), res.mesh_desc(h)) {
                resources.push((name, desc));
            }
        }
        let mut top = vec![("name", Value::str(&self.name))];
        if !resources.is_empty() {
            top.push(("resources", Value::Map(resources)));
        }
        top.push(("nodes", Value::List(nodes)));
        Value::st("Scene", top)
    }

    pub fn to_ron(&self, res: &dyn SceneResources) -> String {
        to_ron(&self.to_value(res))
    }

    pub fn from_value(v: &Value, res: &mut dyn SceneResources) -> Result<SceneDoc, String> {
        if v.name() != Some("Scene") {
            return Err("expected Scene(..) at the top level".into());
        }
        let resources = v.get("resources");
        let list = v.get("nodes").ok_or("Scene needs nodes: [..]")?.items();
        if list.is_empty() {
            return Err("scene has no nodes".into());
        }
        if list.len() > u16::MAX as usize {
            return Err("too many nodes".into());
        }
        let mut doc = SceneDoc { name: v.get("name").and_then(|n| n.as_str()).unwrap_or("scene").to_string(), ..Default::default() };
        for (i, n) in list.iter().enumerate() {
            let label = n.get("name").and_then(|s| s.as_str()).unwrap_or("");
            let ctx = |e: String| format!("node {i} '{label}': {e}");
            let parent = if i == 0 {
                if n.get("parent").is_some() {
                    return Err(ctx("the first node is the root and has no parent".into()));
                }
                None
            } else {
                let p = match n.get("parent") {
                    None => 0,
                    Some(Value::Num(x)) => {
                        let x = *x as usize;
                        if x >= i {
                            return Err(ctx("parent index must refer to an earlier node".into()));
                        }
                        x
                    }
                    Some(Value::Str(path)) => doc.resolve(i, path).ok_or_else(|| ctx(format!("parent '{path}' not found (parents must come first)")))?,
                    Some(_) => return Err(ctx("parent must be a path or an index".into())),
                };
                Some(p as u16)
            };
            let kind = kind_from_value(n.get("kind").unwrap_or(&Value::ident("Node3D")), res, resources).map_err(ctx)?;
            let rot = match n.get("rot") {
                Some(r) => r.floats::<4>().map(|q| Quat::new(q[0], q[1], q[2], q[3])).ok_or_else(|| ctx("rot must be (x, y, z, w)".into()))?,
                None => Quat::IDENTITY,
            };
            let local = Transform {
                pos: read_v3(n.get("pos"), Vec3::ZERO).map_err(ctx)?,
                rot,
                scale: read_v3(n.get("scale"), Vec3::ONE).map_err(ctx)?,
            };
            let visible = n.get("visible").and_then(|b| b.as_bool()).unwrap_or(true);
            doc.prefab.nodes.push(PrefabNode { name: Name::new(label), parent, local, kind, visible });
            if let Some(d) = n.get("data") {
                doc.data.push((i, d.clone()));
            }
        }
        Ok(doc)
    }

    pub fn parse(src: &str, res: &mut dyn SceneResources) -> Result<SceneDoc, String> {
        let v = parse_ron(src).map_err(|e| format!("scene {e}"))?;
        Self::from_value(&v, res)
    }

    pub fn load(path: &str, res: &mut dyn SceneResources) -> Result<SceneDoc, String> {
        let src = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
        Self::parse(&src, res).map_err(|e| format!("{path}: {e}"))
    }

    /// Instance into `tree` under `parent`. Returns node ids in file order.
    pub fn instantiate(&self, tree: &mut SceneTree, parent: NodeId) -> Option<Vec<NodeId>> {
        tree.instantiate(&self.prefab, parent, None)?;
        Some(tree.scratch.clone())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_render::MeshStore;

    /// Minimal resources for tests: names → handle indices.
    struct Names(Vec<String>, Vec<String>);
    impl SceneResources for Names {
        fn mesh(&mut self, name: &str, _desc: Option<&Value>) -> Result<MeshHandle, String> {
            if let Some(i) = self.0.iter().position(|n| n == name) {
                return Ok(MeshHandle(i as u32));
            }
            self.0.push(name.into());
            Ok(MeshHandle(self.0.len() as u32 - 1))
        }
        fn mesh_name(&self, h: MeshHandle) -> Option<String> {
            self.0.get(h.0 as usize).cloned()
        }
        fn mesh_desc(&self, _h: MeshHandle) -> Option<Value> {
            None
        }
        fn custom_id(&mut self, name: &str) -> u32 {
            if let Some(i) = self.1.iter().position(|n| n == name) {
                return i as u32;
            }
            self.1.push(name.into());
            self.1.len() as u32 - 1
        }
        fn custom_name(&self, id: u32) -> Option<String> {
            self.1.get(id as usize).cloned()
        }
    }

    const SRC: &str = r##"
    Scene(
        name: "Yard",
        nodes: [
            (name: "Yard", kind: Node3D),
            (name: "Props", kind: Node3D, pos: (1, 0, 0)),
            (name: "Crate", parent: "Props", pos: (2, 0.5, 0), kind: MeshInstance(mesh: "crate", shading: Vertex)),
            (name: "Cam", kind: Camera(fov: 1.2, near: 0.1, far: 50, current: true), rot: (0, 0.7071068, 0, 0.7071068)),
            (name: "Grid", kind: Custom("GridMap"), data: GridMap(cell: 2, rows: ["#.#", "#P#"])),
            (name: "Hidden", parent: 1, kind: Area(half: (1, 2, 3), mask: 4), visible: false),
        ],
    )"##;

    #[test]
    fn parse_instance_and_round_trip() {
        let mut res = Names(Vec::new(), Vec::new());
        let doc = SceneDoc::parse(SRC, &mut res).unwrap();
        assert_eq!(doc.prefab.len(), 6);
        assert_eq!(doc.prefab.nodes[2].parent, Some(1));
        assert_eq!(doc.prefab.nodes[5].parent, Some(1));
        let rows = doc.data_by_name("Grid").unwrap().get("rows").unwrap();
        assert_eq!(rows.items()[1].as_str(), Some("#P#"));

        let mut tree = SceneTree::new(64);
        let root = tree.root();
        let ids = doc.instantiate(&mut tree, root).unwrap();
        tree.update_transforms();
        let c = tree.find_path("Yard/Props/Crate").unwrap();
        assert_eq!(c, ids[2]);
        let p = tree.global(c).unwrap().transform_point(Vec3::ZERO);
        assert!((p - Vec3::new(3.0, 0.5, 0.0)).length() < 1e-5);
        assert!(!tree.get(ids[5]).unwrap().visible);
        assert!(matches!(tree.get(ids[1 + 2]).unwrap().kind, NodeKind::Camera { current: true, .. }));

        // Save → parse → same nodes (capture order is depth-first, so
        // compare by name) and same data.
        let mut again = SceneDoc::capture(&mut tree, ids[0], "Yard");
        let gi = again.node_index("Grid").unwrap();
        again.data = vec![(gi, doc.data_by_name("Grid").unwrap().clone())];
        let text = again.to_ron(&res);
        let back = SceneDoc::parse(&text, &mut res).unwrap();
        assert_eq!(back.prefab.len(), doc.prefab.len());
        let pname = |d: &SceneDoc, n: &PrefabNode| n.parent.map(|p| d.prefab.nodes[p as usize].name);
        for b in &doc.prefab.nodes {
            let a = &back.prefab.nodes[back.node_index(b.name.as_str()).unwrap()];
            assert_eq!(pname(&back, a), pname(&doc, b));
            assert_eq!(a.kind, b.kind);
            assert_eq!(a.visible, b.visible);
            assert_eq!(a.local.pos, b.local.pos);
            assert_eq!(a.local.rot, b.local.rot);
        }
        assert_eq!(back.data_by_name("Grid"), doc.data_by_name("Grid"));
        assert!(text.contains("parent: \"Props\""), "{text}");
    }

    #[test]
    fn helpful_errors() {
        let mut res = Names(Vec::new(), Vec::new());
        let e = SceneDoc::parse("Scene(nodes: [(name: \"a\"), (name: \"b\", parent: \"nope\")])", &mut res).unwrap_err();
        assert!(e.contains("node 1 'b'") && e.contains("nope"), "{e}");
        let e = SceneDoc::parse("Scene(nodes: [(name: \"a\", kind: Wat)])", &mut res).unwrap_err();
        assert!(e.contains("unknown node kind"), "{e}");
        let e = SceneDoc::parse("Scene(nodes: [(name: \"a\", pos: (1, 2))])", &mut res).unwrap_err();
        assert!(e.contains("(x, y, z)"), "{e}");
        assert!(SceneDoc::parse("Scene(nodes: [", &mut res).unwrap_err().contains("scene 1:"));
        let _ = MeshStore::new();
    }
}
