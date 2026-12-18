//! Editor settings that persist between runs (Edit > Editor Settings).

use rail_editor_model::style::ThemeChoice;

/// User-adjustable editor settings.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct EditorSettings {
    /// Extra zoom on top of the monitor's own scale (HiDPI is automatic).
    pub ui_scale: f32,
    /// Size of normal text in points.
    pub font_size: f32,
    /// Theme and accent color.
    pub theme: ThemeChoice,
}

impl Default for EditorSettings {
    fn default() -> Self {
        EditorSettings { ui_scale: 1.0, font_size: 15.0, theme: ThemeChoice::default() }
    }
}

pub const UI_SCALE_RANGE: std::ops::RangeInclusive<f32> = 0.75..=2.0;
pub const FONT_SIZE_RANGE: std::ops::RangeInclusive<f32> = 12.0..=20.0;

impl EditorSettings {
    /// Keep values inside the ranges the settings window offers.
    pub fn clamped(self) -> Self {
        EditorSettings {
            ui_scale: clamp_or(self.ui_scale, UI_SCALE_RANGE, 1.0),
            font_size: clamp_or(self.font_size, FONT_SIZE_RANGE, 15.0),
            theme: self.theme,
        }
    }

    /// Read from stored strings (missing or broken values fall back to defaults).
    pub fn from_strings(ui_scale: Option<String>, font_size: Option<String>, theme: Option<String>) -> Self {
        let d = EditorSettings::default();
        EditorSettings {
            ui_scale: ui_scale.and_then(|s| s.trim().parse().ok()).unwrap_or(d.ui_scale),
            font_size: font_size.and_then(|s| s.trim().parse().ok()).unwrap_or(d.font_size),
            theme: theme.map(|t| ThemeChoice::from_text(&t)).unwrap_or_default(),
        }
        .clamped()
    }
}

fn clamp_or(v: f32, r: std::ops::RangeInclusive<f32>, fallback: f32) -> f32 {
    if v.is_finite() {
        v.clamp(*r.start(), *r.end())
    } else {
        fallback
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn defaults_are_readable() {
        let s = EditorSettings::default();
        assert!((14.0..=16.0).contains(&s.font_size));
        assert_eq!(s.ui_scale, 1.0);
    }

    #[test]
    fn stored_values_are_parsed_and_clamped() {
        let s = EditorSettings::from_strings(Some("1.5".into()), Some(" 16 ".into()), Some("cyan".into()));
        assert_eq!((s.ui_scale, s.font_size, s.theme.kind), (1.5, 16.0, rail_editor_model::style::ThemeKind::Cyan));
        let s = EditorSettings::from_strings(Some("9".into()), Some("3".into()), None);
        assert_eq!((s.ui_scale, s.font_size), (2.0, 12.0));
        let s = EditorSettings::from_strings(Some("NaN".into()), Some("abc".into()), Some("??".into()));
        assert_eq!(s, EditorSettings::default());
        assert_eq!(EditorSettings::from_strings(None, None, None), EditorSettings::default());
    }
}
