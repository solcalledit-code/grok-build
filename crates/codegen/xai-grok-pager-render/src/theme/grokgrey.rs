//! GrokGrey theme — pure black canvas with TokyoNight accent colors.
//!
//! Fork default (name kept as `grokgrey` for config stability). Backgrounds
//! use a pure black base (`#000000`) with a neutral near-black elevation
//! ramp so panels and code blocks stay distinguishable. Accents match
//! GrokNight for familiar semantic coloring.

use ratatui::style::{Color, Modifier};

use super::tokyonight::Theme;

/// Helper for concise const `Color::Rgb` definitions.
const fn rgb(r: u8, g: u8, b: u8) -> Color {
    Color::Rgb(r, g, b)
}

// GrokGrey palette — pure black base + TokyoNight accent colors.
//
// Background ramp (approx):
//   • terminal = #000000
//   • dark     = #0c0c0c
//   • base     = #000000  (main canvas)
//   • light    = #1c1c1c
//   • hover    = #242424
//   • visual   = #2c2c2c
//
// Accent colors are the original TokyoNight Night hex values (same as GrokNight).
#[allow(dead_code)]
mod palette {
    use super::*;

    // ── Backgrounds (pure black + neutral elevation) ────────────────────
    pub const BG: Color = rgb(0, 0, 0); //  #000000 — terminal / darkest
    pub const BG_DARK: Color = rgb(12, 12, 12); //  #0c0c0c — sunken / code
    pub const BG_STORM_DARK: Color = rgb(8, 8, 8); //  #080808 — scrollbar track
    pub const BG_STORM: Color = rgb(0, 0, 0); //  #000000 — main bg
    pub const BG_HIGHLIGHT: Color = rgb(28, 28, 28); //  #1c1c1c — elevated / highlight

    // ── Text / grays (neutral; primary is pure white) ───────────────────
    pub const FG: Color = rgb(255, 255, 255); // #ffffff — super white primary
    pub const FG_DARK: Color = rgb(255, 255, 255); // #ffffff — body / secondary (same white)
    pub const FG_GUTTER: Color = rgb(65, 65, 65); //  #414141 — dim chrome
    pub const COMMENT: Color = rgb(108, 108, 108); //  #6c6c6c — muted
    pub const DARK3: Color = rgb(90, 90, 90); //  #5a5a5a — medium gray
    pub const DARK5: Color = rgb(120, 120, 120); // #787878 — bright muted

    // ── Accent colors (TokyoNight Night) ─────────────────────────────────
    pub const BLUE: Color = rgb(122, 162, 247); // #7aa2f7
    pub const BLUE0: Color = rgb(61, 89, 161); // #3d59a1
    pub const BLUE1: Color = rgb(58, 149, 171); // #3A95AB
    pub const CYAN: Color = rgb(125, 207, 255); // #7dcfff
    pub const GREEN: Color = rgb(158, 206, 106); // #9ece6a
    pub const GREEN1: Color = rgb(115, 218, 202); // #73daca
    pub const MAGENTA: Color = rgb(187, 154, 247); // #bb9af7
    pub const ORANGE: Color = rgb(255, 158, 100); // #ff9e64
    pub const PURPLE: Color = rgb(157, 124, 216); // #9d7cd8
    pub const RED: Color = rgb(247, 118, 142); // #f7768e
    pub const RED1: Color = rgb(219, 75, 75); // #db4b4b
    pub const TEAL: Color = rgb(26, 188, 156); // #1abc9c
    pub const YELLOW: Color = rgb(224, 175, 104); // #e0af68

    pub const RED_DARK: Color = rgb(66, 14, 20); // #420e14 — quantizes to 256-color red, not gray
    pub const GREEN_DARK: Color = rgb(6, 56, 6); // #063806 — quantizes to 256-color green, not gray
}
use palette::*;

impl Theme {
    /// GrokGrey theme — pure black base with TokyoNight accents.
    ///
    /// Colors are defined in RGB. Call [`Theme::quantized`] to downgrade
    /// them to the terminal's supported color level before rendering.
    pub const fn grokgrey() -> Self {
        Self {
            bg_base: BG_STORM,
            bg_light: BG_HIGHLIGHT,
            bg_dark: BG_DARK,
            bg_highlight: BG_HIGHLIGHT,
            bg_hover: rgb(36, 36, 36), // #242424
            bg_terminal: BG,

            accent_user: FG_DARK,
            accent_assistant: MAGENTA,
            accent_thinking: MAGENTA,
            accent_tool: DARK5,
            accent_system: BLUE,
            accent_error: RED,
            accent_success: GREEN,
            accent_running: MAGENTA,
            accent_skill: BLUE,

            text_primary: FG,
            text_secondary: FG_DARK,

            gray_dim: rgb(88, 88, 88), // #585858 — slightly brighter than FG_GUTTER
            gray: COMMENT,
            gray_bright: DARK5,

            command: YELLOW,
            path: ORANGE,
            running: CYAN,
            warning: YELLOW,

            fuzzy_accent: BLUE,

            accent_plan: rgb(255, 219, 141), // #FFDB8D — golden

            // Same muted grey as the prompt's default flag / `auto` chrome.
            accent_yolo: COMMENT, // #6c6c6c

            accent_verify: rgb(187, 154, 247), // #bb9af7 — violet

            accent_feedback: GREEN1, // #73daca

            accent_remember: Color::Rgb(139, 195, 74), // #8BC34A — Material Design light green

            selection_border: rgb(70, 70, 78),
            prompt_border: rgb(40, 40, 45), // dimmer prompt chrome
            prompt_border_active: rgb(80, 80, 88), // brighter when focused
            hover_border: rgb(32, 32, 36),

            accent_model: TEAL,

            scrollbar_bg: BG_STORM_DARK,
            scrollbar_fg: BG_HIGHLIGHT,

            diff_delete_bg: RED_DARK,
            diff_delete_fg: RED,
            diff_insert_bg: GREEN_DARK,
            diff_insert_fg: GREEN,
            diff_equal_fg: COMMENT,
            diff_gutter_fg: COMMENT,

            bg_visual: rgb(44, 44, 44), // #2c2c2c

            paste_bg: BG_STORM_DARK,
            paste_fg: FG_DARK,
            paste_dim: FG_GUTTER,

            md_heading_h1: TEAL,
            md_heading_h1_mod: Modifier::BOLD,
            md_heading_h2: BLUE,
            md_heading_h2_mod: Modifier::BOLD,
            md_heading_h3: PURPLE,
            md_heading_h3_mod: Modifier::BOLD,
            md_heading_h4: DARK5,
            md_heading_h4_mod: Modifier::BOLD,
            md_heading_h5: COMMENT,
            md_heading_h5_mod: Modifier::BOLD,
            md_heading_h6: DARK3,
            md_heading_h6_mod: Modifier::empty(),
            md_code: BLUE1,
            md_task_checked: GREEN,
            md_task_unchecked: FG_DARK,
            md_muted: COMMENT,
            md_code_bg: BG_DARK,
            md_text: FG_DARK,
            link_fg: rgb(122, 166, 218), // #7aa6da -- soft blue for dark bg
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_grokgrey_bg_base() {
        let theme = Theme::grokgrey();
        assert!(matches!(theme.bg_base, Color::Rgb(0, 0, 0)));
        assert!(matches!(theme.text_primary, Color::Rgb(255, 255, 255)));
        assert!(matches!(theme.text_secondary, Color::Rgb(255, 255, 255)));
    }

    #[test]
    fn test_grokgrey_is_dark() {
        assert!(Theme::grokgrey().is_dark());
    }
}
