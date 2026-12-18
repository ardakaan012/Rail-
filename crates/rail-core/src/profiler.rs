//! Frame profiler: named zones accumulated per frame, averaged over a ring
//! of recent frames. Fixed arrays, no allocation, cheap enough to leave on.
//!
//! ```ignore
//! let t = prof.start();
//! physics.step(dt);
//! prof.end("physics", t);
//! prof.end_frame();
//! ```

use std::time::Instant;

pub const MAX_ZONES: usize = 32;
const HISTORY: usize = 120;

#[derive(Clone, Copy, Debug, Default)]
pub struct ZoneReport {
    pub name: &'static str,
    /// Milliseconds in the last finished frame.
    pub last_ms: f32,
    /// Average over the recent history.
    pub avg_ms: f32,
    pub max_ms: f32,
    /// Calls in the last finished frame.
    pub calls: u32,
}

pub struct Profiler {
    names: [&'static str; MAX_ZONES],
    cur_ms: [f32; MAX_ZONES],
    cur_calls: [u32; MAX_ZONES],
    hist: [[f32; HISTORY]; MAX_ZONES],
    last_calls: [u32; MAX_ZONES],
    n: usize,
    head: usize,
    filled: usize,
    pub enabled: bool,
    /// Zones dropped because `MAX_ZONES` was exceeded.
    pub overflow: u32,
}

impl Default for Profiler {
    fn default() -> Self {
        Self::new()
    }
}

impl Profiler {
    pub fn new() -> Self {
        Self {
            names: [""; MAX_ZONES],
            cur_ms: [0.0; MAX_ZONES],
            cur_calls: [0; MAX_ZONES],
            hist: [[0.0; HISTORY]; MAX_ZONES],
            last_calls: [0; MAX_ZONES],
            n: 0,
            head: 0,
            filled: 0,
            enabled: true,
            overflow: 0,
        }
    }

    #[inline]
    pub fn start(&self) -> Instant {
        Instant::now()
    }

    /// Add the time since `t` to zone `name`.
    pub fn end(&mut self, name: &'static str, t: Instant) {
        if self.enabled {
            self.add(name, t.elapsed().as_secs_f32() * 1000.0);
        }
    }

    /// Add an externally measured duration.
    pub fn add(&mut self, name: &'static str, ms: f32) {
        let i = match self.names[..self.n].iter().position(|&n| core::ptr::eq(n, name) || n == name) {
            Some(i) => i,
            None => {
                if self.n == MAX_ZONES {
                    self.overflow += 1;
                    return;
                }
                self.names[self.n] = name;
                self.n += 1;
                self.n - 1
            }
        };
        self.cur_ms[i] += ms;
        self.cur_calls[i] += 1;
    }

    /// Close the frame: zone totals go into the history ring.
    pub fn end_frame(&mut self) {
        for i in 0..self.n {
            self.hist[i][self.head] = self.cur_ms[i];
            self.last_calls[i] = self.cur_calls[i];
            self.cur_ms[i] = 0.0;
            self.cur_calls[i] = 0;
        }
        self.head = (self.head + 1) % HISTORY;
        self.filled = (self.filled + 1).min(HISTORY);
    }

    pub fn zone_count(&self) -> usize {
        self.n
    }

    pub fn zone(&self, i: usize) -> ZoneReport {
        if i >= self.n || self.filled == 0 {
            return ZoneReport::default();
        }
        let h = &self.hist[i];
        let last = h[(self.head + HISTORY - 1) % HISTORY];
        let mut sum = 0.0;
        let mut max = 0.0f32;
        for k in 0..self.filled {
            let v = h[(self.head + HISTORY - 1 - k) % HISTORY];
            sum += v;
            max = max.max(v);
        }
        ZoneReport { name: self.names[i], last_ms: last, avg_ms: sum / self.filled as f32, max_ms: max, calls: self.last_calls[i] }
    }

    pub fn zones(&self) -> impl Iterator<Item = ZoneReport> + '_ {
        (0..self.n).map(|i| self.zone(i))
    }

    /// Recent per-frame values of one zone, oldest first (for graphs).
    pub fn history(&self, i: usize, out: &mut [f32]) -> usize {
        let n = self.filled.min(out.len());
        for (k, o) in out.iter_mut().take(n).enumerate() {
            *o = self.hist[i][(self.head + HISTORY - n + k) % HISTORY];
        }
        n
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zones_accumulate_and_average() {
        let mut p = Profiler::new();
        for f in 0..10 {
            p.add("physics", 1.0);
            p.add("physics", 1.0);
            p.add("render", f as f32);
            p.end_frame();
        }
        let z = p.zones().find(|z| z.name == "physics").unwrap();
        assert_eq!(z.last_ms, 2.0);
        assert_eq!(z.calls, 2);
        assert_eq!(z.avg_ms, 2.0);
        let r = p.zones().find(|z| z.name == "render").unwrap();
        assert_eq!(r.max_ms, 9.0);
        assert!((r.avg_ms - 4.5).abs() < 1e-5);
        let mut buf = [0.0; 4];
        assert_eq!(p.history(1, &mut buf), 4);
        assert_eq!(buf, [6.0, 7.0, 8.0, 9.0]);
        for i in 0..40 {
            p.add(["a", "b", "c", "d", "e", "f", "g", "h"][i % 8], 0.1);
        }
        assert_eq!(p.zone_count(), 10);
    }
}
