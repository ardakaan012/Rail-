//! Performance controls for low-end hardware: frame budget, adaptive
//! resolution scale and quality tiers. Pure logic, platform independent.

use crate::time::Ema;

/// Discrete internal-resolution steps (fraction of the output size).
pub const SCALE_STEPS: [f32; 6] = [0.5, 0.6, 0.7, 0.8, 0.9, 1.0];

/// Adjusts the internal render scale to keep CPU frame time under budget.
/// Drops fast (0.4 s hold) and climbs slowly (2 s hold) to avoid oscillating.
#[derive(Clone, Copy, Debug)]
pub struct ResolutionScaler {
    pub enabled: bool,
    pub budget_ms: f32,
    pub min_idx: usize,
    pub max_idx: usize,
    idx: usize,
    ema: Ema,
    hold: f32,
    pub changes: u32,
}

impl ResolutionScaler {
    pub fn new(budget_ms: f32, min_scale: f32, max_scale: f32, start_scale: f32) -> Self {
        let find = |s: f32| SCALE_STEPS.iter().position(|&x| x >= s - 1e-3).unwrap_or(SCALE_STEPS.len() - 1);
        let (min_idx, max_idx) = (find(min_scale), find(max_scale));
        Self {
            enabled: true,
            budget_ms,
            min_idx,
            max_idx,
            idx: find(start_scale).clamp(min_idx, max_idx),
            ema: Ema::default(),
            hold: 0.5,
            changes: 0,
        }
    }

    pub fn scale(&self) -> f32 {
        SCALE_STEPS[self.idx]
    }

    pub fn smoothed_ms(&self) -> f32 {
        self.ema.value
    }

    /// Feed CPU work time of the last frame; returns a new scale when it changes.
    pub fn update(&mut self, frame_ms: f32, dt: f32) -> Option<f32> {
        let ms = self.ema.push(frame_ms, 0.15);
        if !self.enabled {
            return None;
        }
        self.hold -= dt;
        if self.hold > 0.0 {
            return None;
        }
        if ms > self.budget_ms * 0.92 && self.idx > self.min_idx {
            self.idx -= 1;
            self.hold = 0.4;
        } else if ms < self.budget_ms * 0.55 && self.idx < self.max_idx {
            self.idx += 1;
            self.hold = 2.0;
        } else {
            return None;
        }
        self.changes += 1;
        Some(self.scale())
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum QualityTier {
    Low,
    Medium,
    High,
    Ultra,
}

#[derive(Clone, Copy, Debug)]
pub struct QualitySettings {
    pub tier: QualityTier,
    /// CPU frame budget the scaler aims for.
    pub budget_ms: f32,
    pub min_scale: f32,
    pub max_scale: f32,
    /// Extra raster threads besides the main thread (0 = single-threaded).
    pub raster_workers: usize,
    pub far: f32,
    pub fog_start: f32,
    pub fog_end: f32,
}

impl QualityTier {
    pub fn settings(self, cores: usize) -> QualitySettings {
        let spare = cores.saturating_sub(1);
        match self {
            QualityTier::Low => QualitySettings {
                tier: self,
                budget_ms: 33.3,
                min_scale: 0.5,
                max_scale: 0.7,
                raster_workers: 0,
                far: 55.0,
                fog_start: 22.0,
                fog_end: 52.0,
            },
            QualityTier::Medium => QualitySettings {
                tier: self,
                budget_ms: 16.6,
                min_scale: 0.5,
                max_scale: 0.9,
                raster_workers: spare.min(1),
                far: 85.0,
                fog_start: 30.0,
                fog_end: 80.0,
            },
            QualityTier::High => QualitySettings {
                tier: self,
                budget_ms: 16.6,
                min_scale: 0.6,
                max_scale: 1.0,
                raster_workers: spare.min(3),
                far: 140.0,
                fog_start: 30.0,
                fog_end: 85.0,
            },
            QualityTier::Ultra => QualitySettings {
                tier: self,
                budget_ms: 8.3,
                min_scale: 0.8,
                max_scale: 1.0,
                raster_workers: spare.min(7),
                far: 180.0,
                fog_start: 45.0,
                fog_end: 150.0,
            },
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            QualityTier::Low => "LOW",
            QualityTier::Medium => "MEDIUM",
            QualityTier::High => "HIGH",
            QualityTier::Ultra => "ULTRA",
        }
    }

    pub fn parse(s: &str) -> Option<Self> {
        match s.to_ascii_lowercase().as_str() {
            "low" => Some(Self::Low),
            "medium" | "med" => Some(Self::Medium),
            "high" => Some(Self::High),
            "ultra" => Some(Self::Ultra),
            _ => None,
        }
    }

    pub fn up(self) -> Self {
        match self {
            QualityTier::Low => QualityTier::Medium,
            QualityTier::Medium => QualityTier::High,
            _ => QualityTier::Ultra,
        }
    }

    pub fn down(self) -> Self {
        match self {
            QualityTier::Ultra => QualityTier::High,
            QualityTier::High => QualityTier::Medium,
            _ => QualityTier::Low,
        }
    }

    /// Pick a tier from a startup micro-benchmark: average single-thread
    /// milliseconds to render the reference frame at 320x180.
    pub fn detect(bench_ms: f32, cores: usize) -> Self {
        // Full res is 4x the pixels of the probe; leave headroom for game logic.
        let full_res_ms = bench_ms * 3.2 / (cores.clamp(1, 4) as f32 * 0.8).max(1.0);
        if full_res_ms < 4.0 {
            QualityTier::Ultra
        } else if full_res_ms < 9.0 {
            QualityTier::High
        } else if full_res_ms < 18.0 {
            QualityTier::Medium
        } else {
            QualityTier::Low
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn scaler_drops_under_load_and_recovers() {
        let mut s = ResolutionScaler::new(16.6, 0.5, 1.0, 1.0);
        let mut t = 0.0;
        while t < 5.0 {
            s.update(40.0, 1.0 / 30.0);
            t += 1.0 / 30.0;
        }
        assert_eq!(s.scale(), 0.5, "drops to the floor under heavy load");
        let mut t = 0.0;
        while t < 30.0 {
            s.update(4.0, 1.0 / 60.0);
            t += 1.0 / 60.0;
        }
        assert_eq!(s.scale(), 1.0, "climbs back with headroom");
    }

    #[test]
    fn scaler_is_stable_inside_band() {
        let mut s = ResolutionScaler::new(16.6, 0.5, 1.0, 0.8);
        for _ in 0..600 {
            s.update(12.0, 1.0 / 60.0); // between 55% and 92% of budget
        }
        assert_eq!(s.changes, 0);
    }

    #[test]
    fn tiers_detect_and_order() {
        assert_eq!(QualityTier::detect(0.5, 4), QualityTier::Ultra);
        assert_eq!(QualityTier::detect(9.0, 1), QualityTier::Low);
        assert!(QualityTier::Low < QualityTier::High);
        assert_eq!(QualityTier::Low.down(), QualityTier::Low);
        assert_eq!(QualityTier::parse("High"), Some(QualityTier::High));
        let l = QualityTier::Low.settings(1);
        assert_eq!(l.raster_workers, 0);
        assert!(l.fog_end <= l.far);
    }
}
