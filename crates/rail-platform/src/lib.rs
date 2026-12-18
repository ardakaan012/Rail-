//! rail-platform: the only crate that touches the OS.
//!
//! - `Platform` trait: poll input, present a `0x00RRGGBB` buffer.
//! - `Headless`: scripted input, no window (benchmarks, CI, tests).
//! - `DesktopWindow` (feature `window`): winit + softbuffer window for
//!   Windows / Linux / macOS, with mouse capture for first-person look.
//!   Feature `window-minifb` selects the older minifb backend instead.
//!
//! Android/iOS later: implement `Platform` in a new backend; nothing else changes.
#![forbid(unsafe_code)]

use rail_input::RawInput;
use std::time::Instant;

#[cfg(feature = "window")]
pub mod window_winit;
#[cfg(feature = "window")]
pub use window_winit::DesktopWindow;

#[cfg(all(feature = "window-minifb", not(feature = "window")))]
pub mod window_minifb;
#[cfg(all(feature = "window-minifb", not(feature = "window")))]
pub use window_minifb::DesktopWindow;

pub trait Platform {
    /// Refresh `input`. Returns false when the app should quit.
    fn poll(&mut self, input: &mut RawInput) -> bool;
    /// Show a finished frame.
    fn present(&mut self, buf: &[u32], w: usize, h: usize);
    /// True for real-time platforms (frame pacing applies).
    fn is_realtime(&self) -> bool;
    /// Capture the mouse (hide + keep it in the window, raw motion) or
    /// release it. Platforms without capture ignore this.
    fn set_cursor_grab(&mut self, _grab: bool) {}
}

/// Monotonic clock.
pub struct Clock {
    start: Instant,
}

impl Default for Clock {
    fn default() -> Self {
        Self::new()
    }
}

impl Clock {
    pub fn new() -> Self {
        Self { start: Instant::now() }
    }
    pub fn seconds(&self) -> f64 {
        self.start.elapsed().as_secs_f64()
    }
}

/// Windowless platform driven by a script `fn(frame, &mut RawInput)`.
pub struct Headless<F: FnMut(u64, &mut RawInput)> {
    pub frame: u64,
    pub max_frames: u64,
    script: F,
    /// Copy of the last presented frame (for screenshots in tests/bench).
    pub last: Vec<u32>,
    pub last_w: usize,
    pub last_h: usize,
}

impl<F: FnMut(u64, &mut RawInput)> Headless<F> {
    pub fn new(max_frames: u64, out_w: usize, out_h: usize, script: F) -> Self {
        Self { frame: 0, max_frames, script, last: vec![0; out_w * out_h], last_w: out_w, last_h: out_h }
    }
}

impl<F: FnMut(u64, &mut RawInput)> Platform for Headless<F> {
    fn poll(&mut self, input: &mut RawInput) -> bool {
        if self.frame >= self.max_frames {
            return false;
        }
        input.mouse_dx = 0.0;
        input.clear_text();
        input.mouse_dy = 0.0;
        (self.script)(self.frame, input);
        self.frame += 1;
        !input.quit
    }

    fn present(&mut self, buf: &[u32], w: usize, h: usize) {
        if w == self.last_w && h == self.last_h {
            self.last.copy_from_slice(&buf[..w * h]);
        }
    }

    fn is_realtime(&self) -> bool {
        false
    }
}
