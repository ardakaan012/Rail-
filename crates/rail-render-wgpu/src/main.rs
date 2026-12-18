//! rail-wgpu-check: renders the same test scene with the software backend and
//! the wgpu backend, reports timings and the pixel difference, and writes
//! both images (`wgpu_soft.png`, `wgpu_gpu.png`).
#![forbid(unsafe_code)]

use rail_math::{Mat4, Vec2, Vec3};
use rail_raster::SoftBackend;
use rail_render::{DrawList, FrameDesc, MeshStore, RenderBackend, Shading, VisibilityMask};
use rail_render::mesh::Mesh;
use rail_render_wgpu::WgpuBackend;
use std::time::Instant;

const W: usize = 640;
const H: usize = 360;

fn scene(meshes: &mut MeshStore, list: &mut DrawList) {
    let ground = meshes.add(Mesh::grid(40.0, 40.0, 20, 20, Vec3::new(0.35, 0.4, 0.3)));
    let cube = meshes.add(Mesh::color_cube(0.5));
    let ball = meshes.add(Mesh::sphere(0.7, 10, 16, Vec3::new(0.8, 0.5, 0.3)));
    list.mesh(ground, Mat4::IDENTITY, Vec3::ONE, Shading::Flat);
    for i in 0..60 {
        let a = i as f32 * 0.7;
        let r = 2.0 + i as f32 * 0.3;
        let m = Mat4::translation(Vec3::new(a.cos() * r, 0.5, a.sin() * r)) * Mat4::rotation_y(a);
        list.mesh(if i % 3 == 0 { ball } else { cube }, m, Vec3::ONE, Shading::Flat);
    }
}

fn main() {
    let mut meshes = MeshStore::new();
    let mut list = DrawList::with_capacity(256);
    scene(&mut meshes, &mut list);
    let eye = Vec3::new(0.0, 9.0, 14.0);
    let frame = FrameDesc {
        view: Mat4::look_at_rh(eye, Vec3::ZERO, Vec3::Y),
        proj: Mat4::perspective_rh(60f32.to_radians(), W as f32 / H as f32, 0.1, 80.0),
        clear_color: 0x202830,
        fog_color: Vec3::new(0.125, 0.157, 0.188),
        fog_start: 12.0,
        fog_end: 30.0,
        visibility: Some(VisibilityMask {
            origin: Vec2::ZERO,
            dir: Vec2::new(0.0, 1.0),
            cos_half_angle: 50f32.to_radians().cos(),
            range: 18.0,
            near_radius: 3.0,
            dim: 0.3,
        }),
        dither: false,
    };

    let mut soft = SoftBackend::new(W, H, 1);
    let mut gpu = match WgpuBackend::new(W as u32, H as u32) {
        Ok(g) => g,
        Err(e) => {
            eprintln!("wgpu backend unavailable: {e}");
            std::process::exit(1);
        }
    };
    println!("GPU adapter: {}", gpu.adapter_name());
    let mut a = vec![0u32; W * H];
    let mut b = vec![0u32; W * H];

    let bench = |be: &mut dyn RenderBackend, out: &mut [u32]| {
        be.resize(W, H);
        for _ in 0..10 {
            be.render(&frame, &meshes, &list);
        }
        let t = Instant::now();
        let n = 100;
        for _ in 0..n {
            be.render(&frame, &meshes, &list);
        }
        let ms = t.elapsed().as_secs_f64() * 1000.0 / n as f64;
        be.read_pixels(out, W, H);
        ms
    };
    let ms_soft = bench(&mut soft, &mut a);
    let ms_gpu = bench(&mut gpu, &mut b);

    let mut diff = 0usize;
    for (p, q) in a.iter().zip(&b) {
        let d = |s: u32| ((p >> s) & 0xff).abs_diff((q >> s) & 0xff);
        if d(16).max(d(8)).max(d(0)) > 24 {
            diff += 1;
        }
    }
    let pct = diff as f64 * 100.0 / (W * H) as f64;
    println!("software: {ms_soft:.3} ms/frame   wgpu (incl. readback): {ms_gpu:.3} ms/frame");
    println!("pixels differing by more than 24/255: {pct:.2}%");
    let _ = rail_assets::png::write("wgpu_soft.png", &a, W, H);
    let _ = rail_assets::png::write("wgpu_gpu.png", &b, W, H);
    println!("wrote wgpu_soft.png and wgpu_gpu.png");
    if pct > 5.0 {
        eprintln!("FAIL: backends disagree");
        std::process::exit(2);
    }
    println!("OK");
}
