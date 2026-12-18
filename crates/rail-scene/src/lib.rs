//! rail-scene: the scene layer. Node tree with transforms and inherited
//! visibility (`tree`), signals (`signals`), prefabs (`prefab`), scene ->
//! draw list (`render`), plus text grid maps (`map`), static level geometry
//! (`level`) and grid navigation (`nav`). Scene files (`serialize`, RON) and
//! the mesh resource manager (`library`).
#![forbid(unsafe_code)]

pub mod level;
pub mod library;
pub mod map;
pub mod nav;
pub mod prefab;
pub mod render;
pub mod serialize;
pub mod signals;
pub mod tree;

pub use level::Level;
pub use library::{Binder, MeshLibrary};
pub use serialize::{SceneDoc, SceneResources};
pub use map::GridMap;
pub use nav::{NavGrid, Path, MAX_PATH};
pub use prefab::{Prefab, PrefabNode};
pub use render::{collect_draws, collect_draws_lod, collect_sprites, current_camera, CameraView};
pub use signals::{Connection, Emission, SignalArg, SignalId, Signals};
pub use tree::{Name, Node, NodeId, NodeKind, SceneTree, Transform};
