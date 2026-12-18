//! rail-render: renderer-neutral layer of the Rail engine. Meshes and the mesh
//! store, draw lists, frame description, 2D (sprites, textures, tilemaps,
//! bitmap text) and the `RenderBackend` trait that
//! concrete backends (software rasterizer, later wgpu) implement.
#![forbid(unsafe_code)]

pub mod backend;
pub mod draw;
pub mod draw2d;
pub mod mesh;
pub mod types;

pub use backend::{BackendInfo, BackendStats, RenderBackend};
pub use draw2d::{BitmapFont, Camera2D, Frame2D, Image, Sprite, SpriteList, TextureHandle, TextureStore, TileMap};
pub use draw::{DrawCmd, DrawList, FrameDesc, LodChain, MeshHandle, MeshStore};
pub use mesh::{Mesh, Vertex};
pub use types::{Shading, VisibilityMask};
