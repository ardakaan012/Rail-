//! Prefabs: a subtree captured as data and instanced any number of times.
//! (Saving/loading prefabs to files comes with scene serialization.)

use crate::tree::{Name, NodeId, NodeKind, SceneTree, Transform};

#[derive(Clone, Copy, Debug)]
pub struct PrefabNode {
    pub name: Name,
    /// Index of the parent inside the prefab (`None` = prefab root).
    pub parent: Option<u16>,
    pub local: Transform,
    pub kind: NodeKind,
    pub visible: bool,
}

/// Nodes in parent-first order.
#[derive(Clone, Debug, Default)]
pub struct Prefab {
    pub nodes: Vec<PrefabNode>,
}

impl Prefab {
    /// Capture `root` and its descendants (setup time; allocates).
    pub fn from_subtree(tree: &mut SceneTree, root: NodeId) -> Prefab {
        Self::from_subtree_with_ids(tree, root).0
    }

    /// Like `from_subtree`, also returning the captured node ids (prefab order).
    pub fn from_subtree_with_ids(tree: &mut SceneTree, root: NodeId) -> (Prefab, Vec<NodeId>) {
        tree.collect_subtree(root);
        let ids: Vec<NodeId> = tree.scratch.clone();
        let mut nodes = Vec::with_capacity(ids.len());
        for &id in &ids {
            let Some(n) = tree.get(id) else { continue };
            let parent = if id == root { None } else { n.parent().and_then(|p| ids.iter().position(|&x| x == p)).map(|i| i as u16) };
            nodes.push(PrefabNode { name: n.name, parent, local: *n.local(), kind: n.kind, visible: n.visible });
        }
        (Prefab { nodes }, ids)
    }

    pub fn len(&self) -> usize {
        self.nodes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.nodes.is_empty()
    }
}

impl SceneTree {
    /// Instance a prefab under `parent`; returns the new root. All-or-nothing:
    /// `None` (and nothing added) when the tree lacks room. No allocation.
    pub fn instantiate(&mut self, prefab: &Prefab, parent: NodeId, local: Option<Transform>) -> Option<NodeId> {
        if prefab.nodes.is_empty() || !self.contains(parent) || self.free_slots() < prefab.nodes.len() {
            return None;
        }
        if prefab.nodes.len() > self.scratch.capacity() {
            return None; // larger than the whole tree
        }
        self.scratch.clear();
        for (i, pn) in prefab.nodes.iter().enumerate() {
            let p = match pn.parent {
                Some(pi) => self.scratch[pi as usize],
                None => parent,
            };
            let t = if i == 0 { local.unwrap_or(pn.local) } else { pn.local };
            let id = self.insert_raw(p, SceneTree::fresh_node(pn.name, pn.kind, t, pn.visible))?;
            self.scratch.push(id);
        }
        self.scratch.first().copied()
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use rail_math::Vec3;

    #[test]
    fn capture_and_instance() {
        let mut t = SceneTree::new(32);
        let planet = t.add(t.root(), "planet", NodeKind::Node3D, Transform::IDENTITY).unwrap();
        let moon = t.add(planet, "moon", NodeKind::Custom(5), Transform::from_pos(Vec3::new(2.0, 0.0, 0.0))).unwrap();
        t.add(moon, "crater", NodeKind::Node, Transform::IDENTITY).unwrap();
        let pf = Prefab::from_subtree(&mut t, planet);
        assert_eq!(pf.len(), 3);
        let a = t.instantiate(&pf, t.root(), Some(Transform::from_pos(Vec3::new(10.0, 0.0, 0.0)))).unwrap();
        let b = t.instantiate(&pf, t.root(), None).unwrap();
        assert_ne!(a, b);
        t.update_transforms();
        let m = t.find_child(a, "moon").unwrap();
        assert_eq!(t.get(m).unwrap().kind, NodeKind::Custom(5));
        assert!((t.global(m).unwrap().transform_point(Vec3::ZERO) - Vec3::new(12.0, 0.0, 0.0)).length() < 1e-4);
        assert!(t.find_child(m, "crater").is_some());
        assert_eq!(t.len(), 1 + 3 * 3);
    }

    #[test]
    fn instancing_is_all_or_nothing() {
        let mut t = SceneTree::new(5);
        let a = t.add(t.root(), "a", NodeKind::Node, Transform::IDENTITY).unwrap();
        t.add(a, "b", NodeKind::Node, Transform::IDENTITY).unwrap();
        let pf = Prefab::from_subtree(&mut t, a);
        assert!(t.instantiate(&pf, t.root(), None).is_some()); // 5 nodes now
        let before = t.len();
        assert!(t.instantiate(&pf, t.root(), None).is_none());
        assert_eq!(t.len(), before);
    }
}
