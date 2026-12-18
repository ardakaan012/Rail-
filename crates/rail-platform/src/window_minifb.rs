//! Desktop window via minifb (X11/Wayland on Linux, Win32 on Windows).
//!
//! minifb has no cursor capture, so first-person mouse look uses cursor
//! deltas while the cursor is inside the window; arrow keys / Q,G also turn.

use crate::Platform;
use rail_input::{Key, RawInput};
use minifb::{Key as MK, MouseButton, MouseMode, Scale, ScaleMode, Window, WindowOptions};

const KEYMAP: &[(MK, Key)] = &[
    (MK::X, Key::X),
    (MK::Y, Key::Y),
    (MK::Z, Key::Z),
    (MK::N, Key::N),
    (MK::Backspace, Key::Backspace),
    (MK::Delete, Key::Delete),
    (MK::Home, Key::Home),
    (MK::End, Key::End),
    (MK::LeftAlt, Key::Alt),
    (MK::W, Key::W),
    (MK::A, Key::A),
    (MK::S, Key::S),
    (MK::D, Key::D),
    (MK::Q, Key::Q),
    (MK::E, Key::E),
    (MK::R, Key::R),
    (MK::F, Key::F),
    (MK::G, Key::G),
    (MK::C, Key::C),
    (MK::V, Key::V),
    (MK::Space, Key::Space),
    (MK::LeftShift, Key::Shift),
    (MK::LeftCtrl, Key::Ctrl),
    (MK::Tab, Key::Tab),
    (MK::Escape, Key::Escape),
    (MK::Enter, Key::Enter),
    (MK::Up, Key::Up),
    (MK::Down, Key::Down),
    (MK::Left, Key::Left),
    (MK::Right, Key::Right),
    (MK::Key1, Key::Num1),
    (MK::Key2, Key::Num2),
    (MK::Key3, Key::Num3),
    (MK::Key4, Key::Num4),
    (MK::F1, Key::F1),
    (MK::F2, Key::F2),
    (MK::F3, Key::F3),
    (MK::F4, Key::F4),
    (MK::F5, Key::F5),
    (MK::F12, Key::F12),
];

pub struct DesktopWindow {
    win: Window,
    last_mouse: Option<(f32, f32)>,
}

impl DesktopWindow {
    /// `w x h` is the presented buffer size. Small buffers (up to 960x540)
    /// open at 2x; larger ones (720p, 1080p, ...) at 1x. The window can be
    /// resized; the image keeps its aspect ratio.
    pub fn new(title: &str, w: usize, h: usize) -> Result<Self, String> {
        let opts = WindowOptions {
            resize: true,
            scale: if w <= 960 && h <= 540 { Scale::X2 } else { Scale::X1 },
            scale_mode: ScaleMode::AspectRatioStretch,
            ..WindowOptions::default()
        };
        let win = Window::new(title, w, h, opts).map_err(|e| e.to_string())?;
        Ok(Self { win, last_mouse: None })
    }
}

impl Platform for DesktopWindow {
    fn poll(&mut self, input: &mut RawInput) -> bool {
        if !self.win.is_open() {
            return false;
        }
        for &(mk, k) in KEYMAP {
            input.set(k, self.win.is_key_down(mk));
        }
        input.set(Key::MouseLeft, self.win.get_mouse_down(MouseButton::Left));
        input.set(Key::MouseRight, self.win.get_mouse_down(MouseButton::Right));
        let (ww, wh) = self.win.get_size();
        input.mouse_dx = 0.0;
        input.wheel = 0.0;
        input.mouse_dy = 0.0;
        if let Some((mx, my)) = self.win.get_unscaled_mouse_pos(MouseMode::Pass) {
            if ww > 0 && wh > 0 {
                input.mouse_x = (mx / ww as f32).clamp(0.0, 1.0);
                input.mouse_y = (my / wh as f32).clamp(0.0, 1.0);
            }
            if let Some((lx, ly)) = self.last_mouse {
                // Window pixels -> reference pixels (640 across the window),
                // so mouse sensitivity does not depend on the resolution.
                let k = if ww > 0 { 640.0 / ww as f32 } else { 1.0 };
                input.mouse_dx = (mx - lx) * k;
                input.mouse_dy = (my - ly) * k;
            }
            self.last_mouse = Some((mx, my));
        } else {
            self.last_mouse = None;
        }
        true
    }

    fn present(&mut self, buf: &[u32], w: usize, h: usize) {
        // Errors here mean the window is closing; `poll` will report it.
        let _ = self.win.update_with_buffer(buf, w, h);
    }

    fn is_realtime(&self) -> bool {
        true
    }
}
