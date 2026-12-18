//! rail-app: application layer — the frame loop and engine command line
//! (`AppConfig`), the `Engine` frame wrapper (renderer, framebuffer, raster
//! pool, quality tier, adaptive resolution) and the `Scene` trait programs
//! plug into.
#![forbid(unsafe_code)]

pub mod app;
pub mod engine;
pub mod scene;

pub use app::{launch, AppConfig};
pub use engine::{Engine, Timings, OUT_H, OUT_W};
pub use scene::Scene;
