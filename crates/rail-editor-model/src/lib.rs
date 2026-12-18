//! Scene editing for the Rail editor, without any UI.
//!
//! The editor window (`rail-editor`) draws panels with egui and calls into
//! this crate for everything that changes a scene, so all editing rules
//! (naming, undo, reparenting, saving) are plain Rust with tests.
#![forbid(unsafe_code)]

pub mod code;
pub mod color;
pub mod euler;
pub mod files;
pub mod gizmo;
pub mod migrate;
pub mod nodes;
pub mod project;
pub mod props;
pub mod scene;
pub mod scripts;
pub mod style;
pub mod viewport;

pub use nodes::{NewNode, Primitive, ADD_NODE_TYPES};
pub use scene::{EditScene, SceneTemplate};
