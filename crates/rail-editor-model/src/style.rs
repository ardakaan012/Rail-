//! Design tokens for the editor UI: every color, spacing, rounding and font
//! size the editor uses comes from one [`Tokens`] value, so the whole UI can
//! be re-skinned from here. The egui side (`rail-editor/src/theme.rs`) only
//! converts these numbers into egui styles.
//!
//! Three built-in themes: Rail Black (default), Rail Cyan and Rail Light.
//! The accent color can be replaced in any of them.

/// An sRGB color, 8 bits per channel.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct Rgb(pub u8, pub u8, pub u8);

impl Rgb {
    pub const fn hex(v: u32) -> Rgb {
        Rgb((v >> 16) as u8, (v >> 8) as u8, v as u8)
    }

    /// `#RRGGBB`.
    pub fn to_hex(self) -> String {
        format!("#{:02X}{:02X}{:02X}", self.0, self.1, self.2)
    }

    /// Parse `#RRGGBB`, `RRGGBB` or `#RGB`.
    pub fn parse_hex(s: &str) -> Option<Rgb> {
        let s = s.trim().trim_start_matches('#');
        let v = u32::from_str_radix(s, 16).ok()?;
        match s.len() {
            6 => Some(Rgb::hex(v)),
            3 => {
                let (r, g, b) = ((v >> 8) & 15, (v >> 4) & 15, v & 15);
                Some(Rgb((r * 17) as u8, (g * 17) as u8, (b * 17) as u8))
            }
            _ => None,
        }
    }

    /// Relative luminance (WCAG 2).
    pub fn luminance(self) -> f32 {
        fn lin(c: u8) -> f32 {
            let c = c as f32 / 255.0;
            if c <= 0.039_28 {
                c / 12.92
            } else {
                ((c + 0.055) / 1.055).powf(2.4)
            }
        }
        0.2126 * lin(self.0) + 0.7152 * lin(self.1) + 0.0722 * lin(self.2)
    }

    /// Mix toward `other` by `t` (0 = self, 1 = other).
    pub fn mix(self, other: Rgb, t: f32) -> Rgb {
        let m = |a: u8, b: u8| (a as f32 + (b as f32 - a as f32) * t.clamp(0.0, 1.0)).round() as u8;
        Rgb(m(self.0, other.0), m(self.1, other.1), m(self.2, other.2))
    }

    /// `0x00RRGGBB`, the software renderer's pixel format.
    pub fn to_u32(self) -> u32 {
        ((self.0 as u32) << 16) | ((self.1 as u32) << 8) | self.2 as u32
    }
}

/// WCAG contrast ratio between two colors (1 = none, 21 = black on white).
pub fn contrast(a: Rgb, b: Rgb) -> f32 {
    let (la, lb) = (a.luminance(), b.luminance());
    let (hi, lo) = if la > lb { (la, lb) } else { (lb, la) };
    (hi + 0.05) / (lo + 0.05)
}

/// Built-in themes.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ThemeKind {
    Black,
    Cyan,
    Light,
}

impl ThemeKind {
    pub const ALL: [ThemeKind; 3] = [ThemeKind::Black, ThemeKind::Cyan, ThemeKind::Light];

    pub fn label(self) -> &'static str {
        match self {
            ThemeKind::Black => "Rail Black",
            ThemeKind::Cyan => "Rail Cyan",
            ThemeKind::Light => "Rail Light",
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            ThemeKind::Black => "black",
            ThemeKind::Cyan => "cyan",
            ThemeKind::Light => "light",
        }
    }

    pub fn from_key(s: &str) -> Option<ThemeKind> {
        ThemeKind::ALL.into_iter().find(|k| k.key() == s.trim())
    }

    /// The accent this theme ships with.
    pub fn default_accent(self) -> Rgb {
        match self {
            ThemeKind::Black => Rgb::hex(0xFFA11F),
            ThemeKind::Cyan => Rgb::hex(0x28C8E0),
            ThemeKind::Light => Rgb::hex(0xE08600),
        }
    }
}

/// Code colors for the script editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct SyntaxColors {
    pub plain: Rgb,
    pub keyword: Rgb,
    pub number: Rgb,
    pub string: Rgb,
    pub comment: Rgb,
    pub function: Rgb,
    pub type_name: Rgb,
    pub annotation: Rgb,
}

/// Every look-and-feel value of the editor.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Tokens {
    pub kind: ThemeKind,
    pub dark: bool,
    // surfaces
    pub bg_window: Rgb,
    pub bg_panel: Rgb,
    pub surface: Rgb,
    pub surface_hover: Rgb,
    pub border: Rgb,
    // text
    pub text: Rgb,
    pub text_dim: Rgb,
    // roles
    pub accent: Rgb,
    /// Text drawn on top of an accent fill.
    pub on_accent: Rgb,
    pub success: Rgb,
    pub warning: Rgb,
    pub error: Rgb,
    // viewport
    pub viewport_bg: Rgb,
    pub grid_minor_alpha: u8,
    pub grid_major_alpha: u8,
    pub grid_line: Rgb,
    pub axis_x: Rgb,
    pub axis_y: Rgb,
    pub axis_z: Rgb,
    /// Frame of the game area in the 2D view.
    pub game_frame: Rgb,
    pub syntax: SyntaxColors,
    // sizes
    pub item_spacing: [f32; 2],
    pub button_padding: [f32; 2],
    pub panel_margin: f32,
    pub rounding_widget: f32,
    pub rounding_window: f32,
    /// Font size offsets from the body size chosen in Editor Settings.
    pub font_small_delta: f32,
    pub font_heading_delta: f32,
    pub font_mono_delta: f32,
}

impl Tokens {
    pub fn preset(kind: ThemeKind) -> Tokens {
        let dark_syntax = SyntaxColors {
            plain: Rgb::hex(0xE6E6E9),
            keyword: Rgb::hex(0xFF8F6B),
            number: Rgb::hex(0xF5C542),
            string: Rgb::hex(0x9BD67E),
            comment: Rgb::hex(0x7D808A),
            function: Rgb::hex(0x7FB4FF),
            type_name: Rgb::hex(0x6FD6D0),
            annotation: Rgb::hex(0xD49CFF),
        };
        let base = Tokens {
            kind,
            dark: true,
            bg_window: Rgb::hex(0x0B0B0D),
            bg_panel: Rgb::hex(0x121316),
            surface: Rgb::hex(0x1A1B1F),
            surface_hover: Rgb::hex(0x202227),
            border: Rgb::hex(0x26282D),
            text: Rgb::hex(0xE6E6E9),
            text_dim: Rgb::hex(0x8E9099),
            accent: kind.default_accent(),
            on_accent: Rgb::hex(0x0B0B0D),
            success: Rgb::hex(0x4CC38A),
            warning: Rgb::hex(0xF5C542),
            error: Rgb::hex(0xF0524D),
            viewport_bg: Rgb::hex(0x16171A),
            grid_minor_alpha: 16,
            grid_major_alpha: 34,
            grid_line: Rgb::hex(0xFFFFFF),
            axis_x: Rgb::hex(0xE8474A),
            axis_y: Rgb::hex(0x5CC45C),
            axis_z: Rgb::hex(0x4A7CF0),
            game_frame: Rgb::hex(0x8A6CF0),
            syntax: dark_syntax,
            item_spacing: [8.0, 6.0],
            button_padding: [8.0, 4.0],
            panel_margin: 6.0,
            rounding_widget: 4.0,
            rounding_window: 6.0,
            font_small_delta: -2.0,
            font_heading_delta: 4.0,
            font_mono_delta: -1.0,
        };
        match kind {
            ThemeKind::Black => base,
            ThemeKind::Cyan => Tokens {
                bg_window: Rgb::hex(0x0A0C0F),
                bg_panel: Rgb::hex(0x10141A),
                surface: Rgb::hex(0x171C23),
                surface_hover: Rgb::hex(0x1C2128),
                border: Rgb::hex(0x242B35),
                viewport_bg: Rgb::hex(0x13171C),
                ..base
            },
            ThemeKind::Light => Tokens {
                dark: false,
                bg_window: Rgb::hex(0xE4E5E8),
                bg_panel: Rgb::hex(0xF4F4F6),
                surface: Rgb::hex(0xFFFFFF),
                surface_hover: Rgb::hex(0xE9EAEE),
                border: Rgb::hex(0xC9CBD1),
                text: Rgb::hex(0x1B1C1F),
                text_dim: Rgb::hex(0x585B64),
                on_accent: Rgb::hex(0x1B1C1F),
                success: Rgb::hex(0x14683F),
                warning: Rgb::hex(0x7A5300),
                error: Rgb::hex(0xA82220),
                viewport_bg: Rgb::hex(0x3A3C42),
                syntax: SyntaxColors {
                    plain: Rgb::hex(0x1B1C1F),
                    keyword: Rgb::hex(0xB3361A),
                    number: Rgb::hex(0x8A5A00),
                    string: Rgb::hex(0x2E7A1F),
                    comment: Rgb::hex(0x6E717A),
                    function: Rgb::hex(0x1F5FC4),
                    type_name: Rgb::hex(0x0F7A74),
                    annotation: Rgb::hex(0x7A3BC2),
                },
                ..base
            },
        }
    }

    /// The same theme with another accent. Text on the accent switches
    /// between dark and light so it stays readable.
    pub fn with_accent(mut self, accent: Rgb) -> Tokens {
        self.accent = accent;
        let dark = Rgb::hex(0x0B0B0D);
        let light = Rgb::hex(0xFFFFFF);
        self.on_accent = if contrast(dark, accent) >= contrast(light, accent) { dark } else { light };
        self
    }

    /// Text colors that must stay readable, with the backgrounds they are
    /// drawn on and the minimum contrast ratio (WCAG AA: 4.5 for normal text).
    pub fn readability_pairs(&self) -> Vec<(&'static str, Rgb, Rgb, f32)> {
        let mut v = Vec::new();
        for (bg_name, bg) in [("window", self.bg_window), ("panel", self.bg_panel), ("surface", self.surface), ("hover", self.surface_hover)] {
            v.push((bg_name, self.text, bg, 4.5));
            v.push((bg_name, self.text_dim, bg, 4.5));
            for c in [self.error, self.warning, self.success] {
                v.push((bg_name, c, bg, 4.5));
            }
        }
        v.push(("accent", self.on_accent, self.accent, 4.5));
        for c in [self.syntax.plain, self.syntax.keyword, self.syntax.number, self.syntax.string, self.syntax.function, self.syntax.type_name, self.syntax.annotation] {
            v.push(("code", c, self.surface, 4.5));
        }
        v.push(("code comment", self.syntax.comment, self.surface, 3.0));
        v
    }

    /// Pairs below their minimum contrast (empty when everything is readable).
    pub fn contrast_problems(&self) -> Vec<String> {
        self.readability_pairs()
            .into_iter()
            .filter(|(_, fg, bg, min)| contrast(*fg, *bg) < *min)
            .map(|(name, fg, bg, min)| format!("{} on {name} {}: {:.2} < {min}", fg.to_hex(), bg.to_hex(), contrast(fg, bg)))
            .collect()
    }
}

/// The theme the user picked: a built-in theme plus an optional accent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ThemeChoice {
    pub kind: ThemeKind,
    pub accent: Option<Rgb>,
}

impl Default for ThemeChoice {
    fn default() -> Self {
        ThemeChoice { kind: ThemeKind::Black, accent: None }
    }
}

impl ThemeChoice {
    pub fn tokens(self) -> Tokens {
        let t = Tokens::preset(self.kind);
        match self.accent {
            Some(a) => t.with_accent(a),
            None => t,
        }
    }

    /// Stored as `black` or `black #RRGGBB`.
    pub fn to_text(self) -> String {
        match self.accent {
            Some(a) => format!("{} {}", self.kind.key(), a.to_hex()),
            None => self.kind.key().to_string(),
        }
    }

    pub fn from_text(s: &str) -> ThemeChoice {
        let mut parts = s.split_whitespace();
        let kind = parts.next().and_then(ThemeKind::from_key).unwrap_or(ThemeKind::Black);
        let accent = parts.next().and_then(Rgb::parse_hex);
        ThemeChoice { kind, accent }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn rail_black_uses_the_specified_colors() {
        let t = Tokens::preset(ThemeKind::Black);
        assert_eq!(t.bg_window, Rgb::hex(0x0B0B0D));
        assert_eq!(t.bg_panel, Rgb::hex(0x121316));
        assert_eq!(t.surface, Rgb::hex(0x1A1B1F));
        assert_eq!(t.border, Rgb::hex(0x26282D));
        assert_eq!(t.text, Rgb::hex(0xE6E6E9));
        assert_eq!(t.text_dim, Rgb::hex(0x8E9099));
        assert_eq!(t.accent, Rgb::hex(0xFFA11F));
        assert_eq!((t.success, t.warning, t.error), (Rgb::hex(0x4CC38A), Rgb::hex(0xF5C542), Rgb::hex(0xF0524D)));
        assert_eq!(Tokens::preset(ThemeKind::Cyan).accent, Rgb::hex(0x28C8E0));
    }

    #[test]
    fn every_theme_keeps_text_readable() {
        for kind in ThemeKind::ALL {
            let problems = Tokens::preset(kind).contrast_problems();
            assert!(problems.is_empty(), "{}: {problems:#?}", kind.label());
        }
    }

    #[test]
    fn custom_accents_keep_their_label_readable() {
        for hex in [0xFFFFFF, 0x000000, 0xFF0000, 0x00FF00, 0x0000FF, 0xFFFF00, 0x7F7F7F, 0x28C8E0] {
            let t = Tokens::preset(ThemeKind::Black).with_accent(Rgb::hex(hex));
            assert!(contrast(t.on_accent, t.accent) >= 4.5, "{hex:06X}");
        }
    }

    #[test]
    fn hex_and_choice_round_trip() {
        assert_eq!(Rgb::parse_hex("#ffa11f"), Some(Rgb::hex(0xFFA11F)));
        assert_eq!(Rgb::parse_hex("f80"), Some(Rgb(0xFF, 0x88, 0x00)));
        assert_eq!(Rgb::parse_hex("nope"), None);
        assert_eq!(Rgb::hex(0x28C8E0).to_hex(), "#28C8E0");
        let c = ThemeChoice { kind: ThemeKind::Light, accent: Some(Rgb::hex(0x123456)) };
        assert_eq!(ThemeChoice::from_text(&c.to_text()), c);
        assert_eq!(ThemeChoice::from_text("garbage"), ThemeChoice::default());
        assert!((contrast(Rgb::hex(0), Rgb::hex(0xFFFFFF)) - 21.0).abs() < 0.01);
    }
}
