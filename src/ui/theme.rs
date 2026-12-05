//! Colors and sizes for the popup.
//!
//! This module stays platform-neutral by design.

/// The scrollbar track width uses layout units.
pub const SCROLLBAR_W: i32 = 4;

/// The minimum scrollbar thumb height uses layout units.
pub const SCROLLBAR_MIN_THUMB: i32 = 16;

/// Complete appearance for one theme.
#[derive(Debug, Clone, PartialEq)]
pub struct Theme {
    /// Opaque RGB color that fills the panel.
    pub background: (u8, u8, u8),
    /// RGB color for the panel edge.
    pub border: (u8, u8, u8),
    /// RGB color for card and row separators.
    pub separator: (u8, u8, u8),

    /// RGB color for the headword in the card.
    pub headword_text: (u8, u8, u8),
    /// RGB color for the reading in the card.
    pub reading_text: (u8, u8, u8),
    /// RGB color for Gloss text in the top card.
    pub body_text: (u8, u8, u8),
    /// RGB color for the Dictionary name label.
    pub dict_label_text: (u8, u8, u8),
    /// RGB color for collapsed rows.
    pub collapsed_text: (u8, u8, u8),
    /// RGB color for frequency, POS, and the `…` marker.
    pub dimmed_text: (u8, u8, u8),
    /// RGB color for the frequency badge.
    pub frequency_text: (u8, u8, u8),

    /// Font family. Both themes use Yu Gothic UI.
    pub font_name: String,
    /// Font size for the card headword.
    pub headword_size: f32,
    /// Font size for the Kana reading line.
    pub reading_size: f32,
    /// Font size for reading and gloss text.
    pub body_size: f32,
    /// Font size for the Dictionary name label.
    pub dict_label_size: f32,
    /// Font size for collapsed rows and metadata.
    pub collapsed_size: f32,
    /// Font size for frequency and POS tags.
    pub dimmed_size: f32,
    /// Font size for the frequency badge.
    pub frequency_size: f32,

    /// DirectWrite weight from 100 through 900.
    pub headword_weight: u16,
    pub reading_weight: u16,
    pub body_weight: u16,
    pub dict_label_weight: u16,
    pub collapsed_weight: u16,
    pub dimmed_weight: u16,
    pub frequency_weight: u16,

    /// DirectWrite italic flag.
    pub headword_italic: bool,
    pub reading_italic: bool,
    pub body_italic: bool,
    pub dict_label_italic: bool,
    pub collapsed_italic: bool,
    pub dimmed_italic: bool,
    pub frequency_italic: bool,

    /// The inner panel padding uses layout units.
    pub padding: i32,
    /// Corner radius. It must match `window::CORNER_RADIUS`.
    pub corner_radius: i32,
    /// The horizontal rule thickness uses layout units.
    pub separator_height: f32,
    /// The panel border stroke width uses layout units.
    pub border_width: f32,
    /// Window opacity from 0.0 through 1.0.
    pub opacity: f32,

    /// Overlay color for the pass-1 capture box.
    pub scan_pass1: (u8, u8, u8),
    /// Overlay color for a forward tile.
    pub scan_tile: (u8, u8, u8),
    /// Overlay color for the resolved word.
    pub scan_anchor: (u8, u8, u8),
    /// Overlay color for the defined chars.
    pub scan_match: (u8, u8, u8),
    /// This field sets the color for the selection highlight and Entry check.
    pub accent: (u8, u8, u8),
}

impl Theme {
    /// Default dark theme from spec M3-D6.
    pub fn dark() -> Theme {
        Theme {
            background: (24, 24, 28),
            border: (60, 60, 68),
            separator: (50, 50, 56),
            headword_text: (240, 240, 245),
            reading_text: (170, 175, 185),
            body_text: (210, 212, 218),
            dict_label_text: (130, 170, 220),
            collapsed_text: (150, 152, 160),
            dimmed_text: (110, 112, 120),
            frequency_text: (110, 112, 120),
            font_name: "Yu Gothic UI".to_string(),
            headword_size: 20.0,
            reading_size: 15.0,
            body_size: 15.0,
            dict_label_size: 13.0,
            collapsed_size: 13.0,
            dimmed_size: 13.0,
            frequency_size: 13.0,
            headword_weight: 400,
            reading_weight: 400,
            body_weight: 400,
            dict_label_weight: 400,
            collapsed_weight: 400,
            dimmed_weight: 400,
            frequency_weight: 400,
            headword_italic: false,
            reading_italic: false,
            body_italic: false,
            dict_label_italic: false,
            collapsed_italic: false,
            dimmed_italic: false,
            frequency_italic: false,
            padding: 12,
            corner_radius: 12,
            separator_height: 1.0,
            border_width: 1.0,
            opacity: 0.9,
            scan_pass1: (110, 150, 200),
            scan_tile: (240, 160, 50),
            scan_anchor: (255, 240, 120),
            scan_match: (80, 190, 255),
            accent: (80, 190, 255),
        }
    }

    /// TOML can override this theme.
    pub fn light() -> Theme {
        Theme {
            background: (250, 250, 252),
            border: (210, 210, 215),
            separator: (225, 225, 230),
            headword_text: (20, 20, 24),
            reading_text: (90, 92, 100),
            body_text: (40, 42, 48),
            dict_label_text: (30, 90, 160),
            collapsed_text: (100, 102, 110),
            dimmed_text: (150, 152, 158),
            frequency_text: (150, 152, 158),
            font_name: "Yu Gothic UI".to_string(),
            headword_size: 20.0,
            reading_size: 15.0,
            body_size: 15.0,
            dict_label_size: 13.0,
            collapsed_size: 13.0,
            dimmed_size: 13.0,
            frequency_size: 13.0,
            headword_weight: 400,
            reading_weight: 400,
            body_weight: 400,
            dict_label_weight: 400,
            collapsed_weight: 400,
            dimmed_weight: 400,
            frequency_weight: 400,
            headword_italic: false,
            reading_italic: false,
            body_italic: false,
            dict_label_italic: false,
            collapsed_italic: false,
            dimmed_italic: false,
            frequency_italic: false,
            padding: 12,
            corner_radius: 12,
            separator_height: 1.0,
            border_width: 1.0,
            opacity: 0.9,
            scan_pass1: (70, 100, 150),
            scan_tile: (210, 110, 20),
            scan_anchor: (200, 20, 20),
            scan_match: (0, 120, 255),
            accent: (0, 120, 255),
        }
    }
}

/// Built-in preset theme slugs embedded from `themes/*.css`.
pub const PRESET_THEMES: &[&str] = &[
    "midnight-purple",
    "ocean-breeze",
    "sakura-light",
    "warm-paper",
    "catppuccin-mocha",
    "catppuccin-latte",
    "tokyo-night",
    "nord",
    "matcha-green",
    "gruvbox-dark",
];

/// Returns embedded CSS for a built-in preset theme slug.
pub fn preset_theme_css(name: &str) -> Option<&'static str> {
    match name {
        "midnight-purple" => Some(include_str!("../../themes/midnight-purple.css")),
        "ocean-breeze" => Some(include_str!("../../themes/ocean-breeze.css")),
        "sakura-light" => Some(include_str!("../../themes/sakura-light.css")),
        "warm-paper" => Some(include_str!("../../themes/warm-paper.css")),
        "catppuccin-mocha" => Some(include_str!("../../themes/catppuccin-mocha.css")),
        "catppuccin-latte" => Some(include_str!("../../themes/catppuccin-latte.css")),
        "tokyo-night" => Some(include_str!("../../themes/tokyo-night.css")),
        "nord" => Some(include_str!("../../themes/nord.css")),
        "matcha-green" => Some(include_str!("../../themes/matcha-green.css")),
        "gruvbox-dark" => Some(include_str!("../../themes/gruvbox-dark.css")),
        _ => None,
    }
}

/// Returns true when a preset uses the light base theme.
pub fn is_light_preset(name: &str) -> bool {
    matches!(name, "sakura-light" | "catppuccin-latte")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn all_preset_themes_parse_without_errors() {
        for &slug in PRESET_THEMES {
            let css = preset_theme_css(slug).expect("preset CSS must exist");
            let mut theme = if is_light_preset(slug) {
                Theme::light()
            } else {
                Theme::dark()
            };
            let errors = crate::ui::css::parse(css, &mut theme);
            assert!(errors.is_empty(), "preset {slug} had CSS errors: {errors:?}");
        }
        assert!(preset_theme_css("dark").is_none());
        assert!(preset_theme_css("light").is_none());
        assert!(preset_theme_css("custom").is_none());
    }
}

