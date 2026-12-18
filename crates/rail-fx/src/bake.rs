//! Bake blood into mesh vertex colors: permanent stains at zero per-frame cost.

use rail_math::Vec3;
use rail_raster::Mesh;

/// Default baked-blood color.
pub const BLOOD_COLOR: Vec3 = Vec3::new(0.30, 0.02, 0.02);

/// Blood-colored `Mesh::paint_vertices` (model space). Returns vertices changed.
pub fn bake_splat(mesh: &mut Mesh, center: Vec3, radius: f32, strength: f32) -> usize {
    mesh.paint_vertices(center, radius, BLOOD_COLOR, strength)
}

/// Fast path for a regular grid made by `Mesh::grid` (centred, `div_x+1` verts per row).
pub fn bake_splat_grid(
    mesh: &mut Mesh,
    size: (f32, f32),
    div: (usize, usize),
    center: Vec3,
    radius: f32,
    strength: f32,
) -> usize {
    let (sx, sz) = size;
    let (dx, dz) = div;
    let cell_x = sx / dx as f32;
    let cell_z = sz / dz as f32;
    let to_ix = |x: f32| ((x + sx * 0.5) / cell_x).floor() as i64;
    let to_iz = |z: f32| ((z + sz * 0.5) / cell_z).floor() as i64;
    let x0 = to_ix(center.x - radius).max(0);
    let x1 = (to_ix(center.x + radius) + 1).min(dx as i64);
    let z0 = to_iz(center.z - radius).max(0);
    let z1 = (to_iz(center.z + radius) + 1).min(dz as i64);
    let blood = BLOOD_COLOR;
    let r2 = radius * radius;
    let mut n = 0;
    for iz in z0..=z1 {
        for ix in x0..=x1 {
            let i = iz as usize * (dx + 1) + ix as usize;
            let Some(v) = mesh.vertices.get_mut(i) else { continue };
            let d = Vec3::new(v.pos.x - center.x, 0.0, v.pos.z - center.z);
            let d2 = d.length_sq();
            if d2 < r2 {
                let k = (strength * (1.0 - d2 / r2)).min(1.0);
                let target = v.color.lerp(blood, k);
                v.color = v.color.min(target).max(blood * 0.8);
                n += 1;
            }
        }
    }
    n
}
