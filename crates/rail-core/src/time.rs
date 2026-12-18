//! Fixed timestep accumulator and frame-time statistics.

/// Classic "fix your timestep" accumulator with a spiral-of-death clamp.
#[derive(Clone, Copy, Debug)]
pub struct FixedTimestep {
    pub dt: f32,
    pub max_steps: u32,
    acc: f32,
}

impl FixedTimestep {
    pub fn new(hz: f32, max_steps: u32) -> Self {
        Self { dt: 1.0 / hz, max_steps, acc: 0.0 }
    }

    /// Add frame time; returns how many fixed steps to run now.
    pub fn advance(&mut self, frame_dt: f32) -> u32 {
        self.acc += frame_dt.clamp(0.0, 0.25);
        let mut n = 0;
        while self.acc >= self.dt && n < self.max_steps {
            self.acc -= self.dt;
            n += 1;
        }
        if n == self.max_steps && self.acc >= self.dt {
            // Too slow to keep up: drop the backlog instead of spiralling.
            self.acc %= self.dt;
        }
        n
    }

    /// Interpolation factor between the last two physics states (0..1).
    pub fn alpha(&self) -> f32 {
        self.acc / self.dt
    }
}

/// Ring buffer of frame times with percentile queries. Fixed size, no alloc.
pub struct FrameStats {
    samples: [f32; 256],
    scratch: [f32; 256],
    len: usize,
    head: usize,
}

impl Default for FrameStats {
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Clone, Copy, Debug, Default)]
pub struct StatSummary {
    pub avg: f32,
    pub p50: f32,
    pub p95: f32,
    pub p99: f32,
    pub max: f32,
    pub n: usize,
}

impl FrameStats {
    pub const fn new() -> Self {
        Self { samples: [0.0; 256], scratch: [0.0; 256], len: 0, head: 0 }
    }

    pub fn push(&mut self, ms: f32) {
        self.samples[self.head] = ms;
        self.head = (self.head + 1) % self.samples.len();
        self.len = (self.len + 1).min(self.samples.len());
    }

    pub fn clear(&mut self) {
        self.len = 0;
        self.head = 0;
    }

    pub fn len(&self) -> usize {
        self.len
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn last(&self) -> f32 {
        if self.len == 0 {
            return 0.0;
        }
        self.samples[(self.head + self.samples.len() - 1) % self.samples.len()]
    }

    pub fn summary(&mut self) -> StatSummary {
        let n = self.len;
        if n == 0 {
            return StatSummary::default();
        }
        self.scratch[..n].copy_from_slice(&self.samples[..n]);
        let s = &mut self.scratch[..n];
        s.sort_unstable_by(|a, b| a.total_cmp(b));
        let pct = |p: f32| s[((n - 1) as f32 * p).round() as usize];
        StatSummary {
            avg: s.iter().sum::<f32>() / n as f32,
            p50: pct(0.5),
            p95: pct(0.95),
            p99: pct(0.99),
            max: s[n - 1],
            n,
        }
    }
}

/// Exponential moving average, for smooth on-screen readouts and adaptive control.
#[derive(Clone, Copy, Debug, Default)]
pub struct Ema {
    pub value: f32,
    init: bool,
}

impl Ema {
    pub fn push(&mut self, x: f32, k: f32) -> f32 {
        if self.init {
            self.value += (x - self.value) * k;
        } else {
            self.value = x;
            self.init = true;
        }
        self.value
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fixed_step_counts_and_clamps() {
        let mut t = FixedTimestep::new(60.0, 5);
        assert_eq!(t.advance(1.0 / 60.0 + 1e-5), 1);
        assert_eq!(t.advance(1.0 / 120.0), 0);
        assert_eq!(t.advance(1.0 / 120.0), 1);
        // A huge hitch runs at most max_steps and drops the rest.
        assert_eq!(t.advance(10.0), 5);
        assert!(t.alpha() < 1.0);
    }

    #[test]
    fn stats_percentiles() {
        let mut s = FrameStats::new();
        for i in 1..=100 {
            s.push(i as f32);
        }
        let m = s.summary();
        assert_eq!(m.max, 100.0);
        assert!((m.avg - 50.5).abs() < 1e-3);
        assert!(m.p95 >= 95.0 && m.p95 <= 96.0);
    }
}
