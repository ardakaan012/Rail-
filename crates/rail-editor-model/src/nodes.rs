//! Node types the editor can create, with Godot's names.
//!
//! The engine stores a node as a `NodeKind`. The editor shows and creates
//! them under the names Godot users know: `MeshInstance3D`, `Camera3D`,
//! `DirectionalLight3D`, `Sprite2D`, ...

use rail_assets::Value;
use rail_math::{Vec2, Vec3};
use rail_render::Shading;
use rail_scene::NodeKind;

/// Built-in meshes a `MeshInstance3D` can show.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Primitive {
    Box,
    Sphere,
    Plane,
    Prism,
}

impl Primitive {
    pub const ALL: [Primitive; 4] = [Primitive::Box, Primitive::Sphere, Primitive::Plane, Primitive::Prism];

    /// What the user sees in menus.
    pub fn label(self) -> &'static str {
        match self {
            Primitive::Box => "Cube",
            Primitive::Sphere => "Sphere",
            Primitive::Plane => "Plane",
            Primitive::Prism => "Ramp",
        }
    }

    /// Resource name used in scene files (Godot's mesh class names).
    pub fn resource_name(self) -> &'static str {
        match self {
            Primitive::Box => "BoxMesh",
            Primitive::Sphere => "SphereMesh",
            Primitive::Plane => "PlaneMesh",
            Primitive::Prism => "PrismMesh",
        }
    }

    /// White mesh description: the node's color (tint) gives the color.
    pub fn desc(self) -> Value {
        let white = Value::tup(&[1.0, 1.0, 1.0]);
        match self {
            Primitive::Box => Value::st("Cuboid", vec![("half", Value::tup(&[0.5, 0.5, 0.5])), ("color", white)]),
            Primitive::Sphere => Value::st("Sphere", vec![("radius", Value::num(0.5)), ("rings", Value::num(12)), ("segments", Value::num(16)), ("color", white)]),
            Primitive::Plane => Value::st("Grid", vec![("size", Value::tup(&[2.0, 2.0])), ("div", Value::tup(&[2.0, 2.0])), ("color", white)]),
            Primitive::Prism => Value::st("Wedge", vec![("lo", Value::tup(&[-0.5, -0.5, -0.5])), ("hi", Value::tup(&[0.5, 0.5, 0.5])), ("color", white)]),
        }
    }

    pub fn from_resource_name(name: &str) -> Option<Primitive> {
        Primitive::ALL.into_iter().find(|p| p.resource_name() == name)
    }
}

/// A node the "Add Child Node" dialog can create.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum NewNode {
    Node,
    Node3D,
    MeshInstance3D(Primitive),
    Camera3D,
    DirectionalLight3D,
    OmniLight3D,
    Area3D,
    Node2D,
    Sprite2D,
    AudioSource,
}

/// Where a node type belongs in the "Add Child Node" dialog.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Category {
    ThreeD,
    TwoD,
    Other,
}

pub struct NodeTypeInfo {
    pub node: NewNode,
    /// Godot type name.
    pub type_name: &'static str,
    pub category: Category,
    pub description: &'static str,
}

/// Everything "Add Child Node" offers, in display order. `MeshInstance3D`
/// appears once; the dialog lets the user pick its mesh (Cube, Sphere, ...).
pub const ADD_NODE_TYPES: &[NodeTypeInfo] = &[
    NodeTypeInfo { node: NewNode::Node3D, type_name: "Node3D", category: Category::ThreeD, description: "An empty 3D node with a position, rotation and scale. Use it to group other 3D nodes." },
    NodeTypeInfo { node: NewNode::MeshInstance3D(Primitive::Box), type_name: "MeshInstance3D", category: Category::ThreeD, description: "Shows a 3D shape: cube, sphere, plane or ramp." },
    NodeTypeInfo { node: NewNode::Camera3D, type_name: "Camera3D", category: Category::ThreeD, description: "The camera the game is seen through when it runs." },
    NodeTypeInfo { node: NewNode::DirectionalLight3D, type_name: "DirectionalLight3D", category: Category::ThreeD, description: "Light from far away, like the sun. Its rotation sets the light direction." },
    NodeTypeInfo { node: NewNode::OmniLight3D, type_name: "OmniLight3D", category: Category::ThreeD, description: "A light bulb: shines in all directions up to a range." },
    NodeTypeInfo { node: NewNode::Area3D, type_name: "Area3D", category: Category::ThreeD, description: "An invisible box that notices when things enter or leave it." },
    NodeTypeInfo { node: NewNode::Node2D, type_name: "Node2D", category: Category::TwoD, description: "An empty 2D node with a position, rotation and scale. Use it to group other 2D nodes." },
    NodeTypeInfo { node: NewNode::Sprite2D, type_name: "Sprite2D", category: Category::TwoD, description: "A 2D rectangle with a color (images come later)." },
    NodeTypeInfo { node: NewNode::Node, type_name: "Node", category: Category::Other, description: "The most basic node, without a position. Useful for scripts that only run logic." },
    NodeTypeInfo { node: NewNode::AudioSource, type_name: "AudioSource", category: Category::Other, description: "Plays a sound." },
];

/// Default name for a new node.
pub fn default_name(n: NewNode) -> &'static str {
    match n {
        NewNode::Node => "Node",
        NewNode::Node3D => "Node3D",
        NewNode::MeshInstance3D(p) => p.label(),
        NewNode::Camera3D => "Camera3D",
        NewNode::DirectionalLight3D => "DirectionalLight3D",
        NewNode::OmniLight3D => "OmniLight3D",
        NewNode::Area3D => "Area3D",
        NewNode::Node2D => "Node2D",
        NewNode::Sprite2D => "Sprite2D",
        NewNode::AudioSource => "AudioSource",
    }
}

/// The engine node kind for a new node (meshes are filled in by the scene).
pub fn initial_kind(n: NewNode) -> NodeKind {
    match n {
        NewNode::Node => NodeKind::Node,
        NewNode::AudioSource => NodeKind::AudioSource { sound: 0, volume: 1.0 },
        NewNode::Node3D => NodeKind::Node3D,
        NewNode::MeshInstance3D(_) => NodeKind::MeshInstance { mesh: rail_render::MeshHandle(0), tint: Vec3::splat(0.85), shading: Shading::Flat },
        NewNode::Camera3D => NodeKind::Camera { fov: 1.2, near: 0.05, far: 500.0, current: true },
        NewNode::DirectionalLight3D => NodeKind::Light { color: Vec3::ONE, intensity: 1.0, range: 0.0 },
        NewNode::OmniLight3D => NodeKind::Light { color: Vec3::ONE, intensity: 1.0, range: 5.0 },
        NewNode::Area3D => NodeKind::Area { half: Vec3::splat(1.0), mask: u32::MAX },
        NewNode::Node2D => NodeKind::Node2D,
        NewNode::Sprite2D => NodeKind::Sprite2D { texture: u32::MAX, size: Vec2::new(64.0, 64.0), color: Vec3::new(0.35, 0.65, 1.0) },
    }
}

/// Godot type name of a node, as shown in the Scene tree and Inspector.
/// `custom` names game-defined node types (e.g. "GridMap").
pub fn type_name(kind: &NodeKind, custom: Option<&str>) -> String {
    match kind {
        NodeKind::Node => "Node".into(),
        NodeKind::Node3D => "Node3D".into(),
        NodeKind::Node2D => "Node2D".into(),
        NodeKind::MeshInstance { .. } => "MeshInstance3D".into(),
        NodeKind::Camera { .. } => "Camera3D".into(),
        NodeKind::Light { range, .. } => if *range > 0.0 { "OmniLight3D" } else { "DirectionalLight3D" }.into(),
        NodeKind::StaticBody { .. } => "StaticBody3D".into(),
        NodeKind::RigidBody { .. } => "RigidBody3D".into(),
        NodeKind::CharacterBody { .. } => "CharacterBody3D".into(),
        NodeKind::Area { .. } => "Area3D".into(),
        NodeKind::Sprite2D { .. } => "Sprite2D".into(),
        NodeKind::AudioSource { .. } => "AudioSource".into(),
        NodeKind::Custom(_) => custom.unwrap_or("Custom").to_string(),
    }
}

/// True for node kinds that live in 2D (their transform is shown as 2D).
pub fn is_2d(kind: &NodeKind) -> bool {
    matches!(kind, NodeKind::Node2D | NodeKind::Sprite2D { .. })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_follow_godot() {
        assert_eq!(type_name(&initial_kind(NewNode::MeshInstance3D(Primitive::Box)), None), "MeshInstance3D");
        assert_eq!(type_name(&initial_kind(NewNode::DirectionalLight3D), None), "DirectionalLight3D");
        assert_eq!(type_name(&initial_kind(NewNode::OmniLight3D), None), "OmniLight3D");
        assert_eq!(type_name(&initial_kind(NewNode::Node), None), "Node");
        assert_eq!(type_name(&initial_kind(NewNode::AudioSource), None), "AudioSource");
        assert_eq!(type_name(&NodeKind::Custom(3), Some("GridMap")), "GridMap");
        assert_eq!(default_name(NewNode::MeshInstance3D(Primitive::Box)), "Cube");
        for t in ADD_NODE_TYPES {
            assert!(!t.description.is_empty());
        }
        for p in Primitive::ALL {
            assert_eq!(Primitive::from_resource_name(p.resource_name()), Some(p));
        }
    }
}
