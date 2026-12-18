//! Desktop window via winit 0.30 + softbuffer 0.4 (Windows, Linux X11 /
//! Wayland, macOS). Polled each frame with `pump_app_events`, so it fits the
//! engine's own frame loop.
//!
//! Mouse capture: when the program asks for it (first-person view), the
//! cursor is hidden and grabbed (Locked, else Confined) and look input comes
//! from raw device motion, so the mouse can never leave the window. Losing
//! focus (Alt+Tab) releases it; it is taken again on the next click.

use crate::Platform;
use rail_input::{Key, RawInput};
use softbuffer::{Context, Surface};
use std::num::NonZeroU32;
use std::rc::Rc;
use std::time::Duration;
use winit::application::ApplicationHandler;
use winit::dpi::PhysicalSize;
use winit::event::{DeviceEvent, DeviceId, ElementState, MouseButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, EventLoop};
use winit::keyboard::{KeyCode, PhysicalKey};
use winit::platform::pump_events::{EventLoopExtPumpEvents, PumpStatus};
use winit::window::{CursorGrabMode, Window, WindowId};

const KEYMAP: &[(KeyCode, Key)] = &[
    (KeyCode::KeyW, Key::W),
    (KeyCode::KeyA, Key::A),
    (KeyCode::KeyS, Key::S),
    (KeyCode::KeyD, Key::D),
    (KeyCode::KeyQ, Key::Q),
    (KeyCode::KeyE, Key::E),
    (KeyCode::KeyR, Key::R),
    (KeyCode::KeyF, Key::F),
    (KeyCode::KeyG, Key::G),
    (KeyCode::KeyC, Key::C),
    (KeyCode::KeyV, Key::V),
    (KeyCode::Space, Key::Space),
    (KeyCode::ShiftLeft, Key::Shift),
    (KeyCode::ShiftRight, Key::Shift),
    (KeyCode::ControlLeft, Key::Ctrl),
    (KeyCode::ControlRight, Key::Ctrl),
    (KeyCode::Tab, Key::Tab),
    (KeyCode::Escape, Key::Escape),
    (KeyCode::Enter, Key::Enter),
    (KeyCode::ArrowUp, Key::Up),
    (KeyCode::ArrowDown, Key::Down),
    (KeyCode::ArrowLeft, Key::Left),
    (KeyCode::ArrowRight, Key::Right),
    (KeyCode::Digit1, Key::Num1),
    (KeyCode::Digit2, Key::Num2),
    (KeyCode::Digit3, Key::Num3),
    (KeyCode::Digit4, Key::Num4),
    (KeyCode::F1, Key::F1),
    (KeyCode::F2, Key::F2),
    (KeyCode::F3, Key::F3),
    (KeyCode::F4, Key::F4),
    (KeyCode::F5, Key::F5),
    (KeyCode::F12, Key::F12),
    (KeyCode::KeyX, Key::X),
    (KeyCode::KeyY, Key::Y),
    (KeyCode::KeyZ, Key::Z),
    (KeyCode::KeyN, Key::N),
    (KeyCode::Backspace, Key::Backspace),
    (KeyCode::Delete, Key::Delete),
    (KeyCode::Home, Key::Home),
    (KeyCode::End, Key::End),
    (KeyCode::AltLeft, Key::Alt),
    (KeyCode::AltRight, Key::Alt),
];

struct State {
    title: String,
    size: (u32, u32),
    window: Option<Rc<Window>>,
    surface: Option<Surface<Rc<Window>, Rc<Window>>>,
    context: Option<Context<Rc<Window>>>,
    error: Option<String>,
    /// Key / button state (bit per `rail_input::Key`).
    input: RawInput,
    cursor: (f64, f64),
    last_cursor: Option<(f64, f64)>,
    /// Accumulated motion this frame: cursor (window px) and raw device units.
    cursor_delta: (f64, f64),
    raw_delta: (f64, f64),
    wheel: f32,
    want_grab: bool,
    grabbed: bool,
    focused: bool,
    quit: bool,
    /// Last presented image size (for mapping the cursor into it).
    img: (usize, usize),
}

/// Where a `w x h` image lands when aspect-fit into an `ow x oh` window:
/// (x0, y0, drawn width, drawn height).
fn fit(w: usize, h: usize, ow: usize, oh: usize) -> (usize, usize, usize, usize) {
    let scale = (ow as f32 / w.max(1) as f32).min(oh as f32 / h.max(1) as f32);
    let dw = ((w as f32 * scale).round() as usize).clamp(1, ow.max(1));
    let dh = ((h as f32 * scale).round() as usize).clamp(1, oh.max(1));
    ((ow.saturating_sub(dw)) / 2, (oh.saturating_sub(dh)) / 2, dw, dh)
}

impl State {
    fn apply_grab(&mut self) {
        let Some(w) = &self.window else { return };
        let grab = self.want_grab && self.focused;
        if grab == self.grabbed {
            return;
        }
        if grab {
            let ok = w.set_cursor_grab(CursorGrabMode::Locked).or_else(|_| w.set_cursor_grab(CursorGrabMode::Confined)).is_ok();
            w.set_cursor_visible(!ok);
            self.grabbed = ok;
        } else {
            let _ = w.set_cursor_grab(CursorGrabMode::None);
            w.set_cursor_visible(true);
            self.grabbed = false;
        }
    }
}

impl ApplicationHandler for State {
    fn resumed(&mut self, event_loop: &ActiveEventLoop) {
        if self.window.is_some() {
            return;
        }
        let attrs = Window::default_attributes()
            .with_title(self.title.clone())
            .with_inner_size(PhysicalSize::new(self.size.0, self.size.1))
            .with_resizable(true);
        let window = match event_loop.create_window(attrs) {
            Ok(w) => Rc::new(w),
            Err(e) => {
                self.error = Some(format!("cannot create window: {e}"));
                event_loop.exit();
                return;
            }
        };
        let context = match Context::new(window.clone()) {
            Ok(c) => c,
            Err(e) => {
                self.error = Some(format!("softbuffer context: {e}"));
                event_loop.exit();
                return;
            }
        };
        match Surface::new(&context, window.clone()) {
            Ok(s) => self.surface = Some(s),
            Err(e) => {
                self.error = Some(format!("softbuffer surface: {e}"));
                event_loop.exit();
                return;
            }
        }
        self.context = Some(context);
        self.window = Some(window);
        self.focused = true;
    }

    fn window_event(&mut self, event_loop: &ActiveEventLoop, _id: WindowId, event: WindowEvent) {
        match event {
            WindowEvent::CloseRequested => {
                self.quit = true;
                event_loop.exit();
            }
            WindowEvent::Focused(f) => {
                self.focused = f;
                if !f {
                    // Release everything: keys held during Alt+Tab must not stick.
                    self.input.clear_keys();
                }
                self.apply_grab();
            }
            WindowEvent::KeyboardInput { event, .. } => {
                if event.state == ElementState::Pressed {
                    if let Some(t) = &event.text {
                        for ch in t.chars() {
                            self.input.push_text(ch);
                        }
                    }
                }
                if let PhysicalKey::Code(code) = event.physical_key {
                    let down = event.state == ElementState::Pressed;
                    for &(kc, k) in KEYMAP {
                        if kc == code {
                            self.input.set(k, down);
                        }
                    }
                }
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let down = state == ElementState::Pressed;
                match button {
                    MouseButton::Left => self.input.set(Key::MouseLeft, down),
                    MouseButton::Right => self.input.set(Key::MouseRight, down),
                    _ => {}
                }
                if down && self.want_grab && !self.grabbed {
                    self.apply_grab();
                }
            }
            WindowEvent::CursorMoved { position, .. } => {
                let p = (position.x, position.y);
                if let Some(l) = self.last_cursor {
                    self.cursor_delta.0 += p.0 - l.0;
                    self.cursor_delta.1 += p.1 - l.1;
                }
                self.last_cursor = Some(p);
                self.cursor = p;
            }
            WindowEvent::CursorLeft { .. } => self.last_cursor = None,
            WindowEvent::MouseWheel { delta, .. } => {
                self.wheel += match delta {
                    MouseScrollDelta::LineDelta(_, y) => y,
                    MouseScrollDelta::PixelDelta(p) => (p.y / 40.0) as f32,
                };
            }
            _ => {}
        }
    }

    fn device_event(&mut self, _event_loop: &ActiveEventLoop, _device_id: DeviceId, event: DeviceEvent) {
        if let DeviceEvent::MouseMotion { delta } = event {
            self.raw_delta.0 += delta.0;
            self.raw_delta.1 += delta.1;
        }
    }
}

pub struct DesktopWindow {
    event_loop: EventLoop<()>,
    state: State,
}

impl DesktopWindow {
    /// `w x h` is the presented buffer size. Small buffers (up to 960x540)
    /// open at 2x; larger ones at 1x. Resizing keeps the aspect ratio.
    pub fn new(title: &str, w: usize, h: usize) -> Result<Self, String> {
        let event_loop = EventLoop::new().map_err(|e| format!("event loop: {e}"))?;
        let k = if w <= 960 && h <= 540 { 2 } else { 1 };
        let mut s = Self {
            event_loop,
            state: State {
                title: title.to_string(),
                size: ((w * k) as u32, (h * k) as u32),
                window: None,
                surface: None,
                context: None,
                error: None,
                input: RawInput::default(),
                cursor: (0.0, 0.0),
                last_cursor: None,
                cursor_delta: (0.0, 0.0),
                raw_delta: (0.0, 0.0),
                wheel: 0.0,
                want_grab: false,
                grabbed: false,
                focused: false,
                quit: false,
                img: (w, h),
            },
        };
        // The window is created in `resumed`, delivered by the first pumps.
        for _ in 0..10 {
            if let PumpStatus::Exit(_) = s.event_loop.pump_app_events(Some(Duration::ZERO), &mut s.state) {
                break;
            }
            if s.state.window.is_some() || s.state.error.is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        if let Some(e) = s.state.error.take() {
            return Err(e);
        }
        if s.state.window.is_none() {
            return Err("window was not created".into());
        }
        Ok(s)
    }
}

impl Platform for DesktopWindow {
    fn poll(&mut self, input: &mut RawInput) -> bool {
        let st = &mut self.state;
        st.cursor_delta = (0.0, 0.0);
        st.raw_delta = (0.0, 0.0);
        st.wheel = 0.0;
        if let PumpStatus::Exit(_) = self.event_loop.pump_app_events(Some(Duration::ZERO), st) {
            return false;
        }
        let st = &mut self.state;
        if st.quit {
            return false;
        }
        let (ww, wh) = st.window.as_ref().map(|w| {
            let s = w.inner_size();
            (s.width.max(1) as f64, s.height.max(1) as f64)
        }).unwrap_or((1.0, 1.0));
        // Keys / buttons: copy the bit state, keep our own mouse fields.
        let mut fresh = st.input;
        // Cursor relative to the drawn image (black bars excluded).
        let (x0, y0, dw, dh) = fit(st.img.0, st.img.1, ww as usize, wh as usize);
        fresh.mouse_x = ((st.cursor.0 - x0 as f64) / dw as f64).clamp(0.0, 1.0) as f32;
        fresh.mouse_y = ((st.cursor.1 - y0 as f64) / dh as f64).clamp(0.0, 1.0) as f32;
        // Motion in reference pixels (640 across the image).
        let k = 640.0 / dw as f64;
        let (dx, dy) = if st.grabbed { st.raw_delta } else { st.cursor_delta };
        fresh.mouse_dx = (dx * k) as f32;
        fresh.mouse_dy = (dy * k) as f32;
        fresh.wheel = st.wheel;
        fresh.quit = false;
        *input = fresh;
        st.input.clear_text();
        true
    }

    fn present(&mut self, buf: &[u32], w: usize, h: usize) {
        let st = &mut self.state;
        let (Some(window), Some(surface)) = (&st.window, &mut st.surface) else { return };
        let size = window.inner_size();
        let (Some(sw), Some(sh)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };
        if surface.resize(sw, sh).is_err() {
            return;
        }
        let Ok(mut out) = surface.buffer_mut() else { return };
        let (ow, oh) = (sw.get() as usize, sh.get() as usize);
        st.img = (w, h);
        // Aspect-fit nearest-neighbour scale with black bars. No allocation.
        let (x0, y0, dw, dh) = fit(w, h, ow, oh);
        for y in 0..oh {
            let row = &mut out[y * ow..(y + 1) * ow];
            if y < y0 || y >= y0 + dh {
                row.fill(0);
                continue;
            }
            let sy = ((y - y0) * h / dh).min(h - 1);
            let src = &buf[sy * w..(sy + 1) * w];
            row[..x0].fill(0);
            row[x0 + dw..].fill(0);
            if dw == w {
                row[x0..x0 + dw].copy_from_slice(src);
            } else {
                for (x, px) in row[x0..x0 + dw].iter_mut().enumerate() {
                    *px = src[(x * w / dw).min(w - 1)];
                }
            }
        }
        let _ = out.present();
    }

    fn is_realtime(&self) -> bool {
        true
    }

    fn set_cursor_grab(&mut self, grab: bool) {
        if self.state.want_grab != grab {
            self.state.want_grab = grab;
            self.state.apply_grab();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn fit_letterboxes() {
        assert_eq!(super::fit(640, 360, 1280, 720), (0, 0, 1280, 720));
        assert_eq!(super::fit(640, 360, 1280, 1000), (0, 140, 1280, 720));
        assert_eq!(super::fit(1920, 1080, 1000, 1000), (0, 218, 1000, 563));
    }
}
