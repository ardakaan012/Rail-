//! Wavefront OBJ importer → `Mesh` (vertex colors from `v x y z r g b`
//! extension or the material's `Kd`; normals from `vn` or flat).

use rail_math::Vec3;
use rail_render::{Mesh, Vertex};

/// Parse an MTL file: material name → diffuse color.
pub fn parse_mtl(src: &str) -> Vec<(String, Vec3)> {
    let mut out: Vec<(String, Vec3)> = Vec::new();
    for line in src.lines() {
        let mut it = line.split_whitespace();
        match it.next() {
            Some("newmtl") => out.push((it.collect::<Vec<_>>().join(" "), Vec3::ONE)),
            Some("Kd") => {
                let v: Vec<f32> = it.filter_map(|t| t.parse().ok()).collect();
                if let (Some(m), 3) = (out.last_mut(), v.len()) {
                    m.1 = Vec3::new(v[0], v[1], v[2]);
                }
            }
            _ => {}
        }
    }
    out
}

/// Parse OBJ text. `materials` comes from `parse_mtl` (may be empty).
pub fn parse(src: &str, materials: &[(String, Vec3)]) -> Result<Mesh, String> {
    let mut pos: Vec<Vec3> = Vec::new();
    let mut col: Vec<Option<Vec3>> = Vec::new();
    let mut nrm: Vec<Vec3> = Vec::new();
    let mut mat = Vec3::ONE;
    let mut mesh = Mesh::new();
    let mut corners: Vec<(usize, Option<usize>)> = Vec::new();
    for (ln, line) in src.lines().enumerate() {
        let line = line.split('#').next().unwrap_or("");
        let mut it = line.split_whitespace();
        let err = |m: &str| format!("obj line {}: {m}", ln + 1);
        match it.next() {
            Some("v") => {
                let v: Vec<f32> = it.map(|t| t.parse().map_err(|_| err("bad number"))).collect::<Result<_, _>>()?;
                if v.len() < 3 {
                    return Err(err("vertex needs 3 coordinates"));
                }
                pos.push(Vec3::new(v[0], v[1], v[2]));
                col.push(if v.len() >= 6 { Some(Vec3::new(v[3], v[4], v[5])) } else { None });
            }
            Some("vn") => {
                let v: Vec<f32> = it.map(|t| t.parse().map_err(|_| err("bad number"))).collect::<Result<_, _>>()?;
                if v.len() < 3 {
                    return Err(err("normal needs 3 coordinates"));
                }
                nrm.push(Vec3::new(v[0], v[1], v[2]).normalize_or_zero());
            }
            Some("usemtl") => {
                let name = it.collect::<Vec<_>>().join(" ");
                mat = materials.iter().find(|(n, _)| *n == name).map(|m| m.1).unwrap_or(Vec3::ONE);
            }
            Some("f") => {
                corners.clear();
                for t in it {
                    let mut parts = t.split('/');
                    let resolve = |s: Option<&str>, n: usize| -> Result<Option<usize>, String> {
                        match s {
                            None | Some("") => Ok(None),
                            Some(s) => {
                                let i: i64 = s.parse().map_err(|_| err("bad index"))?;
                                let r = if i < 0 { n as i64 + i } else { i - 1 };
                                if r < 0 || r as usize >= n {
                                    return Err(err("index out of range"));
                                }
                                Ok(Some(r as usize))
                            }
                        }
                    };
                    let v = resolve(parts.next(), pos.len())?.ok_or_else(|| err("face corner without vertex"))?;
                    let _vt = parts.next();
                    let n = resolve(parts.next(), nrm.len())?;
                    corners.push((v, n));
                }
                if corners.len() < 3 {
                    return Err(err("face needs 3 corners"));
                }
                for k in 1..corners.len() - 1 {
                    let tri = [corners[0], corners[k], corners[k + 1]];
                    let (a, b, c) = (pos[tri[0].0], pos[tri[1].0], pos[tri[2].0]);
                    let flat = (b - a).cross(c - a).normalize_or_zero();
                    let base = mesh.vertices.len() as u32;
                    for (vi, ni) in tri {
                        mesh.vertices.push(Vertex {
                            pos: pos[vi],
                            normal: ni.map(|n| nrm[n]).unwrap_or(flat),
                            color: col[vi].unwrap_or(mat),
                        });
                    }
                    mesh.indices.extend_from_slice(&[base, base + 1, base + 2]);
                }
            }
            _ => {}
        }
    }
    if mesh.indices.is_empty() {
        return Err("obj: no faces".into());
    }
    Ok(mesh.finish())
}

/// Load an OBJ file; a `mtllib` next to it is read if present.
pub fn load(path: &str) -> Result<Mesh, String> {
    let src = std::fs::read_to_string(path).map_err(|e| format!("{path}: {e}"))?;
    let mut mats = Vec::new();
    if let Some(lib) = src.lines().find_map(|l| l.trim().strip_prefix("mtllib ")) {
        let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new("."));
        if let Ok(m) = std::fs::read_to_string(dir.join(lib.trim())) {
            mats = parse_mtl(&m);
        }
    }
    parse(&src, &mats).map_err(|e| format!("{path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quad_with_material_and_normals() {
        let mtl = parse_mtl("newmtl red\nKd 1 0 0\nnewmtl blue\nKd 0 0 1\n");
        let src = "mtllib x.mtl\nv 0 0 0\nv 1 0 0\nv 1 0 1\nv 0 0 1\nvn 0 1 0\nusemtl red\nf 1//1 4//1 3//1 2//1\n# comment\nusemtl blue\nf -4 -2 -3\n";
        let m = parse(src, &mtl).unwrap();
        assert_eq!(m.tri_count(), 3);
        assert_eq!(m.vertices[0].color, Vec3::new(1.0, 0.0, 0.0));
        assert_eq!(m.vertices[0].normal, Vec3::Y);
        assert_eq!(m.vertices[6].color, Vec3::new(0.0, 0.0, 1.0));
        // Flat normal for the face without vn: (1,0,0)x(1,0,1)... points down.
        assert!(m.vertices[6].normal.y.abs() > 0.99);
        assert!(m.bounds_radius > 0.7);
    }

    #[test]
    fn vertex_colors_and_errors() {
        let m = parse("v 0 0 0 0.5 0.5 0.5\nv 1 0 0 1 1 1\nv 0 1 0 0 0 0\nf 1/1/ 2/2/ 3/3/\n", &[]).unwrap();
        assert_eq!(m.vertices[0].color, Vec3::splat(0.5));
        assert!(parse("v 0 0 0\nf 1 2 3\n", &[]).is_err());
        assert!(parse("v 0 0\n", &[]).is_err());
        assert!(parse("", &[]).is_err());
    }
}
