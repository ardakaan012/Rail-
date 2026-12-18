//! Scene tree: a Godot-style node hierarchy.
//!
//! - Nodes live in a fixed-capacity generational pool (`NodeId` is a handle;
//!   stale ids are rejected).
//! - Children are intrusive sibling links: no per-node allocation.
//! - Global transforms are recomputed in one pass in parent-first order;
//!   only nodes whose local transform changed (or whose parent changed) are
//!   recomputed. Effective visibility is inherited the same way.
//! - Built-in node kinds cover the engine's systems; `Custom(u32)` lets a
//!   game attach its own data (an index into its own tables).

use crate::signals::Signals;
use rail_core::{Handle, Pool};
use rail_math::{Mat4, Quat, Vec2, Vec3};
use rail_render::{MeshHandle, Shading};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct NodeId(pub Handle);

/// Local transform: translation, rotation, scale.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Transform {
    pub pos: Vec3,
    pub rot: Quat,
    pub scale: Vec3,
}

impl Default for Transform {
    fn default() -> Self {
        Self::IDENTITY
    }
}

impl Transform {
    pub const IDENTITY: Transform = Transform { pos: Vec3::ZERO, rot: Quat::IDENTITY, scale: Vec3::ONE };

    pub fn from_pos(pos: Vec3) -> Self {
        Self { pos, ..Self::IDENTITY }
    }

    pub fn new(pos: Vec3, rot: Quat, scale: Vec3) -> Self {
        Self { pos, rot, scale }
    }

    /// 2D transform on the XY plane: position, angle (radians, CCW), scale.
    pub fn from_2d(pos: Vec2, angle: f32, scale: Vec2) -> Self {
        Self {
            pos: Vec3::new(pos.x, pos.y, 0.0),
            rot: Quat::from_axis_angle(Vec3::Z, angle),
            scale: Vec3::new(scale.x, scale.y, 1.0),
        }
    }

    pub fn to_mat4(&self) -> Mat4 {
        Mat4::from_trs(self.pos, self.rot, self.scale)
    }
}

/// Fixed-size node name (no allocation). Longer names are truncated.
#[derive(Clone, Copy, PartialEq, Eq)]
pub struct Name {
    bytes: [u8; 32],
    len: u8,
}

impl Name {
    pub fn new(s: &str) -> Self {
        let mut n = Self { bytes: [0; 32], len: 0 };
        let mut end = s.len().min(32);
        while !s.is_char_boundary(end) {
            end -= 1;
        }
        n.bytes[..end].copy_from_slice(&s.as_bytes()[..end]);
        n.len = end as u8;
        n
    }

    pub fn as_str(&self) -> &str {
        core::str::from_utf8(&self.bytes[..self.len as usize]).unwrap_or("")
    }
}

impl core::fmt::Debug for Name {
    fn fmt(&self, f: &mut core::fmt::Formatter<'_>) -> core::fmt::Result {
        write!(f, "{:?}", self.as_str())
    }
}

/// What a node is. Engine systems read the kinds they own.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum NodeKind {
    /// Plain grouping node.
    Node,
    Node3D,
    Node2D,
    MeshInstance { mesh: MeshHandle, tint: Vec3, shading: Shading },
    Camera { fov: f32, near: f32, far: f32, current: bool },
    /// Directional when `range == 0`, otherwise a point light.
    Light { color: Vec3, intensity: f32, range: f32 },
    /// Index of a static collider in the physics world.
    StaticBody { collider: u32 },
    /// Prop slot in the physics world.
    RigidBody { prop: u32 },
    /// Game-owned character controller slot.
    CharacterBody { slot: u32 },
    /// Trigger volume (box half extents, layer mask).
    Area { half: Vec3, mask: u32 },
    Sprite2D { texture: u32, size: Vec2, color: Vec3 },
    AudioSource { sound: u16, volume: f32 },
    /// Game data: an index into the game's own tables.
    Custom(u32),
}

#[derive(Clone, Copy, Debug)]
pub struct Node {
    pub name: Name,
    pub kind: NodeKind,
    /// Own visibility (effective visibility also requires visible parents).
    pub visible: bool,
    local: Transform,
    global: Mat4,
    parent: Option<NodeId>,
    first_child: Option<NodeId>,
    last_child: Option<NodeId>,
    next_sibling: Option<NodeId>,
    prev_sibling: Option<NodeId>,
    dirty: bool,
    changed: bool,
    vis_global: bool,
}

impl Node {
    pub fn local(&self) -> &Transform {
        &self.local
    }
    /// Global transform as of the last `update_transforms`.
    pub fn global(&self) -> &Mat4 {
        &self.global
    }
    pub fn parent(&self) -> Option<NodeId> {
        self.parent
    }
    /// Visible itself and through all ancestors (as of the last update).
    pub fn visible_in_tree(&self) -> bool {
        self.vis_global
    }
}

pub struct SceneTree {
    nodes: Pool<Node>,
    root: NodeId,
    /// Parent-before-child order for the transform pass.
    order: Vec<NodeId>,
    order_dirty: bool,
    stack: Vec<NodeId>,
    pub(crate) scratch: Vec<NodeId>,
    pub signals: Signals,
}

impl SceneTree {
    /// Tree with room for `capacity` nodes (including the root). Fixed.
    pub fn new(capacity: usize) -> Self {
        let cap = capacity.max(1);
        let mut nodes = Pool::with_capacity(cap);
        let root = NodeId(nodes.insert(Self::make_node("root", NodeKind::Node, Transform::IDENTITY, None)).expect("capacity >= 1"));
        let mut order = Vec::with_capacity(cap);
        order.push(root);
        Self {
            nodes,
            root,
            order,
            order_dirty: false,
            stack: Vec::with_capacity(cap),
            scratch: Vec::with_capacity(cap),
            signals: Signals::new(256, 1024),
        }
    }

    fn make_node(name: &str, kind: NodeKind, local: Transform, parent: Option<NodeId>) -> Node {
        Node {
            name: Name::new(name),
            kind,
            visible: true,
            local,
            global: local.to_mat4(),
            parent,
            first_child: None,
            last_child: None,
            next_sibling: None,
            prev_sibling: None,
            dirty: true,
            changed: true,
            vis_global: true,
        }
    }

    pub fn root(&self) -> NodeId {
        self.root
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.len() <= 1
    }

    pub fn capacity(&self) -> usize {
        self.nodes.capacity()
    }

    pub fn contains(&self, id: NodeId) -> bool {
        self.nodes.get(id.0).is_some()
    }

    pub fn get(&self, id: NodeId) -> Option<&Node> {
        self.nodes.get(id.0)
    }

    /// Mutable access to name, kind and visibility. Use `set_local` for transforms.
    pub fn get_mut(&mut self, id: NodeId) -> Option<&mut Node> {
        self.nodes.get_mut(id.0)
    }

    /// Add a child at the end of `parent`'s children. `None` when full or
    /// `parent` is stale.
    pub fn add(&mut self, parent: NodeId, name: &str, kind: NodeKind, local: Transform) -> Option<NodeId> {
        self.nodes.get(parent.0)?;
        let id = NodeId(self.nodes.insert(Self::make_node(name, kind, local, Some(parent)))?);
        self.link_last(parent, id);
        if !self.order_dirty {
            self.order.push(id); // parent is already earlier in the order
        }
        Some(id)
    }

    fn link_last(&mut self, parent: NodeId, id: NodeId) {
        let last = self.nodes.get(parent.0).and_then(|p| p.last_child);
        if let Some(n) = self.nodes.get_mut(id.0) {
            n.parent = Some(parent);
            n.prev_sibling = last;
            n.next_sibling = None;
        }
        match last {
            Some(l) => {
                if let Some(ln) = self.nodes.get_mut(l.0) {
                    ln.next_sibling = Some(id);
                }
            }
            None => {
                if let Some(p) = self.nodes.get_mut(parent.0) {
                    p.first_child = Some(id);
                }
            }
        }
        if let Some(p) = self.nodes.get_mut(parent.0) {
            p.last_child = Some(id);
        }
    }

    fn unlink(&mut self, id: NodeId) {
        let Some(n) = self.nodes.get(id.0).copied() else { return };
        let Some(parent) = n.parent else { return };
        match n.prev_sibling {
            Some(p) => {
                if let Some(pn) = self.nodes.get_mut(p.0) {
                    pn.next_sibling = n.next_sibling;
                }
            }
            None => {
                if let Some(pp) = self.nodes.get_mut(parent.0) {
                    pp.first_child = n.next_sibling;
                }
            }
        }
        match n.next_sibling {
            Some(nx) => {
                if let Some(nn) = self.nodes.get_mut(nx.0) {
                    nn.prev_sibling = n.prev_sibling;
                }
            }
            None => {
                if let Some(pp) = self.nodes.get_mut(parent.0) {
                    pp.last_child = n.prev_sibling;
                }
            }
        }
    }

    /// Collect `id` and its descendants (pre-order) into `self.scratch`.
    pub(crate) fn collect_subtree(&mut self, id: NodeId) {
        self.scratch.clear();
        self.stack.clear();
        self.stack.push(id);
        while let Some(n) = self.stack.pop() {
            self.scratch.push(n);
            let mut c = self.nodes.get(n.0).and_then(|x| x.last_child);
            while let Some(ch) = c {
                self.stack.push(ch);
                c = self.nodes.get(ch.0).and_then(|x| x.prev_sibling);
            }
        }
    }

    /// Remove a node and its whole subtree. The root cannot be removed.
    pub fn remove(&mut self, id: NodeId) -> bool {
        if id == self.root || !self.contains(id) {
            return false;
        }
        self.unlink(id);
        self.collect_subtree(id);
        for i in 0..self.scratch.len() {
            let n = self.scratch[i];
            self.nodes.remove(n.0);
        }
        self.order_dirty = true;
        true
    }

    /// Move `id` under `new_parent` (keeps its local transform). Refuses cycles.
    pub fn reparent(&mut self, id: NodeId, new_parent: NodeId) -> bool {
        if id == self.root || !self.contains(id) || !self.contains(new_parent) {
            return false;
        }
        let mut a = Some(new_parent);
        while let Some(x) = a {
            if x == id {
                return false;
            }
            a = self.nodes.get(x.0).and_then(|n| n.parent);
        }
        self.unlink(id);
        self.link_last(new_parent, id);
        if let Some(n) = self.nodes.get_mut(id.0) {
            n.dirty = true;
        }
        self.order_dirty = true;
        true
    }

    pub fn set_local(&mut self, id: NodeId, t: Transform) {
        if let Some(n) = self.nodes.get_mut(id.0) {
            n.local = t;
            n.dirty = true;
        }
    }

    pub fn set_visible(&mut self, id: NodeId, v: bool) {
        if let Some(n) = self.nodes.get_mut(id.0) {
            if n.visible != v {
                n.visible = v;
                n.dirty = true;
            }
        }
    }

    pub fn local(&self, id: NodeId) -> Option<Transform> {
        self.nodes.get(id.0).map(|n| n.local)
    }

    /// Global transform (as of the last `update_transforms`).
    pub fn global(&self, id: NodeId) -> Option<Mat4> {
        self.nodes.get(id.0).map(|n| n.global)
    }

    pub fn children(&self, id: NodeId) -> Children<'_> {
        Children { tree: self, cur: self.nodes.get(id.0).and_then(|n| n.first_child) }
    }

    pub fn find_child(&self, parent: NodeId, name: &str) -> Option<NodeId> {
        self.children(parent).find(|&c| self.nodes.get(c.0).is_some_and(|n| n.name.as_str() == name))
    }

    /// Find by slash-separated path from the root, e.g. `"level/doors/door1"`.
    pub fn find_path(&self, path: &str) -> Option<NodeId> {
        let mut cur = self.root;
        for part in path.split('/').filter(|p| !p.is_empty()) {
            cur = self.find_child(cur, part)?;
        }
        Some(cur)
    }

    /// Nodes in parent-first order (valid after `update_transforms`).
    pub fn ordered(&self) -> &[NodeId] {
        &self.order
    }

    fn rebuild_order(&mut self) {
        self.order.clear();
        self.stack.clear();
        self.stack.push(self.root);
        while let Some(n) = self.stack.pop() {
            self.order.push(n);
            let mut c = self.nodes.get(n.0).and_then(|x| x.last_child);
            while let Some(ch) = c {
                self.stack.push(ch);
                c = self.nodes.get(ch.0).and_then(|x| x.prev_sibling);
            }
        }
        self.order_dirty = false;
    }

    /// Recompute global transforms and inherited visibility where needed.
    /// Returns how many nodes were recomputed. No allocation.
    pub fn update_transforms(&mut self) -> usize {
        if self.order_dirty {
            self.rebuild_order();
        }
        let mut n_updated = 0;
        for i in 0..self.order.len() {
            let id = self.order[i];
            let parent = match self.nodes.get(id.0) {
                Some(n) => n.parent,
                None => continue,
            };
            let (pg, pchanged, pvis) = match parent.and_then(|p| self.nodes.get(p.0)) {
                Some(p) => (p.global, p.changed, p.vis_global),
                None => (Mat4::IDENTITY, false, true),
            };
            let Some(n) = self.nodes.get_mut(id.0) else { continue };
            if n.dirty || pchanged {
                n.global = pg * n.local.to_mat4();
                n.vis_global = pvis && n.visible;
                n.dirty = false;
                n.changed = true;
                n_updated += 1;
            } else {
                n.changed = false;
            }
        }
        n_updated
    }

    /// All live nodes (pool order).
    pub fn iter(&self) -> impl Iterator<Item = (NodeId, &Node)> {
        self.nodes.iter().map(|(h, n)| (NodeId(h), n))
    }

    /// Insert a node without linking (used by prefab instancing).
    pub(crate) fn insert_raw(&mut self, parent: NodeId, node: Node) -> Option<NodeId> {
        let id = NodeId(self.nodes.insert(node)?);
        self.link_last(parent, id);
        if !self.order_dirty {
            self.order.push(id);
        }
        Some(id)
    }

    pub(crate) fn fresh_node(name: Name, kind: NodeKind, local: Transform, visible: bool) -> Node {
        let mut n = Self::make_node("", kind, local, None);
        n.name = name;
        n.visible = visible;
        n
    }

    pub(crate) fn free_slots(&self) -> usize {
        self.nodes.capacity() - self.nodes.len()
    }

    /// Debug/test helper: capacities of all internal buffers.
    pub fn buffer_capacities(&self) -> [usize; 4] {
        [self.order.capacity(), self.stack.capacity(), self.scratch.capacity(), self.signals.capacities()]
    }
}

pub struct Children<'a> {
    tree: &'a SceneTree,
    cur: Option<NodeId>,
}

impl Iterator for Children<'_> {
    type Item = NodeId;
    fn next(&mut self) -> Option<NodeId> {
        let c = self.cur?;
        self.cur = self.tree.nodes.get(c.0).and_then(|n| n.next_sibling);
        Some(c)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_math::PI;

    fn approx(a: Vec3, b: Vec3) -> bool {
        (a - b).length() < 1e-4
    }

    #[test]
    fn globals_compose_parent_first() {
        let mut t = SceneTree::new(16);
        let a = t.add(t.root(), "a", NodeKind::Node3D, Transform::from_pos(Vec3::new(10.0, 0.0, 0.0))).unwrap();
        let rot = Transform::new(Vec3::ZERO, Quat::from_axis_angle(Vec3::Y, PI * 0.5), Vec3::ONE);
        let b = t.add(a, "b", NodeKind::Node3D, rot).unwrap();
        let c = t.add(b, "c", NodeKind::Node3D, Transform::from_pos(Vec3::new(1.0, 0.0, 0.0))).unwrap();
        assert_eq!(t.update_transforms(), 4);
        let p = t.global(c).unwrap().transform_point(Vec3::ZERO);
        assert!(approx(p, Vec3::new(10.0, 0.0, -1.0)), "{p:?}");
        assert_eq!(t.update_transforms(), 0, "nothing dirty");
        t.set_local(b, Transform::IDENTITY);
        assert_eq!(t.update_transforms(), 2, "only b and its child");
        assert!(approx(t.global(c).unwrap().transform_point(Vec3::ZERO), Vec3::new(11.0, 0.0, 0.0)));
    }

    #[test]
    fn children_paths_remove_and_stale_ids() {
        let mut t = SceneTree::new(8);
        let lvl = t.add(t.root(), "level", NodeKind::Node, Transform::IDENTITY).unwrap();
        let d1 = t.add(lvl, "door1", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        let d2 = t.add(lvl, "door2", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        let knob = t.add(d1, "knob", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        assert_eq!(t.children(lvl).collect::<Vec<_>>(), vec![d1, d2]);
        assert_eq!(t.find_path("level/door1/knob"), Some(knob));
        assert!(t.remove(d1));
        assert!(!t.contains(knob), "subtree removed");
        assert_eq!(t.children(lvl).collect::<Vec<_>>(), vec![d2]);
        assert!(t.get(d1).is_none(), "stale id rejected");
        let d3 = t.add(lvl, "door3", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        assert_ne!(d3, d1, "slot reused with a new generation");
        t.update_transforms();
        assert_eq!(t.ordered().len(), t.len());
        assert!(!t.remove(t.root()));
    }

    #[test]
    fn capacity_is_a_hard_cap() {
        let mut t = SceneTree::new(3);
        let r = t.root();
        assert!(t.add(r, "a", NodeKind::Node, Transform::IDENTITY).is_some());
        assert!(t.add(r, "b", NodeKind::Node, Transform::IDENTITY).is_some());
        assert!(t.add(r, "c", NodeKind::Node, Transform::IDENTITY).is_none());
    }

    #[test]
    fn reparent_refuses_cycles_and_keeps_local() {
        let mut t = SceneTree::new(8);
        let a = t.add(t.root(), "a", NodeKind::Node3D, Transform::from_pos(Vec3::new(5.0, 0.0, 0.0))).unwrap();
        let b = t.add(a, "b", NodeKind::Node3D, Transform::from_pos(Vec3::new(1.0, 0.0, 0.0))).unwrap();
        assert!(!t.reparent(a, b), "cycle");
        assert!(t.reparent(b, t.root()));
        t.update_transforms();
        assert!(approx(t.global(b).unwrap().transform_point(Vec3::ZERO), Vec3::new(1.0, 0.0, 0.0)));
        assert_eq!(t.get(b).unwrap().parent(), Some(t.root()));
    }

    #[test]
    fn visibility_is_inherited() {
        let mut t = SceneTree::new(8);
        let a = t.add(t.root(), "a", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        let b = t.add(a, "b", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        t.set_visible(a, false);
        t.update_transforms();
        assert!(!t.get(b).unwrap().visible_in_tree());
        t.set_visible(a, true);
        t.update_transforms();
        assert!(t.get(b).unwrap().visible_in_tree());
    }

    #[test]
    fn churn_never_grows_buffers() {
        let mut t = SceneTree::new(64);
        let caps = t.buffer_capacities();
        let r = t.root();
        for i in 0..2000 {
            let a = t.add(r, "a", NodeKind::Node3D, Transform::from_pos(Vec3::new(i as f32, 0.0, 0.0))).unwrap();
            let b = t.add(a, "b", NodeKind::Custom(i), Transform::IDENTITY).unwrap();
            t.update_transforms();
            if i % 3 == 0 {
                t.reparent(b, r);
            }
            t.remove(a);
            if i % 3 == 0 {
                t.remove(b);
            }
            t.update_transforms();
        }
        assert_eq!(t.len(), 1);
        assert_eq!(caps, t.buffer_capacities());
    }

    #[test]
    fn transform_2d() {
        let tr = Transform::from_2d(Vec2::new(3.0, 4.0), PI * 0.5, Vec2::new(2.0, 2.0));
        let p = tr.to_mat4().transform_point(Vec3::new(1.0, 0.0, 0.0));
        assert!(approx(p, Vec3::new(3.0, 6.0, 0.0)), "{p:?}");
    }
}
