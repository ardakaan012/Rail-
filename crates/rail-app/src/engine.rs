//! Demo-side engine wrapper: framebuffer + renderer + optional raster pool,
//! output image, quality tier, adaptive resolution and timings.

use rail_core::perf::{QualitySettings, QualityTier, ResolutionScaler};
use rail_core::time::FrameStats;
use rail_raster::{Framebuffer, Palette, RasterPool, Renderer, RendererConfig};

/// Default output (window) size. Programs can pick another with `--window WxH`.
pub const OUT_W: usize = 640;
pub const OUT_H: usize = 360;

#[derive(Default)]
pub struct Timings {
    pub update: FrameStats,
    pub geometry: FrameStats,
    pub raster: FrameStats,
    pub present: FrameStats,
    pub total: FrameStats,
}

pub struct Engine {
    pub fb: Framebuffer,
    pub r: Renderer,
    pool: Option<RasterPool>,
    /// Window-sized output image (internal render is upscaled into it, HUD drawn on top).
    pub out: Vec<u32>,
    /// Output (window) size in pixels.
    pub out_w: usize,
    pub out_h: usize,
    xmap: Vec<u32>,
    pub t: Timings,
    /// Frame profiler: the app loop records update/geometry/raster/present;
    /// scenes can add their own zones (`eng.prof.end("ai", t)`).
    pub prof: rail_core::Profiler,
    pub quality: QualitySettings,
    pub scaler: ResolutionScaler,
    pub cores: usize,
    workers_override: Option<usize>,
    /// Emulate a slower CPU: rasterize each frame N times (benchmarking only).
    pub raster_repeat: u32,
    /// Sum of internal pixel counts, for the average resolution in reports.
    pub px_sum: (f64, u32),
    palette: Option<Palette>,
}

fn round4(x: f32) -> usize {
    ((x as usize) / 4 * 4).max(4)
}

impl Engine {
    /// Engine with the default 640x360 output.
    pub fn new(tier: QualityTier, workers_override: Option<usize>, fixed_res: Option<(usize, usize)>) -> Self {
        Self::with_output(tier, workers_override, fixed_res, (OUT_W, OUT_H))
    }

    /// Engine with a `w x h` output (e.g. 1920x1080). The internal render
    /// resolution is a fraction of it (quality tier + adaptive scaling) or
    /// `fixed_res` (clamped to the output size).
    pub fn with_output(tier: QualityTier, workers_override: Option<usize>, fixed_res: Option<(usize, usize)>, out: (usize, usize)) -> Self {
        let (out_w, out_h) = (out.0.clamp(64, 7680) / 4 * 4, out.1.clamp(64, 4320) / 4 * 4);
        let fixed_res = fixed_res.map(|(w, h)| (w.clamp(4, out_w), h.clamp(4, out_h)));
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get());
        let quality = tier.settings(cores);
        let mut scaler = ResolutionScaler::new(quality.budget_ms, quality.min_scale, quality.max_scale, quality.max_scale);
        if fixed_res.is_some() {
            scaler.enabled = false;
        }
        let mut e = Self {
            fb: Framebuffer::new(out_w, out_h, 1),
            r: Renderer::new(RendererConfig::default()),
            pool: None,
            out: vec![0; out_w * out_h],
            out_w,
            out_h,
            xmap: vec![0; out_w],
            t: Timings::default(),
            prof: rail_core::Profiler::new(),
            quality,
            scaler,
            cores,
            workers_override,
            raster_repeat: 1,
            px_sum: (0.0, 0),
            palette: Some(Palette::default_32()),
        };
        e.rebuild_pool();
        match fixed_res {
            Some((w, h)) => e.fb.set_size(w, h),
            None => e.apply_scale(e.scaler.scale()),
        }
        e
    }

    pub fn workers(&self) -> usize {
        self.workers_override.unwrap_or(self.quality.raster_workers)
    }

    fn rebuild_pool(&mut self) {
        let workers = self.workers();
        let (w, h) = (self.fb.width(), self.fb.height());
        self.pool = None; // join old workers first
        // 4 bands per thread balances uneven scenes; 1 band when single-threaded.
        let bands = if workers == 0 { 1 } else { (workers + 1) * 4 };
        if self.fb.bands().len() != bands {
            self.fb = Framebuffer::new(self.out_w, self.out_h, bands);
            self.fb.set_size(w, h);
        }
        if workers > 0 {
            self.pool = Some(RasterPool::new(workers, &self.fb));
        }
    }

    /// Switch quality tier at runtime (may respawn raster workers: user action only).
    pub fn set_tier(&mut self, tier: QualityTier) {
        let fixed = !self.scaler.enabled;
        self.quality = tier.settings(self.cores);
        let cur = self.scaler.scale().clamp(self.quality.min_scale, self.quality.max_scale);
        self.scaler = ResolutionScaler::new(self.quality.budget_ms, self.quality.min_scale, self.quality.max_scale, cur);
        self.scaler.enabled = !fixed;
        self.rebuild_pool();
        if !fixed {
            self.apply_scale(self.scaler.scale());
        }
    }

    pub fn apply_scale(&mut self, s: f32) {
        self.fb.set_size(round4(self.out_w as f32 * s), round4(self.out_h as f32 * s));
    }

    pub fn toggle_palette(&mut self) {
        std::mem::swap(&mut self.r.palette, &mut self.palette);
    }

    pub fn aspect(&self) -> f32 {
        self.fb.width() as f32 / self.fb.height() as f32
    }

    /// Raster stage (pooled or on this thread).
    pub fn flush(&mut self) {
        for _ in 0..self.raster_repeat.max(1) {
            match &self.pool {
                Some(p) => p.flush(&mut self.r),
                None => self.r.flush(&mut self.fb),
            }
        }
        self.px_sum.0 += (self.fb.width() * self.fb.height()) as f64;
        self.px_sum.1 += 1;
    }

    /// Upscale the internal framebuffer into the output image.
    pub fn resolve(&mut self) {
        self.fb.blit_scaled(&mut self.out, self.out_w, self.out_h, &mut self.xmap);
    }
}
