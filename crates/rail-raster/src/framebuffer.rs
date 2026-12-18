//! Framebuffer split into horizontal bands.
//!
//! Every band owns its color and depth storage, sized once for the maximum
//! resolution. Changing the active resolution (adaptive scaling) only
//! re-partitions rows; it never reallocates. Bands sit behind `Mutex` so a
//! persistent worker pool can rasterize them in parallel with safe Rust.

use std::sync::{Arc, Mutex, MutexGuard};

pub struct Band {
    /// First row (inclusive) in framebuffer coordinates.
    pub y0: usize,
    /// Last row (exclusive).
    pub y1: usize,
    /// Row stride == active framebuffer width.
    pub w: usize,
    pub color: Vec<u32>,
    pub depth: Vec<f32>,
}

impl Band {
    #[inline]
    pub fn rows(&self) -> usize {
        self.y1 - self.y0
    }
    pub fn clear(&mut self, color: u32) {
        let n = self.w * self.rows();
        self.color[..n].fill(color);
        self.depth[..n].fill(1.0);
    }
}

pub struct Framebuffer {
    max_w: usize,
    max_h: usize,
    w: usize,
    h: usize,
    bands: Arc<[Mutex<Band>]>,
}

/// Lock a band; a poisoned lock only means another thread panicked mid-raster,
/// the pixel data is still valid to overwrite.
#[inline]
pub fn lock_band(m: &Mutex<Band>) -> MutexGuard<'_, Band> {
    m.lock().unwrap_or_else(|e| e.into_inner())
}

impl Framebuffer {
    /// Allocate once for `max_w x max_h`, split into `bands` horizontal bands.
    pub fn new(max_w: usize, max_h: usize, bands: usize) -> Self {
        let n = bands.clamp(1, 64);
        let cap_rows = max_h / n + 1;
        let v: Vec<Mutex<Band>> = (0..n)
            .map(|_| {
                Mutex::new(Band {
                    y0: 0,
                    y1: 0,
                    w: max_w,
                    color: vec![0; max_w * cap_rows],
                    depth: vec![1.0; max_w * cap_rows],
                })
            })
            .collect();
        let mut fb = Self { max_w, max_h, w: max_w, h: max_h, bands: v.into() };
        fb.set_size(max_w, max_h);
        fb
    }

    /// Change the active resolution (clamped to the allocated maximum). No allocation.
    pub fn set_size(&mut self, w: usize, h: usize) {
        self.w = w.clamp(1, self.max_w);
        self.h = h.clamp(1, self.max_h);
        let n = self.bands.len();
        for (i, b) in self.bands.iter().enumerate() {
            let mut b = lock_band(b);
            b.y0 = i * self.h / n;
            b.y1 = (i + 1) * self.h / n;
            b.w = self.w;
        }
    }

    #[inline]
    pub fn width(&self) -> usize {
        self.w
    }
    #[inline]
    pub fn height(&self) -> usize {
        self.h
    }
    #[inline]
    pub fn max_size(&self) -> (usize, usize) {
        (self.max_w, self.max_h)
    }
    #[inline]
    pub fn bands(&self) -> &Arc<[Mutex<Band>]> {
        &self.bands
    }

    pub fn clear(&mut self, color: u32) {
        for b in self.bands.iter() {
            lock_band(b).clear(color);
        }
    }

    /// Read a pixel (slow path; tests and screenshots only).
    pub fn pixel(&self, x: usize, y: usize) -> u32 {
        for b in self.bands.iter() {
            let b = lock_band(b);
            if y >= b.y0 && y < b.y1 {
                return b.color[(y - b.y0) * b.w + x];
            }
        }
        0
    }

    pub fn depth_at(&self, x: usize, y: usize) -> f32 {
        for b in self.bands.iter() {
            let b = lock_band(b);
            if y >= b.y0 && y < b.y1 {
                return b.depth[(y - b.y0) * b.w + x];
            }
        }
        1.0
    }

    /// Nearest-neighbour upscale into an output buffer (e.g. the window buffer).
    /// `xmap` is caller-owned scratch of length >= `out_w` (keeps this alloc-free).
    pub fn blit_scaled(&self, out: &mut [u32], out_w: usize, out_h: usize, xmap: &mut [u32]) {
        let (w, h) = (self.w, self.h);
        for (ox, m) in xmap.iter_mut().enumerate().take(out_w) {
            *m = (ox * w / out_w) as u32;
        }
        let mut band_idx = 0;
        let mut guard = lock_band(&self.bands[0]);
        for oy in 0..out_h {
            let sy = oy * h / out_h;
            while sy >= guard.y1 && band_idx + 1 < self.bands.len() {
                drop(guard);
                band_idx += 1;
                guard = lock_band(&self.bands[band_idx]);
            }
            let row = &guard.color[(sy - guard.y0) * guard.w..][..guard.w];
            let dst = &mut out[oy * out_w..][..out_w];
            if w == out_w {
                dst.copy_from_slice(row);
            } else {
                for (d, &m) in dst.iter_mut().zip(xmap.iter()) {
                    *d = row[m as usize];
                }
            }
        }
    }
}
