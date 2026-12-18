//! Fonts and the editor theme.
//!
//! All colors, spacing, rounding and font sizes come from
//! [`rail_editor_model::style::Tokens`]; this module only turns them into
//! egui styles. The current tokens live in one place ([`set`] / [`tokens`]),
//! so switching the theme in Editor Settings re-skins everything at once.
//!
//! Text uses Inter, an OpenType (.otf) font bundled with the editor
//! (SIL Open Font License, see assets/fonts/OFL.txt). egui's own fonts stay
//! behind it as fallbacks for icons and symbols.

use eframe::egui::{self, Color32, CornerRadius, FontData, FontDefinitions, FontFamily, FontId, Stroke, TextStyle};
use rail_editor_model::style::{Rgb, Tokens};
use std::sync::RwLock;

const INTER_REGULAR: &[u8] = include_bytes!("../assets/fonts/Inter-Regular.otf");
const INTER_SEMIBOLD: &[u8] = include_bytes!("../assets/fonts/Inter-SemiBold.otf");

static CURRENT: RwLock<Option<Tokens>> = RwLock::new(None);

/// The tokens in use (Rail Black until [`set`] is called).
pub fn tokens() -> Tokens {
    match CURRENT.read() {
        Ok(g) => g.unwrap_or_else(|| Tokens::preset(rail_editor_model::style::ThemeKind::Black)),
        Err(_) => Tokens::preset(rail_editor_model::style::ThemeKind::Black),
    }
}

pub fn set(t: Tokens) {
    if let Ok(mut g) = CURRENT.write() {
        *g = Some(t);
    }
}

pub fn c(rgb: Rgb) -> Color32 {
    Color32::from_rgb(rgb.0, rgb.1, rgb.2)
}

pub fn ca(rgb: Rgb, alpha: u8) -> Color32 {
    Color32::from_rgba_unmultiplied(rgb.0, rgb.1, rgb.2, alpha)
}

// ---- named roles (use these instead of literal colors)
pub fn text() -> Color32 {
    c(tokens().text)
}
pub fn text_dim() -> Color32 {
    c(tokens().text_dim)
}
pub fn accent() -> Color32 {
    c(tokens().accent)
}
pub fn on_accent() -> Color32 {
    c(tokens().on_accent)
}
pub fn header() -> Color32 {
    c(tokens().bg_window)
}
pub fn panel() -> Color32 {
    c(tokens().bg_panel)
}
pub fn field() -> Color32 {
    c(tokens().surface)
}
pub fn border() -> Color32 {
    c(tokens().border)
}
pub fn viewport_bg() -> Color32 {
    c(tokens().viewport_bg)
}
pub fn success() -> Color32 {
    c(tokens().success)
}
pub fn warning() -> Color32 {
    c(tokens().warning)
}
pub fn error() -> Color32 {
    c(tokens().error)
}
/// Selection outline, hovered gizmo handle, focus ring.
pub fn select() -> Color32 {
    accent()
}
pub fn axis(i: usize) -> Color32 {
    let t = tokens();
    c([t.axis_x, t.axis_y, t.axis_z][i.min(2)])
}
pub fn grid(major: bool) -> Color32 {
    let t = tokens();
    ca(t.grid_line, if major { t.grid_major_alpha } else { t.grid_minor_alpha })
}
/// Small dark label plates drawn over the viewport.
pub fn overlay_bg() -> Color32 {
    Color32::from_rgba_unmultiplied(10, 10, 12, 215)
}
pub fn game_frame() -> Color32 {
    c(tokens().game_frame)
}

/// Font family for titles and headers.
pub fn bold() -> FontFamily {
    FontFamily::Name("bold".into())
}

pub fn install_fonts(ctx: &egui::Context) {
    let mut fonts = FontDefinitions::default();
    fonts.font_data.insert("Inter".to_owned(), FontData::from_static(INTER_REGULAR).into());
    fonts.font_data.insert("Inter SemiBold".to_owned(), FontData::from_static(INTER_SEMIBOLD).into());
    let fallbacks = fonts.families.get(&FontFamily::Proportional).cloned().unwrap_or_default();
    fonts.families.entry(FontFamily::Proportional).or_default().insert(0, "Inter".to_owned());
    let mut bold_list = vec!["Inter SemiBold".to_owned()];
    bold_list.extend(fallbacks);
    fonts.families.insert(bold(), bold_list);
    ctx.set_fonts(fonts);
}

/// Make `t` current and build the egui style from it.
pub fn apply_style(ctx: &egui::Context, font_size: f32, t: Tokens) {
    set(t);
    ctx.set_theme(if t.dark { egui::Theme::Dark } else { egui::Theme::Light });
    let mut style = (*ctx.style()).clone();
    style.text_styles = [
        (TextStyle::Small, FontId::new(font_size + t.font_small_delta, FontFamily::Proportional)),
        (TextStyle::Body, FontId::new(font_size, FontFamily::Proportional)),
        (TextStyle::Button, FontId::new(font_size, FontFamily::Proportional)),
        (TextStyle::Heading, FontId::new(font_size + t.font_heading_delta, bold())),
        (TextStyle::Monospace, FontId::new(font_size + t.font_mono_delta, FontFamily::Monospace)),
    ]
    .into();
    style.spacing.item_spacing = egui::vec2(t.item_spacing[0], t.item_spacing[1]);
    style.spacing.button_padding = egui::vec2(t.button_padding[0], t.button_padding[1]);
    style.spacing.interact_size.y = font_size + 9.0;
    style.spacing.window_margin = egui::Margin::same(t.panel_margin as i8 + 4);

    let v = &mut style.visuals;
    *v = if t.dark { egui::Visuals::dark() } else { egui::Visuals::light() };
    let r = CornerRadius::same(t.rounding_widget as u8);
    v.panel_fill = c(t.bg_panel);
    v.window_fill = c(t.bg_panel);
    v.window_stroke = Stroke::new(1.0_f32, c(t.border));
    v.window_corner_radius = CornerRadius::same(t.rounding_window as u8);
    v.menu_corner_radius = CornerRadius::same(t.rounding_window as u8);
    v.extreme_bg_color = c(t.surface);
    v.faint_bg_color = c(t.surface);
    v.code_bg_color = c(t.surface);
    v.override_text_color = Some(c(t.text));
    v.hyperlink_color = c(t.accent);
    v.warn_fg_color = c(t.warning);
    v.error_fg_color = c(t.error);
    v.selection.bg_fill = ca(t.accent, if t.dark { 110 } else { 120 });
    v.selection.stroke = Stroke::new(1.0_f32, c(t.accent));
    v.text_cursor.stroke = Stroke::new(2.0_f32, c(t.accent));
    for w in [&mut v.widgets.noninteractive, &mut v.widgets.inactive, &mut v.widgets.hovered, &mut v.widgets.active, &mut v.widgets.open] {
        w.corner_radius = r;
    }
    v.widgets.noninteractive.bg_fill = c(t.bg_panel);
    v.widgets.noninteractive.weak_bg_fill = c(t.bg_panel);
    v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, c(t.border));
    v.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, c(t.text));
    v.widgets.inactive.weak_bg_fill = c(t.surface);
    v.widgets.inactive.bg_fill = c(t.surface);
    v.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, c(t.border));
    v.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, c(t.text));
    v.widgets.hovered.weak_bg_fill = c(t.surface_hover);
    v.widgets.hovered.bg_fill = c(t.surface_hover);
    v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, c(t.accent));
    v.widgets.hovered.fg_stroke = Stroke::new(1.5_f32, c(t.text));
    v.widgets.active.weak_bg_fill = c(t.accent);
    v.widgets.active.bg_fill = c(t.accent);
    v.widgets.active.bg_stroke = Stroke::new(1.0_f32, c(t.accent));
    v.widgets.active.fg_stroke = Stroke::new(1.5_f32, c(t.on_accent));
    v.widgets.open.weak_bg_fill = c(t.surface_hover);
    v.widgets.open.bg_fill = c(t.surface_hover);
    v.widgets.open.bg_stroke = Stroke::new(1.0_f32, c(t.accent));
    ctx.set_style(style);
}
