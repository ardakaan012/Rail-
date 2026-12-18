//! Draw submission: a mesh store owned by the program, a per-frame draw list
//! and a frame description. Backends consume all three.

use crate::mesh::Mesh;
use crate::types::{Shading, VisibilityMask};
use rail_math::{Mat4, Vec3};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct MeshHandle(pub u32);

/// Meshes owned by the program. Each mesh has a version that bumps on
/// mutable access, so GPU backends know when to re-upload.
/// Up to three lower-detail levels and a cull distance for one mesh.
#[derive(Clone, Copy, Debug, Default)]
pub struct LodChain {
    /// (mesh, use from this distance on). Sorted by distance.
    pub levels: [Option<(MeshHandle, f32)>; 3],
    /// Not drawn beyond this distance (0 = never culled).
    pub cull: f32,
}

#[derive(Default)]
pub struct MeshStore {
    meshes: Vec<Mesh>,
    versions: Vec<u32>,
    lods: Vec<LodChain>,
}

impl MeshStore {
    pub fn new() -> Self {
        Self::default()
    }

    /// Load time: add a mesh.
    pub fn add(&mut self, m: Mesh) -> MeshHandle {
        self.meshes.push(m);
        self.versions.push(0);
        self.lods.push(LodChain::default());
        MeshHandle((self.meshes.len() - 1) as u32)
    }

    /// Generate LOD levels by clustering (cell sizes grow per level) and set
    /// the distances at which they kick in. Load time.
    pub fn build_lods(&mut self, h: MeshHandle, cells: &[f32], distances: &[f32], cull: f32) {
        let Some(base) = self.get(h).cloned() else { return };
        let mut chain = LodChain { cull, ..Default::default() };
        for (i, (&cell, &d)) in cells.iter().zip(distances).take(3).enumerate() {
            let lh = self.add(base.simplified(cell));
            chain.levels[i] = Some((lh, d));
        }
        if let Some(c) = self.lods.get_mut(h.0 as usize) {
            *c = chain;
        }
    }

    pub fn lod_chain(&self, h: MeshHandle) -> LodChain {
        self.lods.get(h.0 as usize).copied().unwrap_or_default()
    }

    /// Mesh to draw at `distance` (None = culled).
    pub fn select_lod(&self, h: MeshHandle, distance: f32) -> Option<MeshHandle> {
        let c = self.lod_chain(h);
        if c.cull > 0.0 && distance > c.cull {
            return None;
        }
        let mut pick = h;
        for (lh, d) in c.levels.iter().flatten() {
            if distance >= *d {
                pick = *lh;
            }
        }
        Some(pick)
    }

    pub fn get(&self, h: MeshHandle) -> Option<&Mesh> {
        self.meshes.get(h.0 as usize)
    }

    /// Mutable access (e.g. vertex painting); bumps the mesh version.
    pub fn get_mut(&mut self, h: MeshHandle) -> Option<&mut Mesh> {
        let v = self.versions.get_mut(h.0 as usize)?;
        *v = v.wrapping_add(1);
        self.meshes.get_mut(h.0 as usize)
    }

    pub fn version(&self, h: MeshHandle) -> u32 {
        self.versions.get(h.0 as usize).copied().unwrap_or(0)
    }

    pub fn len(&self) -> usize {
        self.meshes.len()
    }

    pub fn is_empty(&self) -> bool {
        self.meshes.is_empty()
    }
}

#[derive(Clone, Copy, Debug)]
pub enum DrawCmd {
    Mesh { mesh: MeshHandle, model: Mat4, tint: Vec3, shading: Shading },
    /// Unlit world-space quad (decals, effects).
    Quad { p: [Vec3; 4], color: Vec3, two_sided: bool },
    /// Screen-aligned point of `size` meters.
    Point { p: Vec3, size: f32, color: Vec3 },
}

/// Fixed-capacity command list, rebuilt every frame without allocating.
pub struct DrawList {
    cmds: Vec<DrawCmd>,
    pub dropped: u32,
}

impl DrawList {
    pub fn with_capacity(cap: usize) -> Self {
        Self { cmds: Vec::with_capacity(cap), dropped: 0 }
    }

    pub fn clear(&mut self) {
        self.cmds.clear();
        self.dropped = 0;
    }

    pub fn push(&mut self, c: DrawCmd) {
        if self.cmds.len() < self.cmds.capacity() {
            self.cmds.push(c);
        } else {
            self.dropped += 1;
        }
    }

    pub fn mesh(&mut self, mesh: MeshHandle, model: Mat4, tint: Vec3, shading: Shading) {
        self.push(DrawCmd::Mesh { mesh, model, tint, shading });
    }

    pub fn cmds(&self) -> &[DrawCmd] {
        &self.cmds
    }

    pub fn len(&self) -> usize {
        self.cmds.len()
    }

    pub fn is_empty(&self) -> bool {
        self.cmds.is_empty()
    }
}

/// Everything about a frame that isn't a draw command.
#[derive(Clone, Copy, Debug)]
pub struct FrameDesc {
    pub view: Mat4,
    pub proj: Mat4,
    pub clear_color: u32,
    pub fog_color: Vec3,
    pub fog_start: f32,
    pub fog_end: f32,
    pub visibility: Option<VisibilityMask>,
    pub dither: bool,
}

impl Default for FrameDesc {
    fn default() -> Self {
        Self {
            view: Mat4::IDENTITY,
            proj: Mat4::IDENTITY,
            clear_color: 0x0010_1418,
            fog_color: Vec3::new(0.06, 0.08, 0.09),
            fog_start: 20.0,
            fog_end: 60.0,
            visibility: None,
            dither: false,
        }
    }
}
