//! The scene being edited: its node tree, mesh resources, per-node data
//! (scripts and other game data), selection, undo/redo, and save/load.
//!
//! Every change goes through `begin_change(key)`: the first change with a
//! new key records an undo step, later changes with the same key (one slider
//! drag, one typed number) join it. The UI calls `end_change` once the mouse
//! is released, so the next edit starts a new step.

use crate::nodes::{self, NewNode, Primitive};
use rail_assets::Value;
use rail_math::{Mat4, Quat, Vec3};
use rail_render::{MeshHandle, MeshStore};
use rail_scene::{MeshLibrary, Name, NodeId, NodeKind, Prefab, SceneDoc, SceneResources, SceneTree, Transform};
use std::path::{Path, PathBuf};

const CAPACITY: usize = 4096;
const UNDO_LIMIT: usize = 300;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SceneTemplate {
    ThreeD,
    TwoD,
}

#[derive(Clone, Debug)]
struct Snapshot {
    prefab: Prefab,
    data: Vec<(usize, Value)>,
    selected: Option<usize>,
    /// What the change that followed this state did ("Move Cube", ...).
    label: String,
}

pub struct EditScene {
    /// Scene file, once saved or opened.
    pub path: Option<PathBuf>,
    /// Project folder: relative paths in the scene resolve against it.
    pub base: PathBuf,
    pub name: String,
    pub tree: SceneTree,
    /// The scene's own root node (the tree's root sits above it).
    pub root: NodeId,
    pub meshes: MeshStore,
    pub lib: MeshLibrary,
    data: Vec<(NodeId, Value)>,
    pub selected: Option<NodeId>,
    /// Other selected nodes (Ctrl+click), besides `selected`.
    pub multi: Vec<NodeId>,
    /// Label for the next undo step (see [`EditScene::label_next`]).
    next_label: Option<String>,
    undo: Vec<Snapshot>,
    redo: Vec<Snapshot>,
    open_change: Option<u64>,
    /// Changed since the last save.
    pub dirty: bool,
    /// Bumped on every change (and undo/redo), so views know to refresh.
    pub revision: u64,
    next_key: u64,
}

fn rel_path(base: &Path, p: &Path) -> String {
    p.strip_prefix(base).unwrap_or(p).to_string_lossy().replace('\\', "/")
}

/// Rotation from orthonormal axes (columns), used when re-parenting.
pub(crate) fn quat_from_axes(x: Vec3, y: Vec3, z: Vec3) -> Quat {
    let (m00, m11, m22) = (x.x, y.y, z.z);
    let tr = m00 + m11 + m22;
    let q = if tr > 0.0 {
        let s = (tr + 1.0).sqrt() * 2.0;
        Quat::new((y.z - z.y) / s, (z.x - x.z) / s, (x.y - y.x) / s, 0.25 * s)
    } else if m00 > m11 && m00 > m22 {
        let s = (1.0 + m00 - m11 - m22).sqrt() * 2.0;
        Quat::new(0.25 * s, (y.x + x.y) / s, (z.x + x.z) / s, (y.z - z.y) / s)
    } else if m11 > m22 {
        let s = (1.0 + m11 - m00 - m22).sqrt() * 2.0;
        Quat::new((y.x + x.y) / s, 0.25 * s, (z.y + y.z) / s, (z.x - x.z) / s)
    } else {
        let s = (1.0 + m22 - m00 - m11).sqrt() * 2.0;
        Quat::new((z.x + x.z) / s, (z.y + y.z) / s, 0.25 * s, (x.y - y.x) / s)
    };
    q.normalize()
}

impl EditScene {
    /// A new, unsaved scene with just a root node.
    pub fn new(template: SceneTemplate, base: impl AsRef<Path>) -> EditScene {
        let mut tree = SceneTree::new(CAPACITY);
        let top = tree.root();
        let (kind, name) = match template {
            SceneTemplate::ThreeD => (NodeKind::Node3D, "Main"),
            SceneTemplate::TwoD => (NodeKind::Node2D, "Main"),
        };
        let root = tree.add(top, name, kind, Transform::IDENTITY).expect("empty tree has room");
        tree.update_transforms();
        EditScene {
            path: None,
            base: base.as_ref().to_path_buf(),
            name: name.to_string(),
            tree,
            root,
            meshes: MeshStore::new(),
            lib: MeshLibrary::new(base.as_ref()),
            data: Vec::new(),
            selected: None,
            multi: Vec::new(),
            next_label: None,
            undo: Vec::new(),
            redo: Vec::new(),
            open_change: None,
            dirty: false,
            revision: 1,
            next_key: 1 << 40,
        }
    }

    /// Open a scene file (`base` = project folder).
    pub fn open(path: impl AsRef<Path>, base: impl AsRef<Path>) -> Result<EditScene, String> {
        let mut s = EditScene::new(SceneTemplate::ThreeD, &base);
        let doc = SceneDoc::load(&path.as_ref().to_string_lossy(), &mut s.lib.bind(&mut s.meshes))?;
        s.name = doc.name.clone();
        s.restore(&Snapshot { prefab: doc.prefab, data: doc.data, selected: None, label: String::new() });
        s.path = Some(path.as_ref().to_path_buf());
        s.dirty = false;
        Ok(s)
    }

    /// The scene as a document (what gets saved).
    pub fn to_doc(&mut self) -> SceneDoc {
        let s = self.snapshot();
        SceneDoc { name: self.name.clone(), prefab: s.prefab, data: s.data }
    }

    /// Scene file text.
    pub fn to_ron(&mut self) -> String {
        let doc = self.to_doc();
        let b = self.lib.bind(&mut self.meshes);
        doc.to_ron(&b)
    }

    /// Save to `path` (and remember it as the scene's file).
    pub fn save_as(&mut self, path: impl AsRef<Path>) -> Result<(), String> {
        let path = path.as_ref();
        if let Some(dir) = path.parent() {
            if !dir.as_os_str().is_empty() {
                std::fs::create_dir_all(dir).map_err(|e| format!("{}: {e}", dir.display()))?;
            }
        }
        let text = self.to_ron();
        std::fs::write(path, text).map_err(|e| format!("{}: {e}", path.display()))?;
        self.path = Some(path.to_path_buf());
        self.dirty = false;
        Ok(())
    }

    /// Save to the scene's own file. Errors if it was never saved.
    pub fn save(&mut self) -> Result<PathBuf, String> {
        let p = self.path.clone().ok_or("this scene has no file yet: use Save Scene As")?;
        self.save_as(&p)?;
        Ok(p)
    }

    /// File name for window titles: "main.rscn" or "(unsaved)".
    pub fn title(&self) -> String {
        let n = self.path.as_ref().and_then(|p| p.file_name()).map(|f| f.to_string_lossy().into_owned()).unwrap_or_else(|| "(unsaved)".into());
        if self.dirty {
            format!("{n} *")
        } else {
            n
        }
    }

    /// Path of the scene file relative to the project folder.
    pub fn rel_path(&self) -> Option<String> {
        self.path.as_ref().map(|p| rel_path(&self.base, p))
    }

    // ------------------------------------------------------------ snapshots

    fn snapshot(&mut self) -> Snapshot {
        let (prefab, ids) = Prefab::from_subtree_with_ids(&mut self.tree, self.root);
        let data = self.data.iter().filter_map(|(n, v)| ids.iter().position(|i| i == n).map(|i| (i, v.clone()))).collect();
        let selected = self.selected.and_then(|s| ids.iter().position(|i| *i == s));
        Snapshot { prefab, data, selected, label: String::new() }
    }

    fn restore(&mut self, s: &Snapshot) {
        let mut tree = SceneTree::new(CAPACITY);
        let top = tree.root();
        let doc = SceneDoc { name: self.name.clone(), prefab: s.prefab.clone(), data: Vec::new() };
        let ids = doc.instantiate(&mut tree, top).unwrap_or_default();
        tree.update_transforms();
        self.tree = tree;
        self.root = ids.first().copied().unwrap_or(top);
        self.data = s.data.iter().filter_map(|(i, v)| ids.get(*i).map(|n| (*n, v.clone()))).collect();
        self.selected = s.selected.and_then(|i| ids.get(i).copied());
        self.multi.clear();
        self.revision += 1;
    }

    // ------------------------------------------------------------ undo

    /// Start (or continue) a change. The first call with a new `key` records
    /// an undo step; repeated calls with the same key (one drag) join it.
    pub fn begin_change(&mut self, key: u64) {
        if self.open_change != Some(key) {
            let mut s = self.snapshot();
            s.label = self.next_label.take().unwrap_or_else(|| "Edit".into());
            self.undo.push(s);
            if self.undo.len() > UNDO_LIMIT {
                self.undo.remove(0);
            }
            self.redo.clear();
            self.open_change = Some(key);
        }
        self.dirty = true;
        self.revision += 1;
    }

    /// The current change is finished (mouse released, field left).
    pub fn end_change(&mut self) {
        self.open_change = None;
    }

    /// A key no other change uses (for one-shot actions like Add or Delete).
    pub fn fresh_key(&mut self) -> u64 {
        self.next_key += 1;
        self.next_key
    }

    fn one_shot(&mut self) {
        let k = self.fresh_key();
        self.begin_change(k);
        self.end_change();
    }

    pub fn can_undo(&self) -> bool {
        !self.undo.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.redo.is_empty()
    }

    pub fn undo(&mut self) -> bool {
        self.open_change = None;
        let Some(s) = self.undo.pop() else { return false };
        let mut now = self.snapshot();
        now.label = s.label.clone();
        self.redo.push(now);
        self.restore(&s);
        self.dirty = true;
        true
    }

    pub fn redo(&mut self) -> bool {
        self.open_change = None;
        let Some(s) = self.redo.pop() else { return false };
        let mut now = self.snapshot();
        now.label = s.label.clone();
        self.undo.push(now);
        self.restore(&s);
        self.dirty = true;
        true
    }

    /// Name the next undo step ("Move Cube"); unnamed steps are "Edit".
    pub fn label_next(&mut self, label: impl Into<String>) {
        if self.open_change.is_none() {
            self.next_label = Some(label.into());
        }
    }

    /// Undo steps, oldest first, and redo steps, next first.
    pub fn history(&self) -> (Vec<&str>, Vec<&str>) {
        (self.undo.iter().map(|s| s.label.as_str()).collect(), self.redo.iter().rev().map(|s| s.label.as_str()).collect())
    }

    /// Undo or redo until exactly `done` steps of the history are applied.
    pub fn jump_to_history(&mut self, done: usize) {
        while self.undo.len() > done {
            if !self.undo() {
                break;
            }
        }
        while self.undo.len() < done {
            if !self.redo() {
                break;
            }
        }
    }

    // ------------------------------------------------------------ selection

    /// All selected nodes: the main one first, then the Ctrl+clicked ones.
    pub fn selection(&self) -> Vec<NodeId> {
        let mut v: Vec<NodeId> = self.selected.into_iter().collect();
        for n in &self.multi {
            if !v.contains(n) && self.contains(*n) {
                v.push(*n);
            }
        }
        v
    }

    /// Select only `id` (or nothing).
    pub fn select_only(&mut self, id: Option<NodeId>) {
        self.selected = id;
        self.multi.clear();
    }

    /// Ctrl+click: add `id` to the selection, or take it out.
    pub fn toggle_select(&mut self, id: NodeId) {
        if self.selected == Some(id) {
            self.selected = self.multi.pop();
        } else if let Some(i) = self.multi.iter().position(|n| *n == id) {
            self.multi.remove(i);
        } else {
            if let Some(cur) = self.selected {
                self.multi.push(cur);
            }
            self.selected = Some(id);
        }
    }

    pub fn is_selected(&self, id: NodeId) -> bool {
        self.selected == Some(id) || self.multi.contains(&id)
    }

    // ------------------------------------------------------------ reading

    pub fn contains(&self, id: NodeId) -> bool {
        self.tree.contains(id)
    }

    pub fn name_of(&self, id: NodeId) -> &str {
        self.tree.get(id).map(|n| n.name.as_str()).unwrap_or("")
    }

    pub fn kind_of(&self, id: NodeId) -> Option<NodeKind> {
        self.tree.get(id).map(|n| n.kind)
    }

    pub fn children(&self, id: NodeId) -> Vec<NodeId> {
        self.tree.children(id).collect()
    }

    pub fn parent_of(&self, id: NodeId) -> Option<NodeId> {
        if id == self.root {
            return None;
        }
        self.tree.get(id).and_then(|n| n.parent())
    }

    /// `id` and everything below it, parents first.
    pub fn subtree(&self, id: NodeId) -> Vec<NodeId> {
        let mut out = vec![id];
        let mut i = 0;
        while i < out.len() {
            out.extend(self.tree.children(out[i]));
            i += 1;
        }
        out
    }

    /// Is `a` an ancestor of `b`?
    pub fn is_ancestor(&self, a: NodeId, b: NodeId) -> bool {
        let mut cur = self.tree.get(b).and_then(|n| n.parent());
        while let Some(c) = cur {
            if c == a {
                return true;
            }
            cur = self.tree.get(c).and_then(|n| n.parent());
        }
        false
    }

    /// Godot type name of a node ("MeshInstance3D", "Camera3D", ...).
    pub fn type_name(&mut self, id: NodeId) -> String {
        let Some(kind) = self.kind_of(id) else { return String::new() };
        let custom = match kind {
            NodeKind::Custom(c) => self.lib.bind(&mut self.meshes).custom_name(c),
            _ => None,
        };
        nodes::type_name(&kind, custom.as_deref())
    }

    pub fn data(&self, id: NodeId) -> Option<&Value> {
        self.data.iter().find(|(n, _)| *n == id).map(|(_, v)| v)
    }

    /// Script file attached to a node (`Script(file: "...")` in its data).
    pub fn script_of(&self, id: NodeId) -> Option<String> {
        let d = self.data(id)?;
        if d.name() != Some("Script") {
            return None;
        }
        d.get("file").and_then(|f| f.as_str()).map(|s| s.to_string()).or_else(|| d.get("plugin").and_then(|f| f.as_str()).map(|s| format!("plugin: {s}")))
    }

    /// Built-in mesh shown by a MeshInstance3D, if it is one of ours.
    pub fn primitive_of(&self, id: NodeId) -> Option<Primitive> {
        match self.kind_of(id)? {
            NodeKind::MeshInstance { mesh, .. } => Primitive::from_resource_name(self.lib.name_of(mesh)?),
            _ => None,
        }
    }

    /// Name of the mesh resource a MeshInstance3D shows.
    pub fn mesh_name(&self, id: NodeId) -> Option<String> {
        match self.kind_of(id)? {
            NodeKind::MeshInstance { mesh, .. } => self.lib.name_of(mesh).map(|s| s.to_string()),
            _ => None,
        }
    }

    pub fn local(&self, id: NodeId) -> Transform {
        self.tree.local(id).unwrap_or_default()
    }

    pub fn global(&self, id: NodeId) -> Mat4 {
        self.tree.global(id).unwrap_or(Mat4::IDENTITY)
    }

    /// Number of nodes in the scene.
    pub fn node_count(&self) -> usize {
        self.subtree(self.root).len()
    }

    // ------------------------------------------------------------ editing

    /// `base`, or `base2`, `base3`, ... so siblings never share a name.
    pub fn unique_child_name(&self, parent: NodeId, base: &str, except: Option<NodeId>) -> String {
        let taken = |n: &str| self.tree.children(parent).any(|c| Some(c) != except && self.name_of(c) == n);
        let base: String = Name::new(base.trim()).as_str().to_string();
        let base = if base.is_empty() { "Node".to_string() } else { base };
        if !taken(&base) {
            return base;
        }
        let stem = base.trim_end_matches(|c: char| c.is_ascii_digit());
        let stem = if stem.is_empty() { base.as_str() } else { stem };
        (2..).map(|i| format!("{stem}{i}")).find(|n| !taken(n)).expect("unbounded")
    }

    fn mesh_handle(&mut self, p: Primitive) -> Result<MeshHandle, String> {
        let desc = p.desc();
        self.lib.bind(&mut self.meshes).mesh(p.resource_name(), Some(&desc))
    }

    fn has_current_camera(&self) -> bool {
        self.subtree(self.root).into_iter().any(|n| matches!(self.kind_of(n), Some(NodeKind::Camera { current: true, .. })))
    }

    /// Add a new node under `parent` and select it.
    pub fn add_node(&mut self, parent: NodeId, what: NewNode) -> Result<NodeId, String> {
        let parent = if self.contains(parent) { parent } else { self.root };
        let mut kind = nodes::initial_kind(what);
        if let (NodeKind::MeshInstance { mesh, .. }, NewNode::MeshInstance3D(p)) = (&mut kind, what) {
            *mesh = self.mesh_handle(p)?;
        }
        if let NodeKind::Camera { current, .. } = &mut kind {
            *current = !self.has_current_camera();
        }
        // Friendly starting places: a camera that sees the origin, a light
        // that shines down at an angle. Everything else starts at the parent.
        let local = match what {
            NewNode::Camera3D => Transform::new(Vec3::new(0.0, 1.5, 5.0), crate::euler::from_euler(Vec3::new(-0.25, 0.0, 0.0)), Vec3::ONE),
            NewNode::DirectionalLight3D => Transform::new(Vec3::new(0.0, 4.0, 0.0), crate::euler::from_euler(crate::euler::to_radians(Vec3::new(-50.0, 30.0, 0.0))), Vec3::ONE),
            NewNode::OmniLight3D => Transform::from_pos(Vec3::new(0.0, 2.0, 0.0)),
            // A sprite added to the top of a 2D scene starts in the middle of
            // the 1280×720 game area, where it shows in the game window.
            NewNode::Sprite2D if parent == self.root => Transform::from_pos(Vec3::new(640.0, 360.0, 0.0)),
            _ => Transform::IDENTITY,
        };
        let name = self.unique_child_name(parent, nodes::default_name(what), None);
        if self.tree.len() >= self.tree.capacity() {
            return Err("the scene is full".into());
        }
        self.one_shot();
        let id = self.tree.add(parent, &name, kind, local).ok_or("could not add the node")?;
        self.tree.update_transforms();
        self.selected = Some(id);
        Ok(id)
    }

    /// Delete a node and everything under it. The scene root stays.
    pub fn delete(&mut self, id: NodeId) -> bool {
        if id == self.root || !self.contains(id) {
            return false;
        }
        self.one_shot();
        let gone = self.subtree(id);
        self.tree.remove(id);
        self.data.retain(|(n, _)| !gone.contains(n));
        if self.selected.is_some_and(|s| gone.contains(&s)) {
            self.selected = None;
        }
        self.multi.retain(|n| !gone.contains(n));
        self.tree.update_transforms();
        true
    }

    /// Copy a node (with its children and data) next to it; selects the copy.
    pub fn duplicate(&mut self, id: NodeId) -> Option<NodeId> {
        if id == self.root || !self.contains(id) {
            return None;
        }
        let parent = self.parent_of(id)?;
        let (prefab, ids) = Prefab::from_subtree_with_ids(&mut self.tree, id);
        if self.tree.capacity() - self.tree.len() < prefab.len() {
            return None;
        }
        self.one_shot();
        let doc = SceneDoc { name: String::new(), prefab, data: Vec::new() };
        let new_ids = doc.instantiate(&mut self.tree, parent)?;
        let copy = *new_ids.first()?;
        let name = self.unique_child_name(parent, self.name_of(id).to_string().as_str(), Some(copy));
        if let Some(n) = self.tree.get_mut(copy) {
            n.name = Name::new(&name);
        }
        for (old, new) in ids.iter().zip(new_ids.iter()) {
            if let Some(v) = self.data(*old).cloned() {
                self.data.push((*new, v));
            }
        }
        self.tree.update_transforms();
        self.selected = Some(copy);
        Some(copy)
    }

    /// Rename (made unique among siblings). Returns the name actually used.
    pub fn rename(&mut self, id: NodeId, new_name: &str) -> Option<String> {
        if !self.contains(id) || new_name.trim().is_empty() {
            return None;
        }
        let name = match self.parent_of(id) {
            Some(p) => self.unique_child_name(p, new_name, Some(id)),
            None => Name::new(new_name.trim()).as_str().to_string(),
        };
        if name == self.name_of(id) {
            return Some(name);
        }
        self.one_shot();
        if let Some(n) = self.tree.get_mut(id) {
            n.name = Name::new(&name);
        }
        if id == self.root {
            self.name = name.clone();
        }
        Some(name)
    }

    pub fn can_reparent(&self, id: NodeId, parent: NodeId) -> bool {
        id != self.root && id != parent && self.contains(id) && self.contains(parent) && !self.is_ancestor(id, parent) && self.parent_of(id) != Some(parent) && (parent == self.root || self.is_ancestor(self.root, parent))
    }

    /// Move `id` under `parent`, keeping where it is in the world.
    pub fn reparent(&mut self, id: NodeId, parent: NodeId) -> bool {
        if !self.can_reparent(id, parent) {
            return false;
        }
        let world = self.global(id);
        let pinv = self.global(parent).inverse();
        self.one_shot();
        if !self.tree.reparent(id, parent) {
            self.undo.pop();
            return false;
        }
        let m = pinv * world;
        let ax = |i: usize| {
            let mut v = Vec3::ZERO;
            v.set(i, 1.0);
            m.transform_vector(v)
        };
        let scale = Vec3::new(ax(0).length(), ax(1).length(), ax(2).length());
        let t = Transform {
            pos: m.transform_point(Vec3::ZERO),
            rot: quat_from_axes(ax(0) * (1.0 / scale.x.max(1e-6)), ax(1) * (1.0 / scale.y.max(1e-6)), ax(2) * (1.0 / scale.z.max(1e-6))),
            scale,
        };
        let name = self.unique_child_name(parent, self.name_of(id).to_string().as_str(), Some(id));
        if let Some(n) = self.tree.get_mut(id) {
            n.name = Name::new(&name);
        }
        self.tree.set_local(id, t);
        self.tree.update_transforms();
        true
    }

    /// Set a node's position / rotation / scale. `key` groups one drag.
    pub fn set_local(&mut self, id: NodeId, t: Transform, key: u64) {
        if !self.contains(id) || self.tree.local(id) == Some(t) {
            return;
        }
        self.begin_change(key);
        self.tree.set_local(id, t);
        self.tree.update_transforms();
    }

    /// Replace a node's properties (camera fov, light color, mesh tint, ...).
    pub fn set_kind(&mut self, id: NodeId, kind: NodeKind, key: u64) {
        if self.kind_of(id).is_none_or(|k| k == kind) {
            return;
        }
        self.begin_change(key);
        if let Some(n) = self.tree.get_mut(id) {
            n.kind = kind;
        }
        // Only one camera is the current one.
        if let NodeKind::Camera { current: true, .. } = kind {
            for other in self.subtree(self.root) {
                if other == id {
                    continue;
                }
                if let Some(n) = self.tree.get_mut(other) {
                    if let NodeKind::Camera { current, .. } = &mut n.kind {
                        *current = false;
                    }
                }
            }
        }
    }

    pub fn set_visible(&mut self, id: NodeId, v: bool, key: u64) {
        if self.tree.get(id).is_none_or(|n| n.visible == v) {
            return;
        }
        self.begin_change(key);
        self.tree.set_visible(id, v);
        self.tree.update_transforms();
    }

    /// Show a built-in mesh on a MeshInstance3D.
    pub fn set_primitive(&mut self, id: NodeId, p: Primitive, key: u64) -> Result<(), String> {
        let Some(NodeKind::MeshInstance { tint, shading, .. }) = self.kind_of(id) else { return Err("not a MeshInstance3D".into()) };
        let mesh = self.mesh_handle(p)?;
        self.set_kind(id, NodeKind::MeshInstance { mesh, tint, shading }, key);
        Ok(())
    }

    /// Set (or clear) a node's game data.
    pub fn set_data(&mut self, id: NodeId, v: Option<Value>, key: u64) {
        if !self.contains(id) || self.data(id) == v.as_ref() {
            return;
        }
        self.begin_change(key);
        self.data.retain(|(n, _)| *n != id);
        if let Some(v) = v {
            self.data.push((id, v));
        }
    }

    /// Attach a script file (path relative to the project) or detach (None).
    /// Groups stay; exported values are kept when the same file is attached.
    pub fn set_script(&mut self, id: NodeId, file: Option<&str>) {
        let k = self.fresh_key();
        let mut fields = self.script_fields(id);
        let same = fields.iter().any(|(n, v)| n == "file" && v.as_str() == file);
        fields.retain(|(n, _)| !matches!(n.as_str(), "file" | "plugin" | "source") && (same || n != "exports"));
        if let Some(f) = file {
            fields.insert(0, ("file".into(), Value::str(f)));
        }
        self.label_next(if file.is_some() { "Attach Script" } else { "Detach Script" });
        self.write_script_fields(id, fields, k);
        self.end_change();
    }

    /// Fields of the node's `Script(..)` data (empty when it has none).
    fn script_fields(&self, id: NodeId) -> Vec<(String, Value)> {
        match self.data(id) {
            Some(Value::Struct(Some(n), f)) if n == "Script" => f.clone(),
            _ => Vec::new(),
        }
    }

    fn write_script_fields(&mut self, id: NodeId, mut fields: Vec<(String, Value)>, key: u64) {
        fields.retain(|(n, v)| !(matches!(n.as_str(), "exports" | "groups") && is_empty_value(v)));
        let v = (!fields.is_empty()).then(|| Value::Struct(Some("Script".into()), fields));
        self.set_data(id, v, key);
    }

    /// Groups the node belongs to (Node tab), stored in its `Script(groups: [..])`.
    pub fn groups_of(&self, id: NodeId) -> Vec<String> {
        match self.data(id).filter(|d| d.name() == Some("Script")).and_then(|d| d.get("groups")) {
            Some(Value::List(items)) => items.iter().filter_map(|v| v.as_str().map(str::to_string)).collect(),
            _ => Vec::new(),
        }
    }

    pub fn set_groups(&mut self, id: NodeId, groups: &[String], key: u64) {
        let mut clean: Vec<String> = Vec::new();
        for g in groups {
            let g = g.trim();
            if !g.is_empty() && !clean.iter().any(|c| c == g) {
                clean.push(g.to_string());
            }
        }
        let mut fields = self.script_fields(id);
        fields.retain(|(n, _)| n != "groups");
        fields.push(("groups".into(), Value::List(clean.iter().map(|g| Value::str(g)).collect())));
        self.write_script_fields(id, fields, key);
    }

    /// Values of the script's `@export` variables that were changed in the
    /// Inspector (stored in the scene as `Script(exports: (speed: 2.0))`).
    pub fn exports_of(&self, id: NodeId) -> Vec<(String, Value)> {
        match self.data(id).filter(|d| d.name() == Some("Script")).and_then(|d| d.get("exports")) {
            Some(Value::Struct(_, f)) | Some(Value::Map(f)) => f.clone(),
            _ => Vec::new(),
        }
    }

    /// Set one exported value (`None` goes back to the script's default).
    pub fn set_export(&mut self, id: NodeId, name: &str, v: Option<Value>, key: u64) {
        let mut ex = self.exports_of(id);
        ex.retain(|(n, _)| n != name);
        if let Some(v) = v {
            ex.push((name.to_string(), v));
        }
        let mut fields = self.script_fields(id);
        fields.retain(|(n, _)| n != "exports");
        fields.push(("exports".into(), Value::Struct(None, ex)));
        self.write_script_fields(id, fields, key);
    }
}

fn is_empty_value(v: &Value) -> bool {
    match v {
        Value::List(l) => l.is_empty(),
        Value::Struct(_, f) | Value::Map(f) => f.is_empty(),
        Value::Unit => true,
        _ => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn tmp(name: &str) -> PathBuf {
        let d = std::env::temp_dir().join(format!("rail-model-{}-{name}", std::process::id()));
        let _ = std::fs::remove_dir_all(&d);
        std::fs::create_dir_all(&d).unwrap();
        d
    }

    #[test]
    fn acceptance_scene_builds_saves_and_reopens() {
        let dir = tmp("accept");
        let mut s = EditScene::new(SceneTemplate::ThreeD, &dir);
        let root = s.root;
        let cube = s.add_node(root, NewNode::MeshInstance3D(Primitive::Box)).unwrap();
        let cam = s.add_node(root, NewNode::Camera3D).unwrap();
        let sun = s.add_node(root, NewNode::DirectionalLight3D).unwrap();
        assert_eq!(s.name_of(cube), "Cube");
        assert_eq!(s.type_name(cube), "MeshInstance3D");
        assert_eq!(s.type_name(cam), "Camera3D");
        assert_eq!(s.type_name(sun), "DirectionalLight3D");
        assert!(matches!(s.kind_of(cam), Some(NodeKind::Camera { current: true, .. })));
        assert_eq!(s.selected, Some(sun));

        // Move the cube and color it red (two separate undo steps).
        let mut t = s.local(cube);
        t.pos = Vec3::new(1.0, 2.0, 3.0);
        s.set_local(cube, t, 1);
        s.end_change();
        if let Some(NodeKind::MeshInstance { mesh, shading, .. }) = s.kind_of(cube) {
            s.set_kind(cube, NodeKind::MeshInstance { mesh, tint: Vec3::new(1.0, 0.0, 0.0), shading }, 2);
        }
        s.end_change();
        s.set_script(cube, Some("scripts/rotate.rail"));
        assert_eq!(s.script_of(cube).as_deref(), Some("scripts/rotate.rail"));

        let file = dir.join("main.rscn");
        s.save_as(&file).unwrap();
        assert!(!s.dirty);
        assert_eq!(s.title(), "main.rscn");

        let mut r = EditScene::open(&file, &dir).unwrap();
        let root = r.root;
        let names: Vec<String> = r.children(root).iter().map(|c| r.name_of(*c).to_string()).collect();
        assert_eq!(names, ["Cube", "Camera3D", "DirectionalLight3D"]);
        let cube = r.children(root)[0];
        assert_eq!(r.local(cube).pos, Vec3::new(1.0, 2.0, 3.0));
        assert!(matches!(r.kind_of(cube), Some(NodeKind::MeshInstance { tint, .. }) if tint == Vec3::new(1.0, 0.0, 0.0)));
        assert_eq!(r.primitive_of(cube), Some(Primitive::Box));
        assert_eq!(r.script_of(cube).as_deref(), Some("scripts/rotate.rail"));
        assert_eq!(r.type_name(cube), "MeshInstance3D");
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.contains("BoxMesh"), "{text}");
    }

    #[test]
    fn undo_redo_groups_drags_and_restores_selection() {
        let dir = tmp("undo");
        let mut s = EditScene::new(SceneTemplate::ThreeD, &dir);
        let root = s.root;
        let cube = s.add_node(root, NewNode::MeshInstance3D(Primitive::Box)).unwrap();
        // One drag = many set_local calls with one key = one undo step.
        for i in 1..=10 {
            let mut t = s.local(cube);
            t.pos.x = i as f32;
            s.set_local(cube, t, 77);
        }
        s.end_change();
        assert_eq!(s.local(cube).pos.x, 10.0);
        assert!(s.undo());
        let cube = s.children(s.root)[0];
        assert_eq!(s.local(cube).pos.x, 0.0);
        assert_eq!(s.selected, Some(cube), "selection survives undo");
        assert!(s.redo());
        let cube = s.children(s.root)[0];
        assert_eq!(s.local(cube).pos.x, 10.0);
        // Undo the add itself.
        assert!(s.undo());
        assert!(s.undo());
        assert!(s.children(s.root).is_empty());
        assert!(!s.undo());
        assert!(s.redo());
        assert_eq!(s.children(s.root).len(), 1);
        // A new edit clears redo.
        let n = s.add_node(s.root, NewNode::Node3D).unwrap();
        assert!(!s.can_redo());
        assert_eq!(s.name_of(n), "Node3D");
    }

    #[test]
    fn duplicate_delete_rename_reparent() {
        let dir = tmp("ops");
        let mut s = EditScene::new(SceneTemplate::ThreeD, &dir);
        let root = s.root;
        let group = s.add_node(root, NewNode::Node3D).unwrap();
        let mut t = s.local(group);
        t.pos = Vec3::new(10.0, 0.0, 0.0);
        s.set_local(group, t, 5);
        s.end_change();
        let cube = s.add_node(root, NewNode::MeshInstance3D(Primitive::Box)).unwrap();
        s.set_script(cube, Some("scripts/a.rail"));

        // Duplicate keeps data and gets a unique name.
        let copy = s.duplicate(cube).unwrap();
        assert_eq!(s.name_of(copy), "Cube2");
        assert_eq!(s.script_of(copy).as_deref(), Some("scripts/a.rail"));
        assert_eq!(s.selected, Some(copy));

        // Rename to a taken name is made unique; root rename renames the scene.
        assert_eq!(s.rename(copy, "Cube").as_deref(), Some("Cube2"));
        assert_eq!(s.rename(copy, "Box").as_deref(), Some("Box"));
        assert_eq!(s.rename(root, "Level").as_deref(), Some("Level"));
        assert_eq!(s.name, "Level");

        // Reparent keeps the world position.
        let before = s.global(cube).transform_point(Vec3::ZERO);
        assert!(s.can_reparent(cube, group));
        assert!(s.reparent(cube, group));
        let after = s.global(cube).transform_point(Vec3::ZERO);
        assert!((before - after).length() < 1e-4);
        assert_eq!(s.local(cube).pos, Vec3::new(-10.0, 0.0, 0.0));
        assert!(!s.can_reparent(group, cube), "no cycles");
        assert!(!s.can_reparent(root, group), "root stays");

        // Delete removes the subtree and its data; root cannot be deleted.
        assert!(s.delete(group));
        assert!(!s.contains(cube));
        assert!(s.script_of(copy).is_some());
        assert!(!s.delete(root));
        assert_eq!(s.node_count(), 2);
    }

    #[test]
    fn primitives_lights_cameras() {
        let dir = tmp("kinds");
        let mut s = EditScene::new(SceneTemplate::ThreeD, &dir);
        let root = s.root;
        let m = s.add_node(root, NewNode::MeshInstance3D(Primitive::Sphere)).unwrap();
        assert_eq!(s.name_of(m), "Sphere");
        s.set_primitive(m, Primitive::Prism, 9).unwrap();
        s.end_change();
        assert_eq!(s.primitive_of(m), Some(Primitive::Prism));
        let omni = s.add_node(root, NewNode::OmniLight3D).unwrap();
        assert_eq!(s.type_name(omni), "OmniLight3D");
        let c1 = s.add_node(root, NewNode::Camera3D).unwrap();
        let c2 = s.add_node(root, NewNode::Camera3D).unwrap();
        assert!(matches!(s.kind_of(c2), Some(NodeKind::Camera { current: false, .. })), "second camera is not current");
        // Making c2 current clears c1.
        if let Some(NodeKind::Camera { fov, near, far, .. }) = s.kind_of(c2) {
            s.set_kind(c2, NodeKind::Camera { fov, near, far, current: true }, 10);
        }
        assert!(matches!(s.kind_of(c1), Some(NodeKind::Camera { current: false, .. })));
        // 2D scene template.
        let mut s2 = EditScene::new(SceneTemplate::TwoD, &dir);
        assert_eq!(s2.type_name(s2.root), "Node2D");
        let sp = s2.add_node(s2.root, NewNode::Sprite2D).unwrap();
        assert_eq!(s2.type_name(sp), "Sprite2D");
    }

    #[test]
    fn opens_existing_project_scenes() {
        // The sample walk scene uses resources, scripts and custom nodes.
        let base = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../samples/assets/walk");
        let mut s = EditScene::open(base.join("main.rscn"), &base).unwrap();
        assert!(s.node_count() > 10);
        let windmill = s.subtree(s.root).into_iter().find(|n| s.name_of(*n) == "Windmill").unwrap();
        assert_eq!(s.script_of(windmill).as_deref(), Some("scripts/windmill.rail"));
        let before = s.to_ron();
        // Saving without changes keeps the same content.
        let dir = tmp("walk");
        s.save_as(dir.join("copy.rscn")).unwrap();
        let mut again = EditScene::open(dir.join("copy.rscn"), &base).unwrap();
        assert_eq!(again.to_ron(), before);
    }

    #[test]
    fn multi_select_history_groups_and_exports() {
        let dir = tmp("multi");
        let mut s = EditScene::new(SceneTemplate::ThreeD, &dir);
        let root = s.root;
        let a = s.add_node(root, NewNode::MeshInstance3D(Primitive::Box)).unwrap();
        let b = s.add_node(root, NewNode::MeshInstance3D(Primitive::Sphere)).unwrap();
        s.select_only(Some(a));
        s.toggle_select(b);
        assert_eq!(s.selection(), vec![b, a]);
        s.toggle_select(a);
        assert_eq!(s.selection(), vec![b]);

        // One undo step can move several nodes; steps carry labels.
        let k = s.fresh_key();
        s.label_next("Move 2 nodes");
        for n in [a, b] {
            let t = Transform { pos: Vec3::new(3.0, 0.0, 0.0), ..s.local(n) };
            s.set_local(n, t, k);
        }
        s.end_change();
        let (undo, redo) = s.history();
        assert_eq!(undo.last().copied(), Some("Move 2 nodes"));
        assert!(redo.is_empty());
        let done = undo.len();
        s.jump_to_history(done - 1);
        assert_eq!(s.local(s.children(s.root)[0]).pos.x, 0.0);
        assert_eq!(s.history().1, vec!["Move 2 nodes"]);
        s.jump_to_history(done);
        assert_eq!(s.local(s.children(s.root)[0]).pos.x, 3.0);

        // Groups and exported values live in the node's Script data.
        let a = s.children(s.root)[0];
        let k = s.fresh_key();
        s.set_groups(a, &["red".into(), " red ".into(), "goal".into()], k);
        s.end_change();
        assert_eq!(s.groups_of(a), ["red", "goal"]);
        assert_eq!(s.script_of(a), None, "groups alone are not a script");
        s.set_script(a, Some("scripts/a.rail"));
        let k = s.fresh_key();
        s.set_export(a, "speed", Some(Value::Num(4.0)), k);
        s.end_change();
        assert_eq!(s.exports_of(a), vec![("speed".to_string(), Value::Num(4.0))]);
        assert_eq!(s.groups_of(a), ["red", "goal"], "attaching keeps groups");
        let path = dir.join("m.rscn");
        s.save_as(&path).unwrap();
        let again = EditScene::open(&path, &dir).unwrap();
        let a2 = again.children(again.root)[0];
        assert_eq!(again.exports_of(a2), vec![("speed".to_string(), Value::Num(4.0))]);
        assert_eq!(again.script_of(a2).as_deref(), Some("scripts/a.rail"));
        let mut s = again;
        s.set_script(a2, Some("scripts/b.rail"));
        assert!(s.exports_of(a2).is_empty(), "another script starts from its own defaults");
        s.set_script(a2, None);
        assert_eq!(s.groups_of(a2), ["red", "goal"]);
    }
}
