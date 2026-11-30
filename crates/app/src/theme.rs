//! Palette, type scale, shape and spacing tokens.
#![allow(dead_code)]

use gpui::{Hsla, Pixels, Rgba, px, rgb};

// Palette ------------------------------------------------------------------------------------

/// Window background.
pub fn ai() -> Hsla {
    rgb(0x000000).into()
}
/// Surfaces: sheets, hovered rows, poster placeholder (kisetsu Subtle `--surface`).
pub fn kon() -> Hsla {
    rgb(0x161820).into()
}
/// Controls at rest, selected tab ground (kisetsu Subtle `--raised`).
pub fn kon_raised() -> Hsla {
    rgb(0x22242C).into()
}
/// Dividers and control edges (kisetsu Subtle `--line-soft`).
pub fn line() -> Hsla {
    rgb(0x23262D).into()
}
/// Primary text.
pub fn washi() -> Hsla {
    rgb(0xECE5D6).into()
}
/// Secondary text, counts.
pub fn nezumi() -> Hsla {
    rgb(0x9A9CB0).into()
}
/// Secondary text one step brighter: a hovered card's meta line (kisetsu `--text-2`).
pub fn nezumi_light() -> Hsla {
    rgb(0xC5C7CD).into()
}
/// The one app accent.
pub fn kaki() -> Hsla {
    rgb(0xF08A3E).into()
}
/// Watched check marks only.
pub fn matcha() -> Hsla {
    rgb(0x9CC27A).into()
}
/// Errors only.
pub fn beni() -> Hsla {
    rgb(0xE8707A).into()
}

pub const KAKI_RGB: Rgba = Rgba { r: 0.941, g: 0.541, b: 0.243, a: 1.0 };

// Type ---------------------------------------------------------------------------------------

pub const FONT_SANS: &str = "IBM Plex Sans";
pub const FONT_CONDENSED: &str = "IBM Plex Sans Condensed";

pub const TEXT_META: Pixels = px(12.);
pub const TEXT_SECONDARY: Pixels = px(13.);
pub const TEXT_BODY: Pixels = px(14.);
pub const TEXT_CARD_TITLE: Pixels = px(16.);
pub const TEXT_SECTION: Pixels = px(20.);
pub const TEXT_SHEET_TITLE: Pixels = px(28.);
pub const TEXT_SHOW_TITLE: Pixels = px(40.);

// Shape and spacing --------------------------------------------------------------------------

pub const RADIUS_POSTER: Pixels = px(6.);
pub const RADIUS_CONTROL: Pixels = px(4.);
pub const GUTTER: Pixels = px(32.);
pub const SHEET_WIDTH: Pixels = px(440.);

// Per-show accent ----------------------------------------------------------------------------

fn channel_lum(c: f32) -> f32 {
    if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance(c: Rgba) -> f32 {
    0.2126 * channel_lum(c.r) + 0.7152 * channel_lum(c.g) + 0.0722 * channel_lum(c.b)
}

/// WCAG contrast of `ai` text on `bg`.
fn contrast_with_ai(bg: Hsla) -> f32 {
    let ai_lum = luminance(rgb(0x000000));
    (luminance(bg.into()) + 0.05) / (ai_lum + 0.05)
}

fn parse_cover(cover_color: Option<&str>) -> Option<Hsla> {
    let hex = cover_color
        .map(|s| s.trim().trim_start_matches('#'))
        .filter(|s| s.len() == 6)
        .and_then(|s| u32::from_str_radix(s, 16).ok())?;
    let mut color: Hsla = rgb(hex).into();
    color.a = 1.0;
    Some(color)
}

/// A light tint of the show's hue for the hovered title (`kaki` without one).
pub fn show_tint(cover_color: Option<&str>) -> Hsla {
    match parse_cover(cover_color) {
        Some(mut c) => {
            c.l = 0.82;
            c.s = c.s.min(0.7);
            c
        }
        None => kaki(),
    }
}

/// AniList's `#rrggbb` cover colour, lightened until `ai` text on it is at least 4.5:1.
/// Falls back to `kaki` when absent or unparsable.
pub fn show_accent(cover_color: Option<&str>) -> Hsla {
    let Some(mut color) = parse_cover(cover_color) else { return kaki() };
    while contrast_with_ai(color) < 4.5 && color.l < 0.95 {
        color.l += 0.02;
    }
    color
}
