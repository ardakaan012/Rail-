//! rail-render-wgpu: render backend #2 for strong PCs (Vulkan, DX12, Metal, GL
//! through wgpu 31).
//!
//! Design (v1): the engine's CPU geometry stage (transform, lighting, frustum
//! and backface culling, near/guard-band clipping, per-triangle visibility
//! classification) runs as usual; the GPU does rasterization, depth test,
//! perspective-correct color, per-pixel fog and the per-pixel visibility mask.
//! All per-frame parameters travel in vertex attributes, so there are no bind
//! groups or uniforms (`layout: None`). The frame renders offscreen and is
//! read back, which keeps the backend window-agnostic (works with the current
//! minifb platform layer); 2D is drawn on the CPU over the read-back image.
//! A direct-to-surface path comes with the winit platform backend.
#![forbid(unsafe_code)]

use rail_raster::{draw_sprites, lock_band, replay, FrameParams, Framebuffer, Renderer, RendererConfig, ScreenVert, TRI_VIS_PIXEL};
use rail_render::{BackendInfo, BackendStats, DrawList, Frame2D, FrameDesc, MeshStore, RenderBackend, SpriteList, TextureStore};
use std::future::Future;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::task::{Context, Poll, Wake, Waker};

const SHADER: &str = r#"
struct VIn {
    @location(0) pos: vec4<f32>,
    @location(1) color: vec3<f32>,
    @location(2) fog: f32,
    @location(3) wxz: vec2<f32>,
    @location(4) m0: vec4<f32>,
    @location(5) m1: vec4<f32>,
    @location(6) fogc: vec4<f32>,
};
struct VOut {
    @builtin(position) pos: vec4<f32>,
    @location(0) color: vec3<f32>,
    @location(1) fog: f32,
    @location(2) wxz: vec2<f32>,
    @location(3) @interpolate(flat) m0: vec4<f32>,
    @location(4) @interpolate(flat) m1: vec4<f32>,
    @location(5) @interpolate(flat) fogc: vec4<f32>,
};
@vertex fn vs(v: VIn) -> VOut {
    var o: VOut;
    o.pos = v.pos; o.color = v.color; o.fog = v.fog; o.wxz = v.wxz;
    o.m0 = v.m0; o.m1 = v.m1; o.fogc = v.fogc;
    return o;
}
@fragment fn fs(i: VOut) -> @location(0) vec4<f32> {
    var c = i.color;
    if (i.fogc.w > 0.5) {
        let d = i.wxz - i.m0.xy;
        let d2 = dot(d, d);
        let vis = d2 <= i.m1.z * i.m1.z || (d2 <= i.m1.y * i.m1.y && dot(d, i.m0.zw) >= i.m1.x * sqrt(d2));
        if (!vis) { c = c * i.m1.w; }
    }
    c = mix(c, i.fogc.xyz, clamp(i.fog, 0.0, 1.0));
    return vec4<f32>(c, 1.0);
}
"#;

/// Floats per vertex: pos4 color3 fog1 wxz2 m0:4 m1:4 fogc4.
const VF: usize = 22;
const STRIDE: u64 = (VF * 4) as u64;

/// Minimal executor for wgpu's futures (safe std `Wake`, no extra crate).
fn block_on<F: Future>(f: F) -> F::Output {
    struct ThreadWaker(std::thread::Thread);
    impl Wake for ThreadWaker {
        fn wake(self: Arc<Self>) {
            self.0.unpark();
        }
    }
    let mut f = std::pin::pin!(f);
    let waker = Waker::from(Arc::new(ThreadWaker(std::thread::current())));
    let mut cx = Context::from_waker(&waker);
    loop {
        if let Poll::Ready(v) = f.as_mut().poll(&mut cx) {
            return v;
        }
        std::thread::park();
    }
}

pub struct WgpuBackend {
    device: wgpu::Device,
    queue: wgpu::Queue,
    pipeline: wgpu::RenderPipeline,
    color: wgpu::Texture,
    color_view: wgpu::TextureView,
    depth_view: wgpu::TextureView,
    vbuf: wgpu::Buffer,
    vbuf_cap: u64,
    readback: wgpu::Buffer,
    w: u32,
    h: u32,
    max_w: u32,
    max_h: u32,
    padded_row: u32,
    /// CPU geometry stage (shared with the software backend).
    geo: Renderer,
    staging: Vec<u8>,
    /// Read-back image (+ CPU 2D overlay).
    cpu: Framebuffer,
    xmap: Vec<u32>,
    stats: BackendStats,
    adapter_name: String,
}

#[derive(Debug)]
pub enum WgpuInitError {
    NoAdapter(String),
    Device(String),
}

impl std::fmt::Display for WgpuInitError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            WgpuInitError::NoAdapter(e) => write!(f, "no GPU adapter: {e}"),
            WgpuInitError::Device(e) => write!(f, "GPU device request failed: {e}"),
        }
    }
}

fn padded_row(w: u32) -> u32 {
    (w * 4).div_ceil(256) * 256
}

impl WgpuBackend {
    /// Create the backend for up to `max_w x max_h` internal pixels.
    pub fn new(max_w: u32, max_h: u32) -> Result<Self, WgpuInitError> {
        let instance = wgpu::Instance::default();
        let adapter = block_on(instance.request_adapter(&wgpu::RequestAdapterOptions {
            power_preference: wgpu::PowerPreference::HighPerformance,
            ..Default::default()
        }))
        .map_err(|e| WgpuInitError::NoAdapter(format!("{e:?}")))?;
        let adapter_name = adapter.get_info().name;
        let (device, queue) = block_on(adapter.request_device(&wgpu::DeviceDescriptor {
            label: Some("rail"),
            required_limits: wgpu::Limits::downlevel_defaults(),
            ..Default::default()
        }))
        .map_err(|e| WgpuInitError::Device(format!("{e:?}")))?;

        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("rail-shader"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let attrs = [
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 0, shader_location: 0 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x3, offset: 16, shader_location: 1 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32, offset: 28, shader_location: 2 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x2, offset: 32, shader_location: 3 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 40, shader_location: 4 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 56, shader_location: 5 },
            wgpu::VertexAttribute { format: wgpu::VertexFormat::Float32x4, offset: 72, shader_location: 6 },
        ];
        let buffers = [Some(wgpu::VertexBufferLayout { array_stride: STRIDE, step_mode: wgpu::VertexStepMode::Vertex, attributes: &attrs })];
        let targets = [Some(wgpu::ColorTargetState {
            format: wgpu::TextureFormat::Rgba8Unorm,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })];
        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("rail-pipeline"),
            layout: None,
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs"),
                compilation_options: Default::default(),
                buffers: &buffers,
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: wgpu::TextureFormat::Depth32Float,
                depth_write_enabled: Some(true),
                depth_compare: Some(wgpu::CompareFunction::Less),
                stencil: Default::default(),
                bias: Default::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs"),
                compilation_options: Default::default(),
                targets: &targets,
            }),
            multiview_mask: None,
            cache: None,
        });
        let size = wgpu::Extent3d { width: max_w, height: max_h, depth_or_array_layers: 1 };
        let color = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rail-color"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let depth = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rail-depth"),
            size,
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Depth32Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT,
            view_formats: &[],
            texture_binding_view_dimension: None,
        });
        let color_view = color.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_view = depth.create_view(&wgpu::TextureViewDescriptor::default());
        let pr = padded_row(max_w);
        let readback = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rail-readback"),
            size: (pr * max_h) as u64,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let cfg = RendererConfig::default();
        let vbuf_cap = (cfg.max_tris as u64 * 3 + cfg.max_points as u64 * 6) * STRIDE;
        let vbuf = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("rail-vertices"),
            size: vbuf_cap,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        Ok(Self {
            device,
            queue,
            pipeline,
            color,
            color_view,
            depth_view,
            vbuf,
            vbuf_cap,
            readback,
            w: max_w,
            h: max_h,
            max_w,
            max_h,
            padded_row: pr,
            geo: Renderer::new(cfg),
            staging: Vec::with_capacity(vbuf_cap as usize),
            cpu: Framebuffer::new(max_w as usize, max_h as usize, 1),
            xmap: vec![0; max_w as usize * 4],
            stats: BackendStats::default(),
            adapter_name,
        })
    }

    pub fn adapter_name(&self) -> &str {
        &self.adapter_name
    }

    fn push_vertex(&mut self, v: &ScreenVert, fog: (f32, f32, [f32; 3]), mask: Option<&rail_render::VisibilityMask>) {
        let (w, h) = (self.w as f32, self.h as f32);
        let wv = 1.0 / v.iw;
        let nx = v.x / w * 2.0 - 1.0;
        let ny = 1.0 - v.y / h * 2.0;
        let (fs, inv_range, fc) = fog;
        let (m0, m1, on) = match mask {
            Some(m) => ([m.origin.x, m.origin.y, m.dir.x, m.dir.y], [m.cos_half_angle, m.range, m.near_radius, m.dim], 1.0),
            None => ([0.0; 4], [0.0; 4], 0.0),
        };
        let f = [
            nx * wv, ny * wv, v.z * wv, wv,
            v.r * wv, v.g * wv, v.b * wv,
            (wv - fs) * inv_range,
            v.wx * wv, v.wz * wv,
            m0[0], m0[1], m0[2], m0[3],
            m1[0], m1[1], m1[2], m1[3],
            fc[0], fc[1], fc[2], on,
        ];
        for x in f {
            self.staging.extend_from_slice(&x.to_le_bytes());
        }
    }
}

impl RenderBackend for WgpuBackend {
    fn info(&self) -> BackendInfo {
        BackendInfo { name: "wgpu", gpu: true, threads: 1 }
    }

    fn resize(&mut self, width: usize, height: usize) {
        self.w = (width as u32).clamp(1, self.max_w);
        self.h = (height as u32).clamp(1, self.max_h);
        self.cpu.set_size(self.w as usize, self.h as usize);
    }

    fn size(&self) -> (usize, usize) {
        (self.w as usize, self.h as usize)
    }

    fn render(&mut self, f: &FrameDesc, meshes: &MeshStore, list: &DrawList) {
        // 1. CPU geometry stage into screen triangles.
        let params = FrameParams {
            width: self.w as usize,
            height: self.h as usize,
            clear_color: f.clear_color,
            fog_color: f.fog_color,
            fog_start: f.fog_start,
            fog_end: f.fog_end,
            visibility: f.visibility,
            dither: false,
        };
        self.geo.begin_frame(&f.view, &f.proj, params);
        replay(&mut self.geo, meshes, list);
        // 2. Screen triangles -> GPU vertices (reused staging buffer).
        self.staging.clear();
        let fog = (f.fog_start, 1.0 / (f.fog_end - f.fog_start).max(1e-3), [f.fog_color.x, f.fog_color.y, f.fog_color.z]);
        let tris = std::mem::take(&mut self.geo.frame.tris);
        for t in &tris {
            let mask = if t.flags & TRI_VIS_PIXEL != 0 { f.visibility.as_ref() } else { None };
            for v in &t.v {
                self.push_vertex(v, fog, mask);
            }
        }
        self.geo.frame.tris = tris;
        let points = std::mem::take(&mut self.geo.frame.points);
        for p in &points {
            let c = |s: u32| ((p.color >> s) & 0xff) as f32 / 255.0;
            let iw = 1.0;
            let corner = |dx: f32, dy: f32| ScreenVert { x: p.x + dx, y: p.y + dy, z: p.z, iw, r: c(16), g: c(8), b: c(0), wx: 0.0, wz: 0.0 };
            let (a, b, cc, d) = (corner(-p.half, -p.half), corner(p.half, -p.half), corner(p.half, p.half), corner(-p.half, p.half));
            for v in [a, b, cc, a, cc, d] {
                self.push_vertex(&v, (f32::MAX, 0.0, [0.0; 3]), None);
            }
        }
        self.geo.frame.points = points;
        let n_verts = (self.staging.len() / (VF * 4)) as u32;
        let bytes = (self.staging.len() as u64).min(self.vbuf_cap) as usize;
        if bytes > 0 {
            self.queue.write_buffer(&self.vbuf, 0, &self.staging[..bytes]);
        }
        // 3. Draw + copy to the read-back buffer.
        let clear = f.clear_color;
        let cc = |s: u32| ((clear >> s) & 0xff) as f64 / 255.0;
        let mut enc = self.device.create_command_encoder(&wgpu::CommandEncoderDescriptor { label: Some("rail-frame") });
        {
            let color_att = [Some(wgpu::RenderPassColorAttachment {
                view: &self.color_view,
                depth_slice: None,
                resolve_target: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color { r: cc(16), g: cc(8), b: cc(0), a: 1.0 }),
                    store: wgpu::StoreOp::Store,
                },
            })];
            let mut pass = enc.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("rail-pass"),
                color_attachments: &color_att,
                depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                    view: &self.depth_view,
                    depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(1.0), store: wgpu::StoreOp::Store }),
                    stencil_ops: None,
                }),
                timestamp_writes: None,
                occlusion_query_set: None,
                multiview_mask: None,
            });
            pass.set_viewport(0.0, 0.0, self.w as f32, self.h as f32, 0.0, 1.0);
            pass.set_pipeline(&self.pipeline);
            if bytes > 0 {
                pass.set_vertex_buffer(0, self.vbuf.slice(..));
                pass.draw(0..n_verts.min((self.vbuf_cap / STRIDE) as u32), 0..1);
            }
        }
        enc.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo { texture: &self.color, mip_level: 0, origin: wgpu::Origin3d::ZERO, aspect: wgpu::TextureAspect::All },
            wgpu::TexelCopyBufferInfo {
                buffer: &self.readback,
                layout: wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(self.padded_row), rows_per_image: Some(self.h) },
            },
            wgpu::Extent3d { width: self.w, height: self.h, depth_or_array_layers: 1 },
        );
        self.queue.submit(Some(enc.finish()));
        // 4. Read back into the CPU image.
        let done = Arc::new(AtomicBool::new(false));
        let flag = done.clone();
        let slice = self.readback.slice(..);
        slice.map_async(wgpu::MapMode::Read, move |r| flag.store(r.is_ok(), Ordering::Release));
        let _ = self.device.poll(wgpu::PollType::Wait { submission_index: None, timeout: None });
        if done.load(Ordering::Acquire) {
            if let Ok(view) = slice.get_mapped_range() {
                let data: &[u8] = &view;
                let w = self.w as usize;
                let mut band = lock_band(&self.cpu.bands()[0]);
                for y in 0..self.h as usize {
                    let row = &data[y * self.padded_row as usize..][..w * 4];
                    let dst = &mut band.color[y * w..(y + 1) * w];
                    for (d, px) in dst.iter_mut().zip(row.chunks_exact(4)) {
                        *d = (px[0] as u32) << 16 | (px[1] as u32) << 8 | px[2] as u32;
                    }
                }
            }
            self.readback.unmap();
        }
        let s = self.geo.stats;
        self.stats = BackendStats { draws: s.meshes, tris_submitted: s.tris_in, tris_drawn: s.tris_out };
    }

    fn render_2d(&mut self, frame: &Frame2D, textures: &TextureStore, list: &SpriteList) {
        draw_sprites(&mut self.cpu, frame, textures, list);
    }

    fn read_pixels(&mut self, out: &mut [u32], width: usize, height: usize) -> bool {
        if out.len() < width * height || self.xmap.len() < width {
            return false;
        }
        self.cpu.blit_scaled(out, width, height, &mut self.xmap);
        true
    }

    fn stats(&self) -> BackendStats {
        self.stats
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn readback_rows_are_256_aligned() {
        assert_eq!(padded_row(1), 256);
        assert_eq!(padded_row(64), 256);
        assert_eq!(padded_row(65), 512);
        assert_eq!(padded_row(640) % 256, 0);
    }

    #[test]
    fn block_on_runs_ready_and_pending_futures() {
        assert_eq!(block_on(async { 7 }), 7);
        struct YieldOnce(bool);
        impl Future for YieldOnce {
            type Output = u8;
            fn poll(mut self: std::pin::Pin<&mut Self>, cx: &mut Context<'_>) -> Poll<u8> {
                if self.0 {
                    Poll::Ready(3)
                } else {
                    self.0 = true;
                    cx.waker().wake_by_ref();
                    Poll::Pending
                }
            }
        }
        assert_eq!(block_on(YieldOnce(false)), 3);
    }

    #[test]
    fn vertex_layout_matches_stride() {
        assert_eq!(STRIDE, 88);
        assert_eq!(VF, 4 + 3 + 1 + 2 + 4 + 4 + 4);
    }
}
