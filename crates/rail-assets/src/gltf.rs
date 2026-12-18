//! glTF 2.0 importer (`.gltf` with embedded base64 or external buffers, and
//! binary `.glb`). Walks the default scene, applies node transforms and
//! flattens every triangle primitive into one `Mesh`: positions, normals
//! (or flat), `COLOR_0` × material `baseColorFactor`. Textures, skins and
//! animations are not imported in this version.

use crate::value::{parse_json, Value};
use rail_math::{Mat4, Quat, Vec3, Vec4};
use rail_render::{Mesh, Vertex};

struct Doc<'a> {
    json: Value,
    buffers: Vec<std::borrow::Cow<'a, [u8]>>,
}

fn base64(s: &str) -> Result<Vec<u8>, String> {
    let mut out = Vec::with_capacity(s.len() * 3 / 4);
    let (mut acc, mut n) = (0u32, 0);
    for c in s.bytes() {
        let v = match c {
            b'A'..=b'Z' => c - b'A',
            b'a'..=b'z' => c - b'a' + 26,
            b'0'..=b'9' => c - b'0' + 52,
            b'+' | b'-' => 62,
            b'/' | b'_' => 63,
            b'=' | b'\n' | b'\r' | b' ' => continue,
            _ => return Err("gltf: bad base64".into()),
        } as u32;
        acc = acc << 6 | v;
        n += 6;
        if n >= 8 {
            n -= 8;
            out.push((acc >> n) as u8);
        }
    }
    Ok(out)
}

/// Import from bytes. `external` resolves relative buffer URIs (`None` to refuse).
pub fn import(data: &[u8], external: &mut dyn FnMut(&str) -> Option<Vec<u8>>) -> Result<Mesh, String> {
    let (json, bin): (&[u8], Option<&[u8]>) = if data.starts_with(b"glTF") {
        if data.len() < 20 {
            return Err("glb: truncated".into());
        }
        let rd = |o: usize| u32::from_le_bytes([data[o], data[o + 1], data[o + 2], data[o + 3]]) as usize;
        if rd(4) != 2 {
            return Err("glb: only version 2 is supported".into());
        }
        let jl = rd(12);
        let json = data.get(20..20 + jl).ok_or("glb: truncated JSON chunk")?;
        let mut bin = None;
        let p = 20 + jl;
        if p + 8 <= data.len() && &data[p + 4..p + 8] == b"BIN\0" {
            bin = Some(data.get(p + 8..p + 8 + rd(p)).ok_or("glb: truncated BIN chunk")?);
        }
        (json, bin)
    } else {
        (data, None)
    };
    let json = parse_json(json).map_err(|e| format!("gltf JSON {e}"))?;
    let mut buffers = Vec::new();
    for (i, b) in json.get("buffers").map(|b| b.items()).unwrap_or(&[]).iter().enumerate() {
        let bytes: std::borrow::Cow<[u8]> = match b.get("uri").and_then(|u| u.as_str()) {
            Some(uri) if uri.starts_with("data:") => {
                let (_, b64) = uri.split_once(";base64,").ok_or("gltf: unsupported data URI")?;
                base64(b64)?.into()
            }
            Some(uri) => external(uri).ok_or_else(|| format!("gltf: cannot read buffer '{uri}'"))?.into(),
            None if i == 0 => bin.ok_or("gltf: buffer 0 has no uri and no GLB BIN chunk")?.into(),
            None => return Err("gltf: buffer without uri".into()),
        };
        buffers.push(bytes);
    }
    let doc = Doc { json, buffers };
    let mut mesh = Mesh::new();
    let scene_idx = doc.json.get("scene").and_then(|v| v.as_usize()).unwrap_or(0);
    let roots: Vec<usize> = match doc.json.get("scenes").map(|s| s.items()).and_then(|s| s.get(scene_idx)) {
        Some(sc) => sc.get("nodes").map(|n| n.items().iter().filter_map(|v| v.as_usize()).collect()).unwrap_or_default(),
        // No scenes: every node is treated as a root.
        None => (0..doc.json.get("nodes").map(|n| n.items().len()).unwrap_or(0)).collect(),
    };
    for r in roots {
        walk(&doc, r, Mat4::IDENTITY, &mut mesh, 0)?;
    }
    if mesh.indices.is_empty() {
        return Err("gltf: no triangles found".into());
    }
    Ok(mesh.finish())
}

fn node_matrix(n: &Value) -> Mat4 {
    if let Some(m) = n.get("matrix").and_then(|m| m.floats::<16>()) {
        let c = |i: usize| Vec4::new(m[i * 4], m[i * 4 + 1], m[i * 4 + 2], m[i * 4 + 3]);
        return Mat4::from_cols(c(0), c(1), c(2), c(3));
    }
    let t = n.get("translation").and_then(|v| v.floats::<3>()).map(|v| Vec3::new(v[0], v[1], v[2])).unwrap_or(Vec3::ZERO);
    let r = n.get("rotation").and_then(|v| v.floats::<4>()).map(|q| Quat::new(q[0], q[1], q[2], q[3])).unwrap_or(Quat::IDENTITY);
    let s = n.get("scale").and_then(|v| v.floats::<3>()).map(|v| Vec3::new(v[0], v[1], v[2])).unwrap_or(Vec3::ONE);
    Mat4::from_trs(t, r, s)
}

fn walk(doc: &Doc, idx: usize, parent: Mat4, out: &mut Mesh, depth: usize) -> Result<(), String> {
    if depth > 64 {
        return Err("gltf: node hierarchy too deep (cycle?)".into());
    }
    let node = doc.json.get("nodes").and_then(|n| n.items().get(idx)).ok_or("gltf: bad node index")?;
    let m = parent * node_matrix(node);
    if let Some(mi) = node.get("mesh").and_then(|v| v.as_usize()) {
        let me = doc.json.get("meshes").and_then(|v| v.items().get(mi)).ok_or("gltf: bad mesh index")?;
        for prim in me.get("primitives").map(|p| p.items()).unwrap_or(&[]) {
            primitive(doc, prim, &m, out)?;
        }
    }
    for c in node.get("children").map(|c| c.items()).unwrap_or(&[]) {
        walk(doc, c.as_usize().ok_or("gltf: bad child index")?, m, out, depth + 1)?;
    }
    Ok(())
}

/// Read accessor `i` as `comps`-wide float rows (normalized ints → 0..1 / -1..1).
fn accessor(doc: &Doc, i: usize) -> Result<(Vec<f32>, usize), String> {
    let a = doc.json.get("accessors").and_then(|v| v.items().get(i)).ok_or("gltf: bad accessor index")?;
    let count = a.get("count").and_then(|v| v.as_usize()).ok_or("gltf: accessor without count")?;
    let comps = match a.get("type").and_then(|v| v.as_str()) {
        Some("SCALAR") => 1,
        Some("VEC2") => 2,
        Some("VEC3") => 3,
        Some("VEC4") => 4,
        Some("MAT4") => 16,
        t => return Err(format!("gltf: unsupported accessor type {t:?}")),
    };
    let ct = a.get("componentType").and_then(|v| v.as_u32()).ok_or("gltf: accessor without componentType")?;
    let norm = a.get("normalized").and_then(|v| v.as_bool()).unwrap_or(false);
    let csize = match ct {
        5120 | 5121 => 1,
        5122 | 5123 => 2,
        5125 | 5126 => 4,
        _ => return Err(format!("gltf: bad componentType {ct}")),
    };
    let mut out = vec![0.0f32; count * comps];
    let Some(bv_i) = a.get("bufferView").and_then(|v| v.as_usize()) else {
        return Ok((out, comps)); // all zeros per spec (sparse not supported)
    };
    let bv = doc.json.get("bufferViews").and_then(|v| v.items().get(bv_i)).ok_or("gltf: bad bufferView")?;
    let buf = doc.buffers.get(bv.get("buffer").and_then(|v| v.as_usize()).unwrap_or(0)).ok_or("gltf: bad buffer")?;
    let off = bv.get("byteOffset").and_then(|v| v.as_usize()).unwrap_or(0) + a.get("byteOffset").and_then(|v| v.as_usize()).unwrap_or(0);
    let stride = bv.get("byteStride").and_then(|v| v.as_usize()).unwrap_or(comps * csize);
    for e in 0..count {
        for c in 0..comps {
            let p = off + e * stride + c * csize;
            let b = buf.get(p..p + csize).ok_or("gltf: accessor reads past buffer end")?;
            out[e * comps + c] = match ct {
                5126 => f32::from_le_bytes([b[0], b[1], b[2], b[3]]),
                5121 if norm => b[0] as f32 / 255.0,
                5121 => b[0] as f32,
                5120 if norm => (b[0] as i8 as f32 / 127.0).max(-1.0),
                5120 => b[0] as i8 as f32,
                5123 if norm => u16::from_le_bytes([b[0], b[1]]) as f32 / 65535.0,
                5123 => u16::from_le_bytes([b[0], b[1]]) as f32,
                5122 if norm => (i16::from_le_bytes([b[0], b[1]]) as f32 / 32767.0).max(-1.0),
                5122 => i16::from_le_bytes([b[0], b[1]]) as f32,
                _ => u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as f32,
            };
        }
    }
    Ok((out, comps))
}

fn primitive(doc: &Doc, prim: &Value, m: &Mat4, out: &mut Mesh) -> Result<(), String> {
    if prim.get("mode").and_then(|v| v.as_u32()).unwrap_or(4) != 4 {
        return Ok(()); // points/lines/strips skipped
    }
    let attrs = prim.get("attributes").ok_or("gltf: primitive without attributes")?;
    let (pos, pc) = accessor(doc, attrs.get("POSITION").and_then(|v| v.as_usize()).ok_or("gltf: primitive without POSITION")?)?;
    if pc != 3 {
        return Err("gltf: POSITION must be VEC3".into());
    }
    let n = pos.len() / 3;
    let normals = match attrs.get("NORMAL").and_then(|v| v.as_usize()) {
        Some(i) => Some(accessor(doc, i)?.0),
        None => None,
    };
    let colors = match attrs.get("COLOR_0").and_then(|v| v.as_usize()) {
        Some(i) => Some(accessor(doc, i)?),
        None => None,
    };
    let mut base = Vec3::ONE;
    if let Some(mat) = prim.get("material").and_then(|v| v.as_usize()).and_then(|i| doc.json.get("materials").and_then(|v| v.items().get(i).cloned())) {
        if let Some(f) = mat.get("pbrMetallicRoughness").and_then(|p| p.get("baseColorFactor")).and_then(|v| v.floats::<4>()) {
            base = Vec3::new(f[0], f[1], f[2]);
        }
    }
    let indices: Vec<u32> = match prim.get("indices").and_then(|v| v.as_usize()) {
        Some(i) => accessor(doc, i)?.0.iter().map(|&v| v as u32).collect(),
        None => (0..n as u32).collect(),
    };
    // Normal matrix: inverse-transpose is approximated by the upper 3x3 then
    // renormalized (exact for rotation + uniform scale).
    let vtx = |i: usize| Vec3::new(pos[i * 3], pos[i * 3 + 1], pos[i * 3 + 2]);
    for tri in indices.chunks_exact(3) {
        let ids = [tri[0] as usize, tri[1] as usize, tri[2] as usize];
        if ids.iter().any(|&i| i >= n) {
            return Err("gltf: index out of range".into());
        }
        let p = ids.map(|i| m.transform_point(vtx(i)));
        let flat = (p[1] - p[0]).cross(p[2] - p[0]).normalize_or_zero();
        let b = out.vertices.len() as u32;
        for (k, &i) in ids.iter().enumerate() {
            let normal = match &normals {
                Some(nv) => m.transform_vector(Vec3::new(nv[i * 3], nv[i * 3 + 1], nv[i * 3 + 2])).normalize_or_zero(),
                None => flat,
            };
            let color = match &colors {
                Some((c, cc)) if *cc >= 3 => Vec3::new(c[i * cc], c[i * cc + 1], c[i * cc + 2]).mul_elem(base),
                _ => base,
            };
            out.vertices.push(Vertex { pos: p[k], normal, color });
        }
        out.indices.extend_from_slice(&[b, b + 1, b + 2]);
    }
    Ok(())
}

/// Load `.gltf` / `.glb` from disk (external buffers relative to the file).
pub fn load(path: &str) -> Result<Mesh, String> {
    let data = std::fs::read(path).map_err(|e| format!("{path}: {e}"))?;
    let dir = std::path::Path::new(path).parent().unwrap_or(std::path::Path::new(".")).to_path_buf();
    import(&data, &mut |uri| {
        if uri.contains("..") || uri.contains(':') {
            return None; // stay inside the asset folder
        }
        std::fs::read(dir.join(uri)).ok()
    })
    .map_err(|e| format!("{path}: {e}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn b64(d: &[u8]) -> String {
        const T: &[u8; 64] = b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789+/";
        let mut s = String::new();
        for c in d.chunks(3) {
            let n = (c[0] as u32) << 16 | (*c.get(1).unwrap_or(&0) as u32) << 8 | *c.get(2).unwrap_or(&0) as u32;
            for k in 0..4 {
                if k <= c.len() {
                    s.push(T[(n >> (18 - 6 * k) & 63) as usize] as char);
                } else {
                    s.push('=');
                }
            }
        }
        s
    }

    /// One triangle, u16 indices, translated node under a scaled parent.
    fn tri_buffer() -> Vec<u8> {
        let mut b = Vec::new();
        for v in [0.0f32, 0.0, 0.0, 1.0, 0.0, 0.0, 0.0, 1.0, 0.0] {
            b.extend_from_slice(&v.to_le_bytes());
        }
        for i in [0u16, 1, 2, 0] {
            b.extend_from_slice(&i.to_le_bytes());
        }
        b
    }

    fn json(uri: Option<&str>) -> String {
        let uri = uri.map(|u| format!(r#""uri":"{u}","#)).unwrap_or_default();
        format!(
            r#"{{"asset":{{"version":"2.0"}},"scene":0,"scenes":[{{"nodes":[0]}}],
            "nodes":[{{"scale":[2,2,2],"children":[1]}},{{"mesh":0,"translation":[1,0,0]}}],
            "meshes":[{{"primitives":[{{"attributes":{{"POSITION":0}},"indices":1,"material":0}}]}}],
            "materials":[{{"pbrMetallicRoughness":{{"baseColorFactor":[1,0.5,0.25,1]}}}}],
            "buffers":[{{{uri}"byteLength":44}}],
            "bufferViews":[{{"buffer":0,"byteLength":36}},{{"buffer":0,"byteOffset":36,"byteLength":6}}],
            "accessors":[{{"bufferView":0,"componentType":5126,"count":3,"type":"VEC3"}},
                         {{"bufferView":1,"componentType":5123,"count":3,"type":"SCALAR"}}]}}"#
        )
    }

    fn check(m: &Mesh) {
        assert_eq!(m.tri_count(), 1);
        assert_eq!(m.vertices[0].pos, Vec3::new(2.0, 0.0, 0.0));
        assert_eq!(m.vertices[1].pos, Vec3::new(4.0, 0.0, 0.0));
        assert_eq!(m.vertices[2].pos, Vec3::new(2.0, 2.0, 0.0));
        assert_eq!(m.vertices[0].color, Vec3::new(1.0, 0.5, 0.25));
        assert!((m.vertices[0].normal.z - 1.0).abs() < 1e-6);
    }

    #[test]
    fn embedded_base64_gltf() {
        let uri = format!("data:application/octet-stream;base64,{}", b64(&tri_buffer()));
        let m = import(json(Some(&uri)).as_bytes(), &mut |_| None).unwrap();
        check(&m);
    }

    #[test]
    fn external_buffer_gltf() {
        let m = import(json(Some("tri.bin")).as_bytes(), &mut |u| (u == "tri.bin").then(tri_buffer)).unwrap();
        check(&m);
        assert!(import(json(Some("missing.bin")).as_bytes(), &mut |_| None).is_err());
    }

    #[test]
    fn binary_glb() {
        let mut j = json(None).into_bytes();
        while j.len() % 4 != 0 {
            j.push(b' ');
        }
        let mut bin = tri_buffer();
        while bin.len() % 4 != 0 {
            bin.push(0);
        }
        let mut g = Vec::new();
        g.extend_from_slice(b"glTF");
        g.extend_from_slice(&2u32.to_le_bytes());
        g.extend_from_slice(&((12 + 8 + j.len() + 8 + bin.len()) as u32).to_le_bytes());
        g.extend_from_slice(&(j.len() as u32).to_le_bytes());
        g.extend_from_slice(b"JSON");
        g.extend_from_slice(&j);
        g.extend_from_slice(&(bin.len() as u32).to_le_bytes());
        g.extend_from_slice(b"BIN\0");
        g.extend_from_slice(&bin);
        check(&import(&g, &mut |_| None).unwrap());
    }
}
