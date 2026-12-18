//! Backend-neutral render types (moved from rail-raster's pipeline).

use rail_math::Vec2;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Shading {
    /// One lighting value per triangle (face normal). Classic low-poly look.
    Flat,
    /// Per-vertex lighting, Gouraud-interpolated.
    Vertex,
    /// Vertex colors as-is.
    Unlit,
}

/// Fog-of-war style visibility mask on the world XZ plane: a cone (sector)
/// plus an always-visible disk around `origin`. Pixels outside are dimmed.
/// Classified per triangle in the geometry stage, so it is nearly free.
#[derive(Clone, Copy, Debug)]
pub struct VisibilityMask {
    pub origin: Vec2,
    /// Unit facing direction on the XZ plane.
    pub dir: Vec2,
    pub cos_half_angle: f32,
    pub range: f32,
    /// Always-visible radius around the origin.
    pub near_radius: f32,
    /// Brightness multiplier outside the cone (0..1).
    pub dim: f32,
}
