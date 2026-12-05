//! Design tokens and type styles.

use tana_kit::{Color, Palette, TextStyle, Weight};

// Material 3 colour roles, holding fixed hex values for now.
pub const SURFACE: Color = Color::rgb(0x0F1118);
pub const SURFACE_CONTAINER_LOWEST: Color = Color::rgb(0x0A0C13);
pub const SURFACE_CONTAINER_LOW: Color = Color::rgb(0x12151C);
pub const SURFACE_CONTAINER: Color = Color::rgb(0x161820);
pub const SURFACE_CONTAINER_HIGH: Color = Color::rgb(0x22242C);
pub const SURFACE_CONTAINER_HIGHEST: Color = Color::rgb(0x2B2D36);
pub const ON_SURFACE: Color = Color::rgb(0xEEF0F6);
pub const ON_SURFACE_VARIANT: Color = Color::rgb(0xA6A7AD);
pub const PRIMARY: Color = Color::rgb(0x8DA2F5);
pub const ON_PRIMARY: Color = Color::rgb(0x13161F);
pub const PRIMARY_CONTAINER: Color = Color::rgb(0x282D3E);
pub const ON_PRIMARY_CONTAINER: Color = Color::rgb(0xB8C8FF);
pub const OUTLINE: Color = Color::rgb(0x494D59);
pub const OUTLINE_VARIANT: Color = Color::rgb(0x30333A);

// Spec names kept as aliases (and the roles M3 has no name for).
pub const BG: Color = SURFACE;
pub const CHROME: Color = SURFACE_CONTAINER_LOW;
pub const SUNKEN: Color = SURFACE_CONTAINER_LOWEST;
pub const RAISED: Color = SURFACE_CONTAINER_HIGH;
pub const RAISED2: Color = SURFACE_CONTAINER_HIGHEST;
pub const LINE_SOFT: Color = Color::rgb(0x23262D);
pub const LINE: Color = OUTLINE_VARIANT;
pub const LINE_FIELD: Color = OUTLINE;
pub const LINE_HOVER: Color = Color::rgb(0x42454D);
pub const TEXT: Color = ON_SURFACE;
pub const TEXT_2: Color = Color::rgb(0xC5C7CD);
pub const TEXT_3: Color = ON_SURFACE_VARIANT;
pub const AC: Color = Color::rgb(0xA5B6F8);
pub const AC_SOFT: Color = ON_PRIMARY_CONTAINER;
pub const AC_STRONG: Color = PRIMARY;
pub const AC_INK: Color = ON_PRIMARY;
pub const TONAL: Color = PRIMARY_CONTAINER;

/// Button and tab corner radius: M3 Expressive square shape, never a pill.
pub const SHAPE_BUTTON: f32 = 10.0;
pub const OK: Color = Color::rgb(0x61DA92);
pub const WARN: Color = Color::rgb(0xFFBD58);
pub const BAD: Color = Color::rgb(0xFF888E);
pub const CLOSE_HOVER: Color = Color::rgb(0xE5484D);

pub fn scrim() -> Color {
    Color::rgba(0x000000, 140)
}
/// `bg` at 80%: the ground of the gear control on posters.
pub fn hud() -> Color {
    Color::rgba(0x0F1118, 204)
}
pub fn hud_hover() -> Color {
    Color::rgba(0x0F1118, 242)
}
/// White at 8%: the 1 px inner line on posters.
pub fn edge() -> Color {
    Color::rgba(0xFFFFFF, 20)
}

pub fn palette() -> Palette {
    Palette {
        text: TEXT,
        text_3: TEXT_3,
        ac: AC,
        ac_strong: AC_STRONG,
        ac_ink: AC_INK,
        raised: RAISED,
        raised2: RAISED2,
        surface: SURFACE_CONTAINER,
        line: LINE,
        line_field: LINE_FIELD,
        selected: TONAL,
        on_selected: AC_SOFT,
        error: BAD,
        radius: SHAPE_BUTTON,
    }
}

// ---- metrics -------------------------------------------------------------------------------

pub const BAR_H: f32 = 48.0;
pub const GUTTER: f32 = 32.0;
pub const CARD_W: f32 = 180.0;
pub const CARD_H: f32 = 270.0;
/// Poster 270 + gap 10 + meta 18 + gap 2 + title 40.
pub const CARD_TOTAL_H: f32 = 340.0;
pub const CARD_GAP: f32 = 20.0;
pub const POSTER_RADIUS: f32 = 6.0;

// ---- type ----------------------------------------------------------------------------------

/// A text style and its line height.
#[derive(Clone, Copy)]
pub struct Ty {
    pub s: TextStyle,
    pub lh: f32,
}

const fn ty(w: Weight, size: f32, lh: f32) -> Ty {
    Ty { s: TextStyle::new(w, size), lh }
}

pub const WORDMARK: Ty = ty(Weight::Bold, 18.0, 24.0);
pub const NAV_TAB: Ty = ty(Weight::Medium, 14.0, 20.0);
pub const PAGE_TITLE: Ty = ty(Weight::SemiBold, 28.0, 36.0);
pub const ROW_HEADING: Ty = ty(Weight::SemiBold, 20.0, 28.0);
pub const ROW_COUNT: Ty = ty(Weight::Regular, 14.0, 20.0);
pub const CARD_TITLE: Ty = ty(Weight::Medium, 14.0, 20.0);
pub const CARD_META: Ty = ty(Weight::Regular, 13.0, 18.0);
pub const POSTER_NAME: Ty = ty(Weight::Bold, 18.0, 22.0);
pub const BODY: Ty = ty(Weight::Regular, 15.0, 24.0);
pub const UI_MED: Ty = ty(Weight::Medium, 14.0, 20.0);
pub const UI: Ty = ty(Weight::Regular, 14.0, 20.0);
pub const HINT: Ty = ty(Weight::Regular, 13.0, 18.0);
pub const BADGE: Ty = ty(Weight::Bold, 13.0, 18.0);
pub const PLAY_NUM: Ty = ty(Weight::Bold, 14.0, 20.0);

// Show page roles (M3: display-small, title-medium, body-large, label-medium, label-large).
pub const SHOW_TITLE: Ty = ty(Weight::Bold, 36.0, 44.0);
pub const SHOW_ALT_TITLE: Ty = ty(Weight::Medium, 16.0, 24.0);
pub const SHOW_SYNOPSIS: Ty = ty(Weight::Regular, 16.0, 24.0);
pub const LABEL_MEDIUM: Ty = ty(Weight::Medium, 12.0, 16.0);
pub const LABEL_LARGE: Ty = ty(Weight::Medium, 14.0, 20.0);
