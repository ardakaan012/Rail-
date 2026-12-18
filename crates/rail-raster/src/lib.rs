//! rail-raster: pure software rasterizer for the Rail engine.
//!
//! Pipeline: `Renderer::begin_frame` → `draw_mesh` / `draw_quad` / `draw_point`
//! (geometry stage into a fixed-capacity triangle buffer) → `flush` (raster
//! stage, per framebuffer band). No GPU, no heap allocation per frame.
#![forbid(unsafe_code)]

pub mod framebuffer;
/// Moved to `rail-render`; re-exported.
pub use rail_render::mesh;
pub mod palette;
pub mod pipeline;
pub mod pool;
pub mod raster;
pub mod raster2d;
pub mod soft;

pub use framebuffer::{lock_band, Band, Framebuffer};
pub use mesh::{Mesh, Vertex};
pub use palette::Palette;
pub use pool::RasterPool;
pub use raster2d::draw_sprites;
pub use soft::{replay, SoftBackend};
pub use pipeline::{
    pack_rgb, FrameData, FrameParams, RenderStats, Renderer, RendererConfig, ScreenPoint, ScreenTri,
    ScreenVert, Shading, VisibilityMask, TRI_DIMMED, TRI_FOG, TRI_VIS_PIXEL,
};
