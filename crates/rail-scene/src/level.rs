//! Level building: every static piece gets a render mesh and a collider.
//! Static render geometry is merged into 16 m chunks (few draw calls, coarse
//! frustum culling). The floor stays a separate shared-vertex grid so stains
//! can be painted into its vertex colors.

use rail_math::{Mat4, Quat, Rng, Vec3};
use rail_physics::{Obb, PhysicsWorld, Shape};
use rail_raster::Mesh;

const CHUNK: f32 = 16.0;
const FLOOR_CHUNK: f32 = 8.0;

pub struct Level {
    /// Floor tiles (world-space vertices), culled per tile, paintable.
    pub floor: Vec<Mesh>,
    floor_orig: Vec<Vec<Vec3>>,
    pub chunks: Vec<Mesh>,
    pub world: PhysicsWorld,
    pending: Vec<(i32, i32, Mesh)>,
    pub half_x: f32,
    pub half_z: f32,
}

impl Level {
    /// Rectangular level `2*half_x` by `2*half_z`, floor cells of `floor_cell` m.
    pub fn new(half_x: f32, half_z: f32, floor_cell: f32, floor_color: Vec3, max_props: usize, seed: u32) -> Self {
        let mut rng = Rng::new(seed);
        let mut floor = Vec::new();
        let nx = (half_x * 2.0 / FLOOR_CHUNK).ceil() as usize;
        let nz = (half_z * 2.0 / FLOOR_CHUNK).ceil() as usize;
        let div = (FLOOR_CHUNK / floor_cell).round().max(1.0) as usize;
        for cz in 0..nz {
            for cx in 0..nx {
                let x0 = -half_x + cx as f32 * FLOOR_CHUNK;
                let z0 = -half_z + cz as f32 * FLOOR_CHUNK;
                let sx = FLOOR_CHUNK.min(half_x - x0);
                let sz = FLOOR_CHUNK.min(half_z - z0);
                let mut m = Mesh::grid(sx, sz, ((sx / floor_cell).round() as usize).clamp(1, div), ((sz / floor_cell).round() as usize).clamp(1, div), floor_color);
                let c = Vec3::new(x0 + sx * 0.5, 0.0, z0 + sz * 0.5);
                for v in &mut m.vertices {
                    v.pos += c;
                    // Deterministic per-position noise so tile seams match.
                    let h = ((v.pos.x * 12.9898 + v.pos.z * 78.233).sin() * 43758.547).fract().abs();
                    v.color *= 0.9 + 0.16 * h + rng.range(0.0, 0.02);
                }
                floor.push(m.finish());
            }
        }
        let floor_orig = floor.iter().map(|m| m.vertices.iter().map(|v| v.color).collect()).collect();
        let mut world = PhysicsWorld::new(max_props);
        world.add_box(Vec3::new(0.0, -0.5, 0.0), Vec3::new(half_x, 0.5, half_z), 0);
        Self { floor, floor_orig, chunks: Vec::new(), world, pending: Vec::new(), half_x, half_z }
    }

    /// Paint a stain (blood, scorch, paint...) into the floor tiles it touches.
    pub fn paint_floor(&mut self, pos: Vec3, radius: f32, color: Vec3, strength: f32) {
        for m in &mut self.floor {
            let c = m.bounds_center;
            let r = m.bounds_radius + radius;
            if (c.x - pos.x).abs() <= r && (c.z - pos.z).abs() <= r {
                m.paint_vertices(pos, radius, color, strength);
            }
        }
    }

    /// Restore the original floor colors (level restart). No allocation.
    pub fn reset_floor(&mut self) {
        for (m, orig) in self.floor.iter_mut().zip(&self.floor_orig) {
            for (v, c) in m.vertices.iter_mut().zip(orig) {
                v.color = *c;
            }
        }
    }

    fn chunk_key(p: Vec3) -> (i32, i32) {
        ((p.x / CHUNK).floor() as i32, (p.z / CHUNK).floor() as i32)
    }

    fn add_mesh(&mut self, m: &Mesh, xf: &Mat4, at: Vec3) {
        let key = Self::chunk_key(at);
        let idx = match self.pending.iter().position(|(x, z, _)| (*x, *z) == key) {
            Some(i) => i,
            None => {
                self.pending.push((key.0, key.1, Mesh::new()));
                self.pending.len() - 1
            }
        };
        let dst = &mut self.pending[idx].2;
        let base = dst.vertices.len() as u32;
        for v in &m.vertices {
            let mut nv = *v;
            nv.pos = xf.transform_point(v.pos);
            nv.normal = xf.transform_vector(v.normal).normalize_or_zero();
            dst.vertices.push(nv);
        }
        dst.indices.extend(m.indices.iter().map(|i| i + base));
    }

    /// Axis-aligned solid box with a slightly darker top/bottom for definition.
    pub fn add_box(&mut self, center: Vec3, half: Vec3, color: Vec3) {
        let mut m = Mesh::new();
        let side = color;
        let top = color * 1.12;
        m.push_box(-half, half, [side * 0.95, side * 0.9, top, side * 0.6, side, side * 0.85]);
        self.add_mesh(&m, &Mat4::translation(center), center);
        self.world.add_box(center, half, 0);
    }

    /// Ramp rising along +X (rotated by `yaw` about Y) with base centre `base`,
    /// footprint `len` x `width`, top height `height`.
    pub fn add_ramp(&mut self, base: Vec3, yaw: f32, len: f32, width: f32, height: f32, color: Vec3) {
        let m = Mesh::wedge(
            Vec3::new(-len * 0.5, 0.0, -width * 0.5),
            Vec3::new(len * 0.5, height, width * 0.5),
            color,
        );
        let q = Quat::from_axis_angle(Vec3::Y, yaw);
        let xf = Mat4::from_trs(base, q, Vec3::ONE);
        self.add_mesh(&m, &xf, base);
        // Collider: OBB whose top face is the slope.
        let a = (height / len).atan();
        let slope_len = (len * len + height * height).sqrt();
        let t = 0.5;
        let n = Vec3::new(-a.sin(), a.cos(), 0.0);
        let local_c = Vec3::new(0.0, height * 0.5, 0.0) - n * t;
        let rot = q * Quat::from_axis_angle(Vec3::Z, a);
        let c = base + q.rotate(local_c);
        self.world.add_static(Shape::Obb(Obb::new(c, Vec3::new(slope_len * 0.5, t, width * 0.5), rot)), 0);
        // Back wall of the wedge so you can't walk under the high end.
        let back = base + q.rotate(Vec3::new(len * 0.5 - 0.05, height * 0.5, 0.0));
        let ext = q.rotate(Vec3::new(0.05, height * 0.5, width * 0.5)).abs();
        self.world.add_box(back, ext.max(Vec3::splat(0.05)), 0);
    }

    pub fn add_perimeter(&mut self, height: f32, color: Vec3) {
        let (sx, sz) = (self.half_x, self.half_z);
        let t = 0.5;
        self.add_box(Vec3::new(0.0, height * 0.5, -sz - t), Vec3::new(sx + 2.0 * t, height * 0.5, t), color);
        self.add_box(Vec3::new(0.0, height * 0.5, sz + t), Vec3::new(sx + 2.0 * t, height * 0.5, t), color);
        self.add_box(Vec3::new(-sx - t, height * 0.5, 0.0), Vec3::new(t, height * 0.5, sz), color);
        self.add_box(Vec3::new(sx + t, height * 0.5, 0.0), Vec3::new(t, height * 0.5, sz), color);
    }

    /// Finish: build chunk meshes and the static broadphase.
    pub fn finish(&mut self) {
        for (_, _, m) in self.pending.drain(..) {
            self.chunks.push(m.finish());
        }
        self.world.finalize_statics();
    }
}
