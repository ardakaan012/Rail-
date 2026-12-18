//! Low-poly meshes with per-vertex color. Built once at load time.

use rail_math::{Vec3, PI, TAU};

#[derive(Clone, Copy, Debug, Default)]
pub struct Vertex {
    pub pos: Vec3,
    pub normal: Vec3,
    /// Linear RGB, 0..1.
    pub color: Vec3,
}

#[derive(Clone, Debug, Default)]
pub struct Mesh {
    pub vertices: Vec<Vertex>,
    pub indices: Vec<u32>,
    /// Bounding sphere in model space (for frustum culling).
    pub bounds_center: Vec3,
    pub bounds_radius: f32,
}

impl Mesh {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn tri_count(&self) -> usize {
        self.indices.len() / 3
    }

    /// Recompute the bounding sphere (centre of AABB, max distance).
    pub fn finish(mut self) -> Self {
        self.recompute_bounds();
        self
    }

    pub fn recompute_bounds(&mut self) {
        if self.vertices.is_empty() {
            return;
        }
        let mut lo = Vec3::splat(f32::MAX);
        let mut hi = Vec3::splat(f32::MIN);
        for v in &self.vertices {
            lo = lo.min(v.pos);
            hi = hi.max(v.pos);
        }
        let c = (lo + hi) * 0.5;
        let r = self.vertices.iter().map(|v| (v.pos - c).length()).fold(0.0, f32::max);
        self.bounds_center = c;
        self.bounds_radius = r;
    }

    /// Append a triangle with its own (flat) vertices. Counter-clockwise = front.
    pub fn push_tri(&mut self, a: Vec3, b: Vec3, c: Vec3, color: Vec3) {
        let n = (b - a).cross(c - a).normalize_or_zero();
        let base = self.vertices.len() as u32;
        for p in [a, b, c] {
            self.vertices.push(Vertex { pos: p, normal: n, color });
        }
        self.indices.extend_from_slice(&[base, base + 1, base + 2]);
    }

    /// Append a quad a-b-c-d (counter-clockwise seen from the front).
    pub fn push_quad(&mut self, a: Vec3, b: Vec3, c: Vec3, d: Vec3, color: Vec3) {
        let n = (b - a).cross(c - a).normalize_or_zero();
        let base = self.vertices.len() as u32;
        for p in [a, b, c, d] {
            self.vertices.push(Vertex { pos: p, normal: n, color });
        }
        self.indices
            .extend_from_slice(&[base, base + 1, base + 2, base, base + 2, base + 3]);
    }

    /// Append all of `other`, transformed by offset and scale.
    pub fn append(&mut self, other: &Mesh, offset: Vec3, scale: Vec3) {
        let base = self.vertices.len() as u32;
        for v in &other.vertices {
            let n = Vec3::new(v.normal.x / scale.x, v.normal.y / scale.y, v.normal.z / scale.z);
            self.vertices.push(Vertex {
                pos: v.pos.mul_elem(scale) + offset,
                normal: n.normalize_or_zero(),
                color: v.color,
            });
        }
        self.indices.extend(other.indices.iter().map(|i| i + base));
    }

    /// Axis-aligned box from `lo` to `hi`, one color per face direction
    /// (+X, -X, +Y, -Y, +Z, -Z).
    pub fn push_box(&mut self, lo: Vec3, hi: Vec3, colors: [Vec3; 6]) {
        let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        let (a, b) = (lo, hi);
        // +X
        self.push_quad(p(b.x, a.y, b.z), p(b.x, a.y, a.z), p(b.x, b.y, a.z), p(b.x, b.y, b.z), colors[0]);
        // -X
        self.push_quad(p(a.x, a.y, a.z), p(a.x, a.y, b.z), p(a.x, b.y, b.z), p(a.x, b.y, a.z), colors[1]);
        // +Y
        self.push_quad(p(a.x, b.y, b.z), p(b.x, b.y, b.z), p(b.x, b.y, a.z), p(a.x, b.y, a.z), colors[2]);
        // -Y
        self.push_quad(p(a.x, a.y, a.z), p(b.x, a.y, a.z), p(b.x, a.y, b.z), p(a.x, a.y, b.z), colors[3]);
        // +Z
        self.push_quad(p(a.x, a.y, b.z), p(b.x, a.y, b.z), p(b.x, b.y, b.z), p(a.x, b.y, b.z), colors[4]);
        // -Z
        self.push_quad(p(b.x, a.y, a.z), p(a.x, a.y, a.z), p(a.x, b.y, a.z), p(b.x, b.y, a.z), colors[5]);
    }

    /// Blend vertex colors toward `color` within `radius` of `center` (model
    /// space), never brightening. Returns how many vertices changed. One pass
    /// over the vertices: call on events, not every frame.
    pub fn paint_vertices(&mut self, center: Vec3, radius: f32, color: Vec3, strength: f32) -> usize {
        let r2 = radius * radius;
        let mut n = 0;
        for v in &mut self.vertices {
            let d2 = (v.pos - center).length_sq();
            if d2 < r2 {
                let fall = 1.0 - d2 / r2;
                let k = (strength * fall).min(1.0);
                let target = v.color.lerp(color, k);
                v.color = v.color.min(target).max(color * 0.8);
                n += 1;
            }
        }
        n
    }

    /// Simplified copy by vertex clustering on a `cell`-sized grid (load
    /// time, allocates): vertices in a cell merge (averaged position and
    /// color), triangles that collapse are dropped. For LOD levels.
    pub fn simplified(&self, cell: f32) -> Mesh {
        use std::collections::HashMap;
        let inv = 1.0 / cell.max(1e-4);
        let key = |p: Vec3| ((p.x * inv).floor() as i32, (p.y * inv).floor() as i32, (p.z * inv).floor() as i32);
        let mut cells: HashMap<(i32, i32, i32), u32> = HashMap::new();
        let mut sums: Vec<(Vec3, Vec3, Vec3, f32)> = Vec::new();
        let mut remap = Vec::with_capacity(self.vertices.len());
        for v in &self.vertices {
            let k = key(v.pos);
            let id = *cells.entry(k).or_insert_with(|| {
                sums.push((Vec3::ZERO, Vec3::ZERO, Vec3::ZERO, 0.0));
                (sums.len() - 1) as u32
            });
            let s = &mut sums[id as usize];
            s.0 += v.pos;
            s.1 += v.normal;
            s.2 += v.color;
            s.3 += 1.0;
            remap.push(id);
        }
        let mut out = Mesh::new();
        out.vertices = sums
            .iter()
            .map(|(p, n, c, k)| Vertex { pos: *p / *k, normal: n.normalize_or_zero(), color: *c / *k })
            .collect();
        for t in self.indices.chunks_exact(3) {
            let (a, b, c) = (remap[t[0] as usize], remap[t[1] as usize], remap[t[2] as usize]);
            if a != b && b != c && a != c {
                out.indices.extend_from_slice(&[a, b, c]);
            }
        }
        out.finish()
    }

    /// Unit-ish box centred at origin with half extents `h`, single color.
    pub fn cuboid(h: Vec3, color: Vec3) -> Self {
        let mut m = Mesh::new();
        m.push_box(-h, h, [color; 6]);
        m.finish()
    }

    /// Cube with a different color on each face (the classic test cube).
    pub fn color_cube(half: f32) -> Self {
        let mut m = Mesh::new();
        m.push_box(
            Vec3::splat(-half),
            Vec3::splat(half),
            [
                Vec3::new(0.9, 0.2, 0.2),
                Vec3::new(0.2, 0.9, 0.9),
                Vec3::new(0.2, 0.9, 0.2),
                Vec3::new(0.9, 0.2, 0.9),
                Vec3::new(0.2, 0.3, 0.9),
                Vec3::new(0.9, 0.9, 0.2),
            ],
        );
        m.finish()
    }

    /// Subdivided ground grid on the XZ plane (y = 0), shared vertices so the
    /// vertex colors can be painted (stains, decals baked in).
    pub fn grid(size_x: f32, size_z: f32, div_x: usize, div_z: usize, color: Vec3) -> Self {
        let mut m = Mesh::new();
        for iz in 0..=div_z {
            for ix in 0..=div_x {
                let x = (ix as f32 / div_x as f32 - 0.5) * size_x;
                let z = (iz as f32 / div_z as f32 - 0.5) * size_z;
                m.vertices.push(Vertex { pos: Vec3::new(x, 0.0, z), normal: Vec3::Y, color });
            }
        }
        let row = (div_x + 1) as u32;
        for iz in 0..div_z as u32 {
            for ix in 0..div_x as u32 {
                let i = iz * row + ix;
                // CCW seen from +Y.
                m.indices.extend_from_slice(&[i, i + row, i + 1, i + 1, i + row, i + row + 1]);
            }
        }
        m.finish()
    }

    /// Wedge (ramp) filling the box lo..hi. The slope rises along +X, from
    /// height `lo.y` at `lo.x` to `hi.y` at `hi.x`. Rotate with the model matrix.
    pub fn wedge(lo: Vec3, hi: Vec3, color: Vec3) -> Self {
        let mut m = Mesh::new();
        let p = |x: f32, y: f32, z: f32| Vec3::new(x, y, z);
        let (a, b) = (lo, hi);
        let side = color * 0.8;
        // Slope: from (a.x, a.y) to (b.x, b.y).
        m.push_quad(p(a.x, a.y, b.z), p(b.x, b.y, b.z), p(b.x, b.y, a.z), p(a.x, a.y, a.z), color);
        // Back (+X) wall
        m.push_quad(p(b.x, a.y, b.z), p(b.x, a.y, a.z), p(b.x, b.y, a.z), p(b.x, b.y, b.z), side);
        // Bottom
        m.push_quad(p(a.x, a.y, a.z), p(b.x, a.y, a.z), p(b.x, a.y, b.z), p(a.x, a.y, b.z), side);
        // Side triangles
        m.push_tri(p(a.x, a.y, b.z), p(b.x, a.y, b.z), p(b.x, b.y, b.z), side);
        m.push_tri(p(b.x, a.y, a.z), p(a.x, a.y, a.z), p(b.x, b.y, a.z), side);
        m.finish()
    }

    /// Low-poly UV sphere (smooth normals, for vertex shading).
    pub fn sphere(radius: f32, rings: usize, segments: usize, color: Vec3) -> Self {
        let mut m = Mesh::new();
        for r in 0..=rings {
            let th = r as f32 / rings as f32 * PI;
            for s in 0..=segments {
                let ph = s as f32 / segments as f32 * TAU;
                let n = Vec3::new(th.sin() * ph.cos(), th.cos(), th.sin() * ph.sin());
                m.vertices.push(Vertex { pos: n * radius, normal: n, color });
            }
        }
        let row = (segments + 1) as u32;
        for r in 0..rings as u32 {
            for s in 0..segments as u32 {
                let i = r * row + s;
                m.indices.extend_from_slice(&[i, i + 1, i + row, i + 1, i + row + 1, i + row]);
            }
        }
        m.finish()
    }
}
