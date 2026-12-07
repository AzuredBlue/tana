//! Design tokens: the Material 3 dark scheme, the M3 type scale and the layout metrics.
//!
//! The colour scheme is generated at runtime (Tonal Spot, dark) from the seed the user picks in
//! the app settings. `apply` sets it at the start of every frame; screens read roles through the
//! functions below (`primary()`, `on_surface()`, ...) and components through `ui.pal`. The
//! constants are the scheme of the default seed `#8DA2F5`, for code that runs before any frame.

use std::cell::Cell;

use tana_kit::hct::tonal_spot_dark;
use tana_kit::ui::id;
use tana_kit::{Color, Motion, Palette, Rect, Ui};
pub use tana_kit::Ty;
use tana_kit::{Weight, ty};

// ---- the scheme ------------------------------------------------------------------------------

/// The default seed: kisetsu's periwinkle.
pub const DEFAULT_SEED: u32 = 0x8DA2F5;

/// The seeds the app settings offer: (name, seed). Hues spread around the wheel, chroma high
/// enough that Tonal Spot keeps the hue.
pub const SEEDS: [(&str, u32); 8] = [
    ("Periwinkle", DEFAULT_SEED),
    ("Teal", 0x3FA796),
    ("Green", 0x5F9E4A),
    ("Sand", 0xC9A23A),
    ("Persimmon", 0xE07B45),
    ("Rose", 0xE06A86),
    ("Orchid", 0xB86ACF),
    ("Violet", 0x8C6FE8),
];

/// The window ground of the default scheme (the window is cleared to it before a frame).
pub const BG: Color = Color::rgb(0x121318);

/// The default seed's scheme (material-color-utilities SchemeTonalSpot, dark, contrast 0).
const DEFAULT: Palette = Palette {
    primary: Color::rgb(0xB7C4FF),
    on_primary: Color::rgb(0x1E2D61),
    primary_container: Color::rgb(0x354479),
    on_primary_container: Color::rgb(0xDCE1FF),
    secondary: Color::rgb(0xC2C5DD),
    on_secondary: Color::rgb(0x2B3042),
    secondary_container: Color::rgb(0x424659),
    on_secondary_container: Color::rgb(0xDEE1F9),
    tertiary: Color::rgb(0xE3BADA),
    on_tertiary: Color::rgb(0x43273F),
    tertiary_container: Color::rgb(0x5B3D57),
    on_tertiary_container: Color::rgb(0xFFD7F5),
    error: Color::rgb(0xFFB4AB),
    on_error: Color::rgb(0x690005),
    error_container: Color::rgb(0x93000A),
    on_error_container: Color::rgb(0xFFDAD6),
    surface: BG,
    on_surface: Color::rgb(0xE3E1E9),
    on_surface_variant: Color::rgb(0xC6C5D0),
    surface_container_lowest: Color::rgb(0x0D0E13),
    surface_container_low: Color::rgb(0x1A1B21),
    surface_container: Color::rgb(0x1E1F25),
    surface_container_high: Color::rgb(0x292A2F),
    surface_container_highest: Color::rgb(0x34343A),
    outline: Color::rgb(0x90909A),
    outline_variant: Color::rgb(0x45464F),
    inverse_surface: Color::rgb(0xE3E1E9),
    inverse_on_surface: Color::rgb(0x2F3036),
    inverse_primary: Color::rgb(0x4D5C92),
    scrim: Color::rgb(0x000000),
};

/// The scheme for `seed`: the exact default for the default seed, else generated.
pub fn scheme_for(seed: u32) -> Palette {
    if seed == DEFAULT_SEED { DEFAULT } else { tonal_spot_dark(Color::rgb(seed)) }
}

struct Live {
    /// The scheme shown, the one a change starts from, the one it goes to, and its seed.
    shown: Palette,
    from: Palette,
    to: Palette,
    seed: u32,
}

thread_local! {
    static LIVE: Cell<Option<Live>> = const { Cell::new(None) };
    /// The colour the window was last cleared to (see `ground`).
    static CLEARED: Cell<Color> = const { Cell::new(BG) };
}

/// The colour to clear the window to at the start of a frame: the surface of the scheme shown
/// last frame, so the full-window fill is one pass (`apply` only fills when the scheme moved
/// during this frame).
pub fn ground() -> Color {
    let live = LIVE.take();
    let c = live.as_ref().map_or(BG, |l| l.shown.surface);
    LIVE.set(live);
    CLEARED.set(c);
    c
}

/// Sets this frame's scheme from `seed`: on a change the whole scheme crossfades from the one
/// shown (slow effects spring, about 300 ms), so every surface and role moves together. Also
/// paints the window ground when it is not the one the window was cleared to.
pub fn apply(ui: &mut Ui, seed: u32) {
    let mut live = LIVE.take().unwrap_or_else(|| {
        let p = scheme_for(seed);
        Live { shown: p, from: p, to: p, seed }
    });
    if live.seed != seed {
        live.from = live.shown;
        live.to = scheme_for(seed);
        live.seed = seed;
    }
    let t = ui.animate_from(id("scheme", seed), 0.0, 1.0, Motion::EFFECTS_SLOW).clamp(0.0, 1.0);
    if t >= 1.0 {
        live.from = live.to;
        live.shown = live.to;
    } else {
        live.shown = live.from.lerp(&live.to, t);
    }
    ui.pal = live.shown;
    if live.shown.surface != CLEARED.get() {
        let (w, h) = ui.size;
        ui.p.fill_rect(Rect::new(0.0, 0.0, w, h), live.shown.surface);
    }
    LIVE.set(Some(live));
}

/// A scheme that follows a seed which can change while it is on screen (a show's colours are
/// read from its images in the background, so a page may re-seed once after it opens): on a
/// change it crossfades from what was shown, with the default effects spring, instead of
/// snapping.
#[derive(Clone, Copy)]
pub struct SeedFade {
    owner: u64,
    seed: Option<u32>,
    from: Palette,
    shown: Palette,
    generation: u32,
}

impl SeedFade {
    /// This frame's scheme for `owner` (e.g. the show) seeded with `seed`: `target` is that
    /// seed's scheme, `start` what a new owner fades in from (pass `target` for no fade).
    pub fn step(slot: &mut Option<SeedFade>, ui: &mut Ui, key: &str, owner: u64, seed: Option<u32>, start: Palette, target: Palette) -> Palette {
        let generation = slot.map_or(0, |s| s.generation);
        let s = match slot {
            Some(s) if s.owner == owner => s,
            _ => slot.insert(SeedFade { owner, seed, from: start, shown: start, generation: generation.wrapping_add(1) }),
        };
        if s.seed != seed {
            (s.from, s.seed, s.generation) = (s.shown, seed, s.generation.wrapping_add(1));
        }
        let t = ui.animate_from(id(key, s.generation), 0.0, 1.0, Motion::EFFECTS_DEFAULT).clamp(0.0, 1.0);
        s.shown = s.from.lerp(&target, t);
        s.shown
    }
}

/// Tonal Spot accents of a show's seed (`None` for a grey one), remembered for the last few
/// seeds so a page does not solve them every frame.
pub fn cached_accents(seed: u32) -> Option<tana_kit::Accents> {
    /// A seed and its accents.
    type Entry = Option<(u32, Option<tana_kit::Accents>)>;
    thread_local! {
        static CACHE: Cell<[Entry; 4]> = const { Cell::new([None; 4]) };
    }
    CACHE.with(|c| {
        let mut v = c.get();
        if let Some((_, a)) = v.iter().flatten().find(|(s, _)| *s == seed) {
            return *a;
        }
        let a = tana_kit::Accents::tonal_spot(Color::rgb(seed));
        v.rotate_right(1);
        v[0] = Some((seed, a));
        c.set(v);
        a
    })
}

/// `[r, g, b]` as `0xRRGGBB`.
pub fn rgb_u32(c: [u8; 3]) -> u32 {
    u32::from(c[0]) << 16 | u32::from(c[1]) << 8 | u32::from(c[2])
}

/// The scheme shown this frame.
pub fn scheme() -> Palette {
    LIVE.with(|l| {
        let v = l.take();
        let p = v.as_ref().map_or(DEFAULT, |v| v.shown);
        l.set(v);
        p
    })
}

macro_rules! roles {
    ($($name:ident),* $(,)?) => {
        $(#[inline] pub fn $name() -> Color { scheme().$name })*
    };
}
roles!(
    primary,
    on_primary,
    primary_container,
    on_primary_container,
    secondary,
    secondary_container,
    on_secondary_container,
    tertiary,
    error,
    error_container,
    surface,
    on_surface,
    on_surface_variant,
    surface_container_lowest,
    surface_container_low,
    surface_container,
    surface_container_high,
    surface_container_highest,
    outline,
    outline_variant,
);

/// `surface` at 80%: the ground of the gear control on posters.
pub fn hud() -> Color {
    surface().fade(0.8)
}
pub fn hud_hover() -> Color {
    surface().fade(0.95)
}
/// White at 8%: the 1 px inner line on posters.
pub fn edge() -> Color {
    Color::rgba(0xFFFFFF, 20)
}

/// The default scheme, for the kit's `UiState` before the first frame.
pub fn palette() -> Palette {
    DEFAULT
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
/// The continue hero's title.
pub const HERO_TITLE: Ty = Ty::new(Weight::Bold, 40.0, 48.0, 0.0);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_offered_seed_keeps_a_readable_scheme() {
        for (name, seed) in SEEDS {
            let s = scheme_for(seed);
            let lum = |c: Color| {
                let ch = |sh: u32| ((c.0 >> sh) & 0xFF) as f32 / 255.0;
                0.2126 * ch(16) + 0.7152 * ch(8) + 0.0722 * ch(0)
            };
            assert!(lum(s.surface) < 0.12, "{name}: surface stays dark");
            assert!(lum(s.on_surface) > 0.6, "{name}: text stays light");
            assert!(lum(s.primary) > lum(s.on_primary) + 0.3, "{name}: on-primary contrasts");
        }
    }
}
