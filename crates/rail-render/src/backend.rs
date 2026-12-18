//! The backend interface. Backend #1 is the software rasterizer
//! (`rail_raster::SoftBackend`); a wgpu backend for strong PCs comes next.

use crate::draw::{DrawList, FrameDesc, MeshStore};
use crate::draw2d::{Frame2D, SpriteList, TextureStore};

#[derive(Clone, Copy, Debug)]
pub struct BackendInfo {
    pub name: &'static str,
    /// Runs on the GPU.
    pub gpu: bool,
    pub threads: usize,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct BackendStats {
    pub draws: u32,
    pub tris_submitted: u32,
    pub tris_drawn: u32,
}

pub trait RenderBackend {
    fn info(&self) -> BackendInfo;
    /// Internal render resolution (may be below the window size).
    fn resize(&mut self, width: usize, height: usize);
    fn size(&self) -> (usize, usize);
    /// Render one frame. Called once per frame with the whole draw list,
    /// never once per mesh.
    fn render(&mut self, frame: &FrameDesc, meshes: &MeshStore, list: &DrawList);
    /// Draw a sorted sprite list (after `render`, or alone for 2D games).
    fn render_2d(&mut self, frame: &Frame2D, textures: &TextureStore, list: &SpriteList);
    /// Copy the last frame into a `0x00RRGGBB` image of any size (nearest
    /// scaling). CPU backends always can; GPU backends may return false.
    fn read_pixels(&mut self, out: &mut [u32], width: usize, height: usize) -> bool;
    fn stats(&self) -> BackendStats;
}
