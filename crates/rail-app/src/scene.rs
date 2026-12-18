//! The `Scene` trait: what a program plugs into the app loop.
use crate::engine::Engine;
use rail_input::{ActionState, InputMap, RawInput};
use rail_ui::Canvas;

/// A demo scene. All methods run every frame and must not allocate.
pub trait Scene {
    fn name(&self) -> &'static str;
    /// Register game-specific actions and bindings (called once before the loop).
    fn configure_input(&mut self, _map: &mut InputMap) {}
    /// Raw device state for this frame, before `update` (tools that need
    /// the mouse directly, e.g. the editor).
    fn raw_input(&mut self, _raw: &RawInput) {}
    /// Integer HUD scale for an output size; `None` = engine default
    /// (logical height >= 360, e.g. 3x at 1080p). Tools with dense UIs
    /// (the editor) pick a smaller scale to get more room.
    fn ui_scale(&self, _out_w: usize, _out_h: usize) -> Option<i32> {
        None
    }
    /// True while the scene wants the mouse captured (hidden, kept inside
    /// the window, raw motion), e.g. in a first-person view.
    fn wants_cursor_grab(&self) -> bool {
        false
    }
    /// Advance simulation by a variable frame `dt` (scenes run their own fixed step).
    fn update(&mut self, dt: f32, input: &mut ActionState);
    /// Geometry stage: `begin_frame` + draw submissions.
    fn render(&mut self, eng: &mut Engine);
    /// 2D pass over the internal framebuffer, after the 3D raster
    /// (e.g. `rail_raster::draw_sprites(&mut eng.fb, ...)`).
    fn render_2d(&mut self, _eng: &mut Engine) {}
    /// Draw HUD onto the upscaled output image.
    fn hud(&mut self, c: &mut Canvas);
    /// Called after each measured frame with its total CPU time.
    fn observe_frame(&mut self, _total_ms: f32) {}
    /// Scene-specific one-line summary for the benchmark report.
    fn report(&self) -> Option<String> {
        None
    }
}
