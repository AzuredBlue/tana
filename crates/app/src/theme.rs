//! Design tokens: the Material 3 dark scheme. Every colour below is Tonal Spot output for the
//! seed #8DA2F5 (material-color-utilities SchemeTonalSpot, dark, contrast 0), the M3 type scale
//! and the layout metrics. Components read roles through `palette()`; screens may use the
//! constants directly.

use tana_kit::{Color, Palette};
pub use tana_kit::Ty;
use tana_kit::{Weight, ty};

// ---- colour roles ---------------------------------------------------------------------------

pub const PRIMARY: Color = Color::rgb(0xB7C4FF);
pub const ON_PRIMARY: Color = Color::rgb(0x1E2D61);
pub const PRIMARY_CONTAINER: Color = Color::rgb(0x354479);
pub const ON_PRIMARY_CONTAINER: Color = Color::rgb(0xDCE1FF);
pub const SECONDARY: Color = Color::rgb(0xC2C5DD);
pub const ON_SECONDARY: Color = Color::rgb(0x2B3042);
pub const SECONDARY_CONTAINER: Color = Color::rgb(0x424659);
pub const ON_SECONDARY_CONTAINER: Color = Color::rgb(0xDEE1F9);
pub const TERTIARY: Color = Color::rgb(0xE3BADA);
pub const ON_TERTIARY: Color = Color::rgb(0x43273F);
pub const TERTIARY_CONTAINER: Color = Color::rgb(0x5B3D57);
pub const ON_TERTIARY_CONTAINER: Color = Color::rgb(0xFFD7F5);
pub const ERROR: Color = Color::rgb(0xFFB4AB);
pub const ON_ERROR: Color = Color::rgb(0x690005);
pub const ERROR_CONTAINER: Color = Color::rgb(0x93000A);
pub const ON_ERROR_CONTAINER: Color = Color::rgb(0xFFDAD6);

/// Window and page ground (M3 `surface`, tinted towards kisetsu's ink).
pub const SURFACE: Color = Color::rgb(0x121318);
pub const SURFACE_DIM: Color = Color::rgb(0x121318);
pub const SURFACE_BRIGHT: Color = Color::rgb(0x38393F);
pub const SURFACE_CONTAINER_LOWEST: Color = Color::rgb(0x0D0E13);
pub const SURFACE_CONTAINER_LOW: Color = Color::rgb(0x1A1B21);
pub const SURFACE_CONTAINER: Color = Color::rgb(0x1E1F25);
pub const SURFACE_CONTAINER_HIGH: Color = Color::rgb(0x292A2F);
pub const SURFACE_CONTAINER_HIGHEST: Color = Color::rgb(0x34343A);
pub const ON_SURFACE: Color = Color::rgb(0xE3E1E9);
pub const ON_SURFACE_VARIANT: Color = Color::rgb(0xC6C5D0);
pub const OUTLINE: Color = Color::rgb(0x90909A);
pub const OUTLINE_VARIANT: Color = Color::rgb(0x45464F);
pub const INVERSE_SURFACE: Color = Color::rgb(0xE3E1E9);
pub const INVERSE_ON_SURFACE: Color = Color::rgb(0x2F3036);
pub const INVERSE_PRIMARY: Color = Color::rgb(0x4D5C92);
pub const SCRIM: Color = Color::rgb(0x000000);

/// Warnings use the tertiary role; the window close hover uses error-container.
pub const WARN: Color = TERTIARY;
pub const CLOSE_HOVER: Color = ERROR_CONTAINER;

// Names the screens and the app shell use.
pub const BG: Color = SURFACE;
pub const TEXT: Color = ON_SURFACE;
pub const TEXT_2: Color = ON_SURFACE_VARIANT;
pub const TEXT_3: Color = ON_SURFACE_VARIANT;
pub const AC_SOFT: Color = PRIMARY;
pub const BAD: Color = ERROR;

/// `surface` at 80%: the ground of the gear control on posters.
pub fn hud() -> Color {
    SURFACE_DIM.fade(0.8)
}
pub fn hud_hover() -> Color {
    SURFACE_DIM.fade(0.95)
}
/// White at 8%: the 1 px inner line on posters.
pub fn edge() -> Color {
    Color::rgba(0xFFFFFF, 20)
}

pub fn palette() -> Palette {
    Palette {
        primary: PRIMARY,
        on_primary: ON_PRIMARY,
        primary_container: PRIMARY_CONTAINER,
        on_primary_container: ON_PRIMARY_CONTAINER,
        secondary: SECONDARY,
        on_secondary: ON_SECONDARY,
        secondary_container: SECONDARY_CONTAINER,
        on_secondary_container: ON_SECONDARY_CONTAINER,
        tertiary: TERTIARY,
        on_tertiary: ON_TERTIARY,
        tertiary_container: TERTIARY_CONTAINER,
        on_tertiary_container: ON_TERTIARY_CONTAINER,
        error: ERROR,
        on_error: ON_ERROR,
        error_container: ERROR_CONTAINER,
        on_error_container: ON_ERROR_CONTAINER,
        surface: SURFACE,
        on_surface: ON_SURFACE,
        on_surface_variant: ON_SURFACE_VARIANT,
        surface_container_lowest: SURFACE_CONTAINER_LOWEST,
        surface_container_low: SURFACE_CONTAINER_LOW,
        surface_container: SURFACE_CONTAINER,
        surface_container_high: SURFACE_CONTAINER_HIGH,
        surface_container_highest: SURFACE_CONTAINER_HIGHEST,
        outline: OUTLINE,
        outline_variant: OUTLINE_VARIANT,
        inverse_surface: INVERSE_SURFACE,
        inverse_on_surface: INVERSE_ON_SURFACE,
        inverse_primary: INVERSE_PRIMARY,
        scrim: SCRIM,
    }
}

// ---- metrics -------------------------------------------------------------------------------

pub const BAR_H: f32 = 48.0;
pub const GUTTER: f32 = 32.0;
pub const CARD_W: f32 = 180.0;
pub const CARD_H: f32 = 270.0;
/// Poster 270 + gap 10 + meta 16 + gap 4 + title 40.
pub const CARD_TOTAL_H: f32 = 340.0;
pub const CARD_GAP: f32 = 20.0;
/// M3 shape `medium`.
pub const POSTER_RADIUS: f32 = 12.0;

// ---- type (the M3 scale, `Ty` = style + line height) ------------------------------------------

pub const WORDMARK: Ty = ty::TITLE_LARGE.emphasized();
pub const NAV_TAB: Ty = ty::TITLE_SMALL;
pub const PAGE_TITLE: Ty = ty::HEADLINE_MEDIUM.semibold();
/// Section titles: headline small, weight 600, drawn in `primary`.
pub const ROW_HEADING: Ty = ty::HEADLINE_SMALL.semibold();
pub const ROW_COUNT: Ty = ty::BODY_MEDIUM;
pub const CARD_TITLE: Ty = ty::TITLE_SMALL;
pub const CARD_META: Ty = ty::BODY_SMALL;
pub const POSTER_NAME: Ty = ty::TITLE_LARGE.emphasized();
pub const BODY: Ty = ty::BODY_LARGE;
pub const UI_MED: Ty = ty::LABEL_LARGE;
pub const UI: Ty = ty::BODY_MEDIUM;
pub const HINT: Ty = ty::BODY_SMALL;
pub const BADGE: Ty = ty::LABEL_MEDIUM.emphasized();
pub const SHOW_TITLE: Ty = Ty::new(Weight::Bold, 36.0, 44.0, 0.0);
pub const SHOW_ALT_TITLE: Ty = ty::TITLE_MEDIUM;
pub const SHOW_SYNOPSIS: Ty = ty::BODY_LARGE;
pub const LABEL_MEDIUM: Ty = ty::LABEL_MEDIUM;
pub const LABEL_LARGE: Ty = ty::LABEL_LARGE;
