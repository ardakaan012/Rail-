//! Optional multithreaded raster stage with persistent workers.
//!
//! Per frame: the renderer's `FrameData` is moved (not copied) into a shared
//! slot, workers and the main thread claim framebuffer bands from an atomic
//! counter until none are left, then the data is moved back. Two `Barrier`s
//! fence the frame. No allocation, no thread spawn, no channels per frame,
//! and only safe Rust (`Mutex` per band, `RwLock` for the frame data).

use crate::framebuffer::{lock_band, Band, Framebuffer};
use crate::palette::Palette;
use crate::pipeline::{FrameData, Renderer};
use crate::raster::raster_band;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Barrier, Mutex, RwLock};
use std::thread::JoinHandle;

type Slot = Option<(FrameData, Option<Palette>)>;

struct Shared {
    frame: RwLock<Slot>,
    bands: Arc<[Mutex<Band>]>,
    next: AtomicUsize,
    start: Barrier,
    end: Barrier,
    quit: AtomicBool,
}

pub struct RasterPool {
    shared: Arc<Shared>,
    workers: Vec<JoinHandle<()>>,
}

fn work(sh: &Shared) {
    let guard = sh.frame.read().unwrap_or_else(|e| e.into_inner());
    let Some((fd, pal)) = guard.as_ref() else { return };
    loop {
        let i = sh.next.fetch_add(1, Ordering::Relaxed);
        if i >= sh.bands.len() {
            break;
        }
        let mut b = lock_band(&sh.bands[i]);
        raster_band(fd, &mut b, pal.as_ref());
    }
}

impl RasterPool {
    /// Spawn `workers` threads (the calling thread also rasterizes).
    /// Use a framebuffer with several bands per thread for load balancing.
    pub fn new(workers: usize, fb: &Framebuffer) -> Self {
        let shared = Arc::new(Shared {
            frame: RwLock::new(None),
            bands: fb.bands().clone(),
            next: AtomicUsize::new(0),
            start: Barrier::new(workers + 1),
            end: Barrier::new(workers + 1),
            quit: AtomicBool::new(false),
        });
        let workers = (0..workers)
            .map(|i| {
                let sh = shared.clone();
                std::thread::Builder::new()
                    .name(format!("rail-raster-{i}"))
                    .spawn(move || loop {
                        sh.start.wait();
                        if sh.quit.load(Ordering::Acquire) {
                            break;
                        }
                        work(&sh);
                        sh.end.wait();
                    })
                    .expect("spawn raster worker")
            })
            .collect();
        Self { shared, workers }
    }

    pub fn threads(&self) -> usize {
        self.workers.len() + 1
    }

    /// Rasterize the renderer's current frame into the framebuffer the pool was built with.
    pub fn flush(&self, r: &mut Renderer) {
        let fd = r.take_frame();
        let pal = r.palette.take();
        *self.shared.frame.write().unwrap_or_else(|e| e.into_inner()) = Some((fd, pal));
        self.shared.next.store(0, Ordering::Relaxed);
        self.shared.start.wait();
        work(&self.shared);
        self.shared.end.wait();
        let slot = self.shared.frame.write().unwrap_or_else(|e| e.into_inner()).take();
        if let Some((fd, pal)) = slot {
            r.restore_frame(fd);
            r.palette = pal;
        }
    }
}

impl Drop for RasterPool {
    fn drop(&mut self) {
        self.shared.quit.store(true, Ordering::Release);
        self.shared.start.wait();
        for w in self.workers.drain(..) {
            let _ = w.join();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{FrameParams, Mesh, RendererConfig, Shading};
    use rail_math::{Mat4, Vec3};

    #[test]
    fn pool_output_matches_single_thread() {
        let render = |threads: Option<usize>| {
            let mut fb = Framebuffer::new(200, 120, 12);
            let mut r = Renderer::new(RendererConfig::default());
            let pool = threads.map(|t| RasterPool::new(t, &fb));
            let view = Mat4::look_at_rh(Vec3::new(3.0, 4.0, 9.0), Vec3::ZERO, Vec3::Y);
            let proj = Mat4::perspective_rh(1.0, 200.0 / 120.0, 0.05, 100.0);
            let mut out = Vec::new();
            for frame in 0..3 {
                r.begin_frame(&view, &proj, FrameParams { width: 200, height: 120, ..Default::default() });
                r.draw_mesh(&Mesh::grid(20.0, 20.0, 10, 10, Vec3::splat(0.5)), &Mat4::IDENTITY, Vec3::ONE, Shading::Vertex);
                for i in 0..30 {
                    let m = Mat4::translation(Vec3::new((i % 6) as f32 - 3.0, 0.5 + frame as f32 * 0.1, (i / 6) as f32 - 2.0));
                    r.draw_mesh(&Mesh::color_cube(0.4), &m, Vec3::ONE, Shading::Flat);
                }
                match &pool {
                    Some(p) => p.flush(&mut r),
                    None => r.flush(&mut fb),
                }
                assert!(r.frame.tris.capacity() > 0, "frame data returned");
            }
            for y in 0..120 {
                for x in 0..200 {
                    out.push(fb.pixel(x, y));
                }
            }
            out
        };
        let single = render(None);
        assert_eq!(single, render(Some(1)));
        assert_eq!(single, render(Some(3)));
    }
}
