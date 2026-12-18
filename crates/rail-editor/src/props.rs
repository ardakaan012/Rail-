//! Property editors shared by the Inspector: a row with a label, tooltip,
//! "changed" highlight, reset arrow and right-click menu; number fields with
//! units, typed math and Ctrl (fine) / Shift (coarse) dragging; vector
//! fields with a linked-scale lock; layer grids.

use crate::{icons, theme};
use eframe::egui::{self, DragValue, RichText};
use rail_editor_model::color::Rgba;
use rail_editor_model::props::{linked_scale, parse_number, scrub_speed, Unit};

pub const LABEL_W: f32 = 96.0;
/// Space kept at the end of every row for the reset arrow.
const RESET_W: f32 = 22.0;

/// A copied property value (right-click > Copy / Paste).
#[derive(Clone, Debug, PartialEq)]
pub enum PropValue {
    Num(f64),
    Vec2([f32; 2]),
    Vec3([f32; 3]),
    Color(Rgba),
    Bool(bool),
    Text(String),
}

impl PropValue {
    pub fn as_text(&self) -> String {
        match self {
            PropValue::Num(v) => format!("{v}"),
            PropValue::Vec2(v) => format!("({}, {})", v[0], v[1]),
            PropValue::Vec3(v) => format!("({}, {}, {})", v[0], v[1], v[2]),
            PropValue::Color(c) => c.to_hex(),
            PropValue::Bool(b) => b.to_string(),
            PropValue::Text(t) => t.clone(),
        }
    }
    fn same_kind(&self, o: &PropValue) -> bool {
        std::mem::discriminant(self) == std::mem::discriminant(o)
    }
}

/// What happened in a row's label area.
#[derive(Clone, Debug, PartialEq, Default)]
pub enum RowAction {
    #[default]
    None,
    Reset,
    Paste(PropValue),
}

/// Shared state for rows: the Inspector's search text and the clipboard.
pub struct Rows<'a> {
    pub filter: &'a str,
    pub clip: &'a mut Option<PropValue>,
}

impl Rows<'_> {
    pub fn visible(&self, label: &str) -> bool {
        self.filter.trim().is_empty() || label.to_lowercase().contains(&self.filter.trim().to_lowercase())
    }

    /// One property row. `value` is the current value (for Copy), `changed`
    /// marks a value that differs from the default (highlight + reset
    /// arrow). Returns what the user asked for in the label area.
    pub fn row(&mut self, ui: &mut egui::Ui, label: &str, tip: &str, value: Option<PropValue>, changed: bool, add: impl FnOnce(&mut egui::Ui)) -> RowAction {
        if !self.visible(label) {
            return RowAction::None;
        }
        let mut action = RowAction::None;
        ui.horizontal_top(|ui| {
            let h = ui.spacing().interact_size.y;
            let (rect, resp) = ui.allocate_exact_size(egui::vec2(LABEL_W, h), egui::Sense::click());
            let font = egui::TextStyle::Body.resolve(ui.style());
            if changed {
                ui.painter().rect_filled(egui::Rect::from_min_size(rect.min + egui::vec2(0.0, 4.0), egui::vec2(2.0, h - 8.0)), 1.0, theme::accent());
            }
            let galley = ui.painter().layout(label.to_string(), font, if changed { theme::text() } else { theme::text_dim() }, LABEL_W - 8.0);
            ui.painter().galley(rect.left_center() + egui::vec2(6.0, -galley.size().y / 2.0), galley, theme::text());
            let resp = resp.on_hover_text(if changed { format!("{tip}\n\nChanged from the default. Right-click for Copy, Paste and Reset.") } else { format!("{tip}\n\nRight-click for Copy and Paste.") });
            let clip = self.clip.clone();
            resp.context_menu(|ui| {
                if ui.add_enabled(value.is_some(), egui::Button::new(format!("{}  Copy", icons::COPY))).on_hover_text("Copy this value.").clicked() {
                    if let Some(v) = &value {
                        ui.ctx().copy_text(v.as_text());
                        *self.clip = Some(v.clone());
                    }
                    ui.close_menu();
                }
                let can_paste = matches!((&clip, &value), (Some(c), Some(v)) if c.same_kind(v));
                if ui.add_enabled(can_paste, egui::Button::new(format!("{}  Paste", icons::PASTE))).on_hover_text("Paste a value copied from a property of the same kind.").clicked() {
                    if let Some(c) = clip.clone() {
                        action = RowAction::Paste(c);
                    }
                    ui.close_menu();
                }
                if ui.add_enabled(changed, egui::Button::new(format!("{}  Reset to Default", icons::RESET))).on_hover_text("Go back to the default value.").clicked() {
                    action = RowAction::Reset;
                    ui.close_menu();
                }
            });
            let field_w = (ui.available_width() - RESET_W).max(40.0);
            ui.allocate_ui_with_layout(egui::vec2(field_w, h), egui::Layout::left_to_right(egui::Align::Center), add);
            if changed {
                let r = ui.add(egui::Button::new(RichText::new(icons::RESET).color(theme::accent())).frame(false).min_size(egui::vec2(18.0, h)));
                if r.on_hover_text("Reset to the default value.").clicked() {
                    action = RowAction::Reset;
                }
            }
        });
        action
    }
}

/// How a number is edited.
#[derive(Clone, Copy, Debug)]
pub struct NumSpec {
    pub unit: Unit,
    /// Change per pixel dragged.
    pub speed: f64,
    pub min: f64,
    pub max: f64,
    pub decimals: usize,
}

impl NumSpec {
    pub const fn new(unit: Unit, speed: f64) -> NumSpec {
        NumSpec { unit, speed, min: f64::NEG_INFINITY, max: f64::INFINITY, decimals: 3 }
    }
    pub const fn range(mut self, min: f64, max: f64) -> NumSpec {
        self.min = min;
        self.max = max;
        self
    }
    pub const fn decimals(mut self, d: usize) -> NumSpec {
        self.decimals = d;
        self
    }
}

pub const METERS: NumSpec = NumSpec::new(Unit::Meters, 0.05);
pub const DEGREES: NumSpec = NumSpec::new(Unit::Degrees, 0.5).decimals(1);
pub const FACTOR: NumSpec = NumSpec::new(Unit::None, 0.01);
pub const PIXELS: NumSpec = NumSpec::new(Unit::Pixels, 1.0).decimals(1);

fn modifiers(ui: &egui::Ui) -> (bool, bool) {
    ui.input(|i| (i.modifiers.ctrl || i.modifiers.command, i.modifiers.shift))
}

const NUM_TIP: &str = "Drag left/right to change (hold Ctrl for fine steps, Shift for big steps), or click and type a value. Units and simple math like 2*3 work.";

/// A number: drag to scrub, click to type (with units or math).
pub fn num_field(ui: &mut egui::Ui, v: &mut f64, spec: NumSpec, width: f32) -> egui::Response {
    let (fine, coarse) = modifiers(ui);
    let unit = spec.unit;
    let mut dv = DragValue::new(v).speed(scrub_speed(spec.speed, fine, coarse)).max_decimals(spec.decimals).suffix(unit.suffix()).custom_parser(move |t| parse_number(t, unit));
    if spec.min.is_finite() || spec.max.is_finite() {
        dv = dv.range(spec.min..=spec.max);
    }
    ui.add_sized([width, ui.spacing().interact_size.y], dv).on_hover_text(NUM_TIP)
}

/// A number with a slider (for values with a known range).
pub fn slider(ui: &mut egui::Ui, v: &mut f64, spec: NumSpec, step: f64) -> egui::Response {
    let unit = spec.unit;
    ui.spacing_mut().slider_width = (ui.available_width() - 70.0).clamp(60.0, 220.0);
    let mut s = egui::Slider::new(v, spec.min..=spec.max).suffix(unit.suffix()).max_decimals(spec.decimals).custom_parser(move |t| parse_number(t, unit));
    if step > 0.0 {
        s = s.step_by(step);
    }
    ui.add(s).on_hover_text("Drag the slider, or click the number to type a value.")
}

/// Width for each of `n` fields so the row never gets wider than the panel
/// (egui ignores clicks on anything drawn past the panel's edge).
pub fn field_width(ui: &egui::Ui, n: usize, extra: f32) -> f32 {
    let label = 14.0;
    let gap = ui.spacing().item_spacing.x;
    ((ui.available_width() - extra - n as f32 * (label + 2.0 * gap)) / n as f32).clamp(34.0, 92.0)
}

/// X / Y / Z fields. With `lock` (scale), changing one axis scales the
/// others by the same factor. Returns the widget id of the changed field.
pub fn vec_fields(ui: &mut egui::Ui, vals: &mut [f32], spec: NumSpec, lock: Option<&mut bool>) -> Option<egui::Id> {
    let mut out = None;
    let names = ["X", "Y", "Z", "W"];
    let lock_w = if lock.is_some() { 24.0 } else { 0.0 };
    let w = field_width(ui, vals.len(), lock_w);
    let locked = lock.as_ref().is_some_and(|l| **l);
    let before: Vec<f32> = vals.to_vec();
    ui.horizontal(|ui| {
        if let Some(l) = lock {
            let r = ui.add(egui::Button::new(RichText::new(if *l { icons::LINKED } else { icons::UNLINKED }).color(if *l { theme::accent() } else { theme::text_dim() })).frame(false).min_size(egui::vec2(18.0, 18.0)));
            if r.on_hover_text(if *l { "Linked: changing one axis scales the others by the same amount. Click to unlink." } else { "Click to link the axes, so the shape keeps its proportions." }).clicked() {
                *l = !*l;
            }
        }
        for i in 0..vals.len() {
            ui.label(RichText::new(names[i]).color(theme::axis(i.min(2))).strong());
            let mut x = vals[i] as f64;
            let r = num_field(ui, &mut x, spec, w);
            if r.changed() {
                vals[i] = x as f32;
                out = Some((r.id, i));
            }
        }
    });
    let (id, axis) = out?;
    if locked && vals.len() == 3 {
        let linked = linked_scale([before[0], before[1], before[2]], axis, vals[axis]);
        vals.copy_from_slice(&linked);
    }
    Some(id)
}

/// 32 layers as a 4×8 grid of toggles (collision layers / masks).
pub fn layer_grid(ui: &mut egui::Ui, mask: &mut u32) -> Option<egui::Id> {
    use rail_editor_model::props::{layer_on, set_layer};
    let mut out = None;
    ui.vertical(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(2.0, 2.0);
        for row in 0..4u32 {
            ui.horizontal(|ui| {
                for col in 0..8u32 {
                    let layer = row * 8 + col + 1;
                    let on = layer_on(*mask, layer);
                    let r = ui.add(egui::Button::new(RichText::new(layer.to_string()).size(10.0).color(if on { theme::on_accent() } else { theme::text_dim() })).fill(if on { theme::accent() } else { theme::field() }).min_size(egui::vec2(18.0, 16.0)));
                    if r.on_hover_text(format!("Layer {layer}: {}", if on { "on" } else { "off" })).clicked() {
                        *mask = set_layer(*mask, layer, !on);
                        out = Some(ui.id().with(layer));
                    }
                }
            });
        }
    });
    out
}
