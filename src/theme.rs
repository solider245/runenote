//! Obsidian-inspired colours mapped onto rune-kit's `Kit`.

use rune::hex;
use rune_kit::{Kit, PaletteSeed};

pub const DARK_BG: &str = "#1e1e1e";
pub const DARK_SIDEBAR: &str = "#262626";
pub const DARK_BORDER: &str = "#3a3a3a";
pub const DARK_FG: &str = "#dcddde";
pub const DARK_MUTED: &str = "#999999";
pub const DARK_ACCENT: &str = "#8a5cf5";

pub const LIGHT_BG: &str = "#ffffff";
pub const LIGHT_SIDEBAR: &str = "#f6f6f6";
pub const LIGHT_BORDER: &str = "#e0e0e0";
pub const LIGHT_FG: &str = "#222222";
pub const LIGHT_MUTED: &str = "#666666";
pub const LIGHT_ACCENT: &str = "#6f42c1";

pub fn hex_color(s: &str) -> rune::Color {
    hex(s).expect("literal colour")
}

pub fn kit_for(dark: bool) -> Kit {
    let seed = if dark {
        PaletteSeed { bg: hex_color(DARK_BG), fg: hex_color(DARK_FG), accent: hex_color(DARK_ACCENT) }
    } else {
        PaletteSeed { bg: hex_color(LIGHT_BG), fg: hex_color(LIGHT_FG), accent: hex_color(LIGHT_ACCENT) }
    };
    let mut k = Kit::from_palette(seed);
    if dark {
        k.c.bg_base = hex_color(DARK_BG);
        k.c.bg_deep = hex_color(DARK_SIDEBAR);
        k.c.page = hex_color(DARK_BG);
        k.c.border_base = hex_color(DARK_BORDER);
        k.c.text_muted = hex_color(DARK_MUTED);
    } else {
        k.c.bg_base = hex_color(LIGHT_BG);
        k.c.bg_deep = hex_color(LIGHT_SIDEBAR);
        k.c.page = hex_color(LIGHT_BG);
        k.c.border_base = hex_color(LIGHT_BORDER);
        k.c.text_muted = hex_color(LIGHT_MUTED);
    }
    k
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dark_and_light_kits_have_expected_backgrounds() {
        let d = kit_for(true);
        let l = kit_for(false);
        assert_eq!(d.c.page, hex_color(DARK_BG));
        assert_eq!(l.c.page, hex_color(LIGHT_BG));
        assert_ne!(d.c.page, l.c.page);
        assert_eq!(d.c.bg_deep, hex_color(DARK_SIDEBAR));
        assert_eq!(l.c.bg_deep, hex_color(LIGHT_SIDEBAR));
        assert_eq!(d.c.bg_accent, hex_color(DARK_ACCENT));
        assert_eq!(l.c.bg_accent, hex_color(LIGHT_ACCENT));
    }

    #[test]
    fn kit_marks_dark_appearance() {
        assert!(kit_for(true).dark);
        assert!(!kit_for(false).dark);
    }
}
