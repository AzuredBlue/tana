//! Palette, type scale, shape and spacing tokens. The values are kisetsu's
//! default theme with the "Subtle" tint (kisetsu `css/tokens.css`).
#![allow(dead_code)]

use gpui::{Hsla, Pixels, Rgba, px, rgb};

// Palette ------------------------------------------------------------------------------------

/// Window background (`--bg`).
pub fn ai() -> Hsla {
    rgb(0x0F1118).into()
}
/// Round buttons drawn over poster art (gear, play): the window ground at 80%, so they read as a
/// dark, slightly translucent navy-black like AniList's card buttons.
pub fn button_on_art() -> Hsla {
    ai().opacity(0.8)
}
/// The same button on its own hover: nearly opaque.
pub fn button_on_art_hover() -> Hsla {
    ai().opacity(0.94)
}
/// Surfaces: sheets, hovered rows, poster placeholder (`--surface`).
pub fn kon() -> Hsla {
    rgb(0x161820).into()
}
/// Controls at rest (`--raised`).
pub fn kon_raised() -> Hsla {
    rgb(0x22242C).into()
}
/// Controls on hover (`--raised2`).
pub fn kon_raised2() -> Hsla {
    rgb(0x2B2D36).into()
}
/// Selected ground: the current tab, a chosen row (`--tonal`).
pub fn tonal() -> Hsla {
    rgb(0x282D3E).into()
}
/// Dividers (`--line`).
pub fn line() -> Hsla {
    rgb(0x30333A).into()
}
/// Quiet dividers and the sheet's edge (`--line-soft`).
pub fn line_soft() -> Hsla {
    rgb(0x23262D).into()
}
/// The ground of a text field (`--field`).
pub fn field() -> Hsla {
    rgb(0x0C0E15).into()
}
/// A text field's edge (`--line-field`).
pub fn line_field() -> Hsla {
    rgb(0x494D59).into()
}
/// Primary text (`--text`).
pub fn washi() -> Hsla {
    rgb(0xEEF0F6).into()
}
/// Secondary text, counts (`--text-3`).
pub fn nezumi() -> Hsla {
    rgb(0xA6A7AD).into()
}
/// Secondary text one step brighter: a hovered card's meta line (`--text-2`).
pub fn nezumi_light() -> Hsla {
    rgb(0xC5C7CD).into()
}
/// The one app accent, wisteria (kisetsu `--ac`): Play, focus ring, current tab, unwatched tab.
pub fn fuji() -> Hsla {
    rgb(0xA5B6F8).into()
}
/// The accent one step brighter, for text on a `tonal` ground (`--ac-soft`).
pub fn fuji_soft() -> Hsla {
    rgb(0xB8C8FF).into()
}
/// Text and icons drawn on an accent fill (`--ac-ink`).
pub fn ink() -> Hsla {
    rgb(0x13161F).into()
}
/// Watched check marks only (`--ok`).
pub fn matcha() -> Hsla {
    rgb(0x61DA92).into()
}
/// Errors only (`--bad`).
pub fn beni() -> Hsla {
    rgb(0xFF888E).into()
}

pub const FUJI_RGB: Rgba = Rgba { r: 0.647, g: 0.714, b: 0.973, a: 1.0 };

// Type ---------------------------------------------------------------------------------------

/// Inter, the same family as kisetsu, embedded at 400, 500, 600 and 700. The family is named
/// "Inter Latin" so that a system-wide Inter (a 4 MB variable font on some machines) is never
/// picked in its place and mapped into memory.
pub const FONT_SANS: &str = "Inter Latin";

/// Inter at `weight` with tabular figures, for counts and episode numbers that stack in columns.
/// Use it with `.font(...)`, which also sets the family and the weight.
pub fn tabular(weight: gpui::FontWeight) -> gpui::Font {
    gpui::Font {
        family: FONT_SANS.into(),
        features: gpui::FontFeatures(std::sync::Arc::new(vec![("tnum".into(), 1)])),
        fallbacks: None,
        weight,
        style: gpui::FontStyle::Normal,
    }
}

/// Kisetsu's floor: 13 px for any text, 14 px for rows and controls.
pub const TEXT_META: Pixels = px(13.);
pub const TEXT_SECONDARY: Pixels = px(13.);
pub const TEXT_BODY: Pixels = px(14.);
pub const TEXT_CARD_TITLE: Pixels = px(14.);
pub const TEXT_SECTION: Pixels = px(18.);
pub const TEXT_SHEET_TITLE: Pixels = px(22.);
pub const TEXT_SHOW_TITLE: Pixels = px(36.);

// Shape and spacing --------------------------------------------------------------------------

pub const RADIUS_POSTER: Pixels = px(6.);
pub const RADIUS_CONTROL: Pixels = px(6.);
pub const GUTTER: Pixels = px(32.);
pub const SHEET_WIDTH: Pixels = px(440.);

/// `a` mixed towards `b` by `t` (0 to 1), in RGB.
pub fn mix(a: Hsla, b: Hsla, t: f32) -> Hsla {
    let (a, b): (Rgba, Rgba) = (a.into(), b.into());
    Rgba {
        r: a.r + (b.r - a.r) * t,
        g: a.g + (b.g - a.g) * t,
        b: a.b + (b.b - a.b) * t,
        a: a.a + (b.a - a.a) * t,
    }
    .into()
}

/// Ground of the typographic poster: the accent at 14% over the window background.
pub fn placeholder_ground() -> Hsla {
    mix(rgb(0x0A0C13).into(), fuji(), 0.14)
}

// Per-show accent ----------------------------------------------------------------------------

fn channel_lum(c: f32) -> f32 {
    if c <= 0.03928 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance(c: Rgba) -> f32 {
    0.2126 * channel_lum(c.r) + 0.7152 * channel_lum(c.g) + 0.0722 * channel_lum(c.b)
}

/// WCAG contrast of `ink` text on `bg`.
fn contrast_with_ink(bg: Hsla) -> f32 {
    let ink_lum = luminance(ink().into());
    (luminance(bg.into()) + 0.05) / (ink_lum + 0.05)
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

/// A light tint of the show's hue for the hovered title (`fuji_soft` without one).
pub fn show_tint(cover_color: Option<&str>) -> Hsla {
    match parse_cover(cover_color) {
        Some(mut c) => {
            c.l = 0.82;
            c.s = c.s.min(0.7);
            c
        }
        None => fuji_soft(),
    }
}

/// AniList's `#rrggbb` cover colour, lightened until `ink` text on it is at least 4.5:1.
/// Falls back to `fuji` when absent or unparsable.
pub fn show_accent(cover_color: Option<&str>) -> Hsla {
    let Some(mut color) = parse_cover(cover_color) else { return fuji() };
    while contrast_with_ink(color) < 4.5 && color.l < 0.95 {
        color.l += 0.02;
    }
    color
}
