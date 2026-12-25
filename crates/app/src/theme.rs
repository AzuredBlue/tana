//! Design tokens: the Material 3 dark scheme, the M3 type scale and the layout metrics.
//!
//! The colour scheme is generated at runtime (the Expressive variant, dark: the seed's hue tints
//! every surface, not only the accents) from the seed the user picks in the app settings. `apply`
//! sets it at the start of every frame; screens read roles through the functions below
//! (`primary()`, `on_surface()`, ...) and components through `ui.pal`. The constants are the
//! scheme of the default seed `#8DA2F5`, for code that runs before any frame.

use std::cell::Cell;

use tana_kit::hct::{harmonize, scheme_dark};
use tana_kit::{Accents, Variant};
use tana_kit::ui::id;
use tana_kit::{Color, Motion, Palette, Ui};
pub use tana_kit::Ty;
use tana_kit::{Weight, ty};

// ---- the scheme ------------------------------------------------------------------------------

/// The default seed: kisetsu's periwinkle.
pub const DEFAULT_SEED: u32 = 0x8DA2F5;

/// The seeds offered in settings, spaced around the hue wheel.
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
pub const BG: Color = Color::rgb(0x0F1321);

/// The default seed's scheme (`scheme_dark(DEFAULT_SEED, Variant::Expressive)`, which a test checks).
const DEFAULT: Palette = Palette {
    primary: Color::rgb(0xB7C4FF),
    on_primary: Color::rgb(0x0B2978),
    primary_container: Color::rgb(0x294190),
    on_primary_container: Color::rgb(0xDCE1FF),
    secondary: Color::rgb(0xBDC5EB),
    on_secondary: Color::rgb(0x272F4D),
    secondary_container: Color::rgb(0x3E4565),
    on_secondary_container: Color::rgb(0xDCE1FF),
    tertiary: Color::rgb(0xEDB6E2),
    on_tertiary: Color::rgb(0x492245),
    tertiary_container: Color::rgb(0x62385D),
    on_tertiary_container: Color::rgb(0xFFD7F5),
    error: Color::rgb(0xFFB4AB),
    on_error: Color::rgb(0x690005),
    error_container: Color::rgb(0x93000A),
    on_error_container: Color::rgb(0xFFDAD6),
    surface: BG,
    on_surface: Color::rgb(0xE2E1EC),
    on_surface_variant: Color::rgb(0xC1C5E0),
    surface_container_lowest: Color::rgb(0x0A0D1B),
    surface_container_low: Color::rgb(0x171B29),
    surface_container: Color::rgb(0x1B1F2E),
    surface_container_high: Color::rgb(0x262938),
    surface_container_highest: Color::rgb(0x313444),
    outline: Color::rgb(0x8B8FA9),
    outline_variant: Color::rgb(0x41465C),
    inverse_surface: Color::rgb(0xE2E1EC),
    inverse_on_surface: Color::rgb(0x2C303F),
    inverse_primary: Color::rgb(0x4359A9),
    scrim: Color::rgb(0x000000),
};

/// The scheme for `seed`: the exact default for the default seed, else generated.
pub fn scheme_for(seed: u32) -> Palette {
    if seed == DEFAULT_SEED { DEFAULT } else { scheme_dark(Color::rgb(seed), Variant::Expressive) }
}

/// The seed of the scheme shown (the one a change is heading to), the colour artwork colours are
/// harmonized with.
pub fn app_seed() -> u32 {
    LIVE.with(|l| {
        let v = l.take();
        let s = v.as_ref().map_or(DEFAULT_SEED, |v| v.seed);
        l.set(v);
        s
    })
}

/// `colour` (read from a show's images) turned up to 15 degrees toward the app seed's hue, so the
/// show keeps its own colour but sits in the user's scheme.
pub fn harmonized(colour: u32) -> Color {
    harmonize(Color::rgb(colour), Color::rgb(app_seed()))
}

struct Live {
    /// The scheme shown, the one a change starts from and the one it goes to.
    shown: Palette,
    from: Palette,
    to: Palette,
    /// The app seed, and the seed of the show page when one recolours the window.
    seed: u32,
    page: Option<u32>,
    /// Counts the changes: each fade has its own animation.
    generation: u32,
}

thread_local! {
    static LIVE: Cell<Option<Live>> = const { Cell::new(None) };
}

/// The window's scheme: that of the app seed, or, on a show page, that of the show's colour
/// harmonized with it (a grey colour has none of its own and keeps the app's).
fn window_scheme(seed: u32, page: Option<u32>) -> Palette {
    let colour = page.map(|s| harmonize(Color::rgb(s), Color::rgb(seed))).filter(|&c| Accents::new(c, Variant::Expressive).is_some());
    colour.map_or_else(|| scheme_for(seed), |c| scheme_dark(c, Variant::Expressive))
}

/// Sets this frame's scheme from the app `seed` and, on a show page, the show's `page` seed: on a
/// change the whole scheme crossfades from the one shown (slow effects spring, about 300 ms), so
/// every surface and role moves together. The scheme is solved once per change.
/// Resolve the ground before clearing so even an interrupted fade needs only one fill.
pub fn apply(ui: &mut Ui, seed: u32, page: Option<u32>) {
    let mut live = LIVE.take().unwrap_or_else(|| {
        let p = window_scheme(seed, page);
        Live { shown: p, from: p, to: p, seed, page, generation: 0 }
    });
    if (live.seed, live.page) != (seed, page) {
        live.from = live.shown;
        live.to = window_scheme(seed, page);
        (live.seed, live.page) = (seed, page);
        live.generation = live.generation.wrapping_add(1);
    }
    let t = ui.animate_from(id("scheme", live.generation), fade_start(&live.from, &live.to), 1.0, Motion::EFFECTS_SLOW).clamp(0.0, 1.0);
    if t >= 1.0 {
        live.from = live.to;
        live.shown = live.to;
    } else {
        live.shown = live.from.lerp(&live.to, t);
    }
    ui.pal = live.shown;
    ui.p.clear(live.shown.surface);
    LIVE.set(Some(live));
}

/// Where a crossfade starts: at its end when both schemes are the same, as on the first frame.
/// Every step of a fade repaints the whole window, so one that changes nothing must not run.
fn fade_start(from: &Palette, to: &Palette) -> f32 {
    if from == to { 1.0 } else { 0.0 }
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
        let t = ui.animate_from(id(key, s.generation), fade_start(&s.from, &target), 1.0, Motion::EFFECTS_DEFAULT).clamp(0.0, 1.0);
        if t >= 1.0 {
            // done: it does not run again when the page is left and comes back
            s.from = target;
        }
        s.shown = s.from.lerp(&target, t);
        s.shown
    }
}

/// What a show's colours fade on: its seed together with the app seed, so a change of either
/// crossfades the show's colours instead of snapping them.
pub fn fade_key(seed: Option<u32>) -> Option<u32> {
    seed.map(|s| s.wrapping_mul(0x9E37_79B1) ^ app_seed())
}

/// Accents of a show's seed, harmonized with the app seed (`None` for a grey one), remembered
/// for the last few so a page does not solve them every frame.
pub fn cached_accents(seed: u32) -> Option<tana_kit::Accents> {
    /// A show seed, the app seed it was harmonized with, and the accents.
    type Entry = Option<(u32, u32, Option<tana_kit::Accents>)>;
    thread_local! {
        static CACHE: Cell<[Entry; 4]> = const { Cell::new([None; 4]) };
    }
    let app = app_seed();
    CACHE.with(|c| {
        let mut v = c.get();
        if let Some((_, _, a)) = v.iter().flatten().find(|(s, w, _)| *s == seed && *w == app) {
            return *a;
        }
        let a = tana_kit::Accents::new(harmonized(seed), Variant::Expressive);
        v.rotate_right(1);
        v[0] = Some((seed, app, a));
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
pub const GUTTER: f32 = 24.0;
/// The radius of the content pane's top corners, under the top bar.
pub const PANE_RADIUS: f32 = 28.0;
pub const CARD_W: f32 = 180.0;
pub const CARD_H: f32 = 270.0;
/// Poster 270 + gap 10 + meta 18 + gap 4 + title 40.
pub const CARD_TOTAL_H: f32 = 342.0;
pub const CARD_GAP: f32 = 20.0;
/// M3 shape `large`.
pub const POSTER_RADIUS: f32 = 16.0;

// ---- type (the M3 scale, `Ty` = style + line height) ------------------------------------------

pub const WORDMARK: Ty = ty::TITLE_LARGE;
pub const NAV_TAB: Ty = ty::TITLE_SMALL;
pub const PAGE_TITLE: Ty = ty::HEADLINE_SMALL;
/// Section titles, drawn in `primary`.
pub const ROW_HEADING: Ty = ty::TITLE_LARGE;
pub const ROW_COUNT: Ty = ty::BODY_MEDIUM;
pub const CARD_TITLE: Ty = ty::TITLE_SMALL;
pub const CARD_META: Ty = ty::BODY_SMALL;
pub const POSTER_NAME: Ty = ty::TITLE_LARGE;
pub const BODY: Ty = ty::BODY_LARGE;
pub const UI_MED: Ty = ty::LABEL_LARGE;
pub const UI: Ty = ty::BODY_MEDIUM;
pub const HINT: Ty = ty::BODY_SMALL;
pub const SHOW_TITLE: Ty = ty::DISPLAY_SMALL;
pub const SHOW_ALT_TITLE: Ty = Ty::new(Weight::Medium, 16.0, 24.0);
pub const LABEL_MEDIUM: Ty = ty::LABEL_MEDIUM;
pub const LABEL_LARGE: Ty = ty::LABEL_LARGE;
/// The continue hero's title.
pub const HERO_TITLE: Ty = ty::HEADLINE_LARGE;

/// Makes `seed` the app seed of this thread, as if a frame had applied it (tests).
#[cfg(test)]
pub fn set_app_seed_for_test(seed: u32) {
    let p = scheme_for(seed);
    LIVE.set(Some(Live { shown: p, from: p, to: p, seed, page: None, generation: 0 }));
}

#[cfg(test)]
mod tests {
    use tana_kit::hct::contrast_ratio as cr;

    use super::*;

    /// The seeds a user is likely to compare: the offered ones plus a plain blue, green, red
    /// and purple, a dark seed and a very light one.
    fn seeds() -> Vec<(String, u32)> {
        let mut v: Vec<(String, u32)> = SEEDS.iter().map(|&(n, s)| (n.to_string(), s)).collect();
        v.extend([("Blue", 0x1E66F5), ("Green", 0x2E9E3E), ("Red", 0xD32F2F), ("Purple", 0x7B2FBE), ("Midnight", 0x1B1B5E), ("Cream", 0xF5F0C8)].map(|(n, s)| (n.to_string(), s)));
        v
    }

    fn surfaces(p: &Palette) -> [Color; 6] {
        [p.surface_container_lowest, p.surface, p.surface_container_low, p.surface_container, p.surface_container_high, p.surface_container_highest]
    }

    fn roles(p: &Palette) -> Vec<Color> {
        vec![
            p.primary, p.on_primary, p.primary_container, p.on_primary_container, p.secondary, p.on_secondary, p.secondary_container, p.on_secondary_container, p.tertiary, p.on_tertiary,
            p.tertiary_container, p.on_tertiary_container, p.error, p.on_error, p.error_container, p.on_error_container, p.surface, p.on_surface, p.on_surface_variant,
            p.surface_container_lowest, p.surface_container_low, p.surface_container, p.surface_container_high, p.surface_container_highest, p.outline, p.outline_variant,
            p.inverse_surface, p.inverse_on_surface, p.inverse_primary, p.scrim,
        ]
    }

    /// The text, icon and outline pairs the screens draw, as (what, colour, ground, minimum).
    fn pairs(p: &Palette) -> Vec<(&'static str, Color, Color, f64)> {
        let mut v = vec![
            ("on_primary on primary (filled button)", p.on_primary, p.primary, 4.5),
            ("on_primary_container on primary_container (selected swatch, burst on light art)", p.on_primary_container, p.primary_container, 4.5),
            ("on_secondary_container on secondary_container (tonal button, up-next row, nav label)", p.on_secondary_container, p.secondary_container, 4.5),
            ("on_tertiary_container on tertiary_container", p.on_tertiary_container, p.tertiary_container, 4.5),
            ("on_error_container on error_container", p.on_error_container, p.error_container, 4.5),
            ("inverse_on_surface on inverse_surface (toast)", p.inverse_on_surface, p.inverse_surface, 4.5),
        ];
        for g in surfaces(p) {
            v.push(("on_surface on a surface", p.on_surface, g, 7.0));
            v.push(("on_surface_variant on a surface", p.on_surface_variant, g, 4.5));
            v.push(("primary on a surface (section titles, links, focus)", p.primary, g, 4.5));
            v.push(("error on a surface", p.error, g, 4.5));
            v.push(("outline on a surface (outlined field, switch track)", p.outline, g, 3.0));
        }
        v
    }

    #[test]
    fn the_default_constants_are_the_generated_default_scheme() {
        let g = scheme_dark(Color::rgb(DEFAULT_SEED), Variant::Expressive);
        for (i, (a, b)) in roles(&DEFAULT).into_iter().zip(roles(&g)).enumerate() {
            let ch = |c: Color, s: u32| ((c.0 >> s) & 0xFF) as i32;
            assert!([16, 8, 0].iter().all(|&s| (ch(a, s) - ch(b, s)).abs() <= 1), "role {i}: {:06x} vs {:06x}", a.0 & 0xFFFFFF, b.0 & 0xFFFFFF);
        }
        assert_eq!(BG, DEFAULT.surface);
    }

    #[test]
    fn every_seed_keeps_its_text_readable_on_every_surface() {
        for (name, seed) in seeds() {
            let s = scheme_for(seed);
            for (what, fg, bg, want) in pairs(&s) {
                let got = cr(fg, bg);
                assert!(got >= want, "{name}: {what} is {got:.2}, needs {want}");
            }
            let lum = |c: Color| 0.2126 * ((c.0 >> 16) & 0xFF) as f32 + 0.7152 * ((c.0 >> 8) & 0xFF) as f32 + 0.0722 * (c.0 & 0xFF) as f32;
            assert!(lum(s.surface) < 40.0, "{name}: the ground stays dark");
            assert!(surfaces(&s).windows(2).all(|w| lum(w[0]) < lum(w[1])), "{name}: surfaces step up in lightness");
        }
    }

    #[test]
    fn a_seed_recolours_the_surfaces_and_not_only_the_accents() {
        let base = scheme_for(DEFAULT_SEED);
        let dist = |a: Color, b: Color| (0..3).map(|i| (((a.0 >> (16 - 8 * i)) & 0xFF) as i32 - ((b.0 >> (16 - 8 * i)) & 0xFF) as i32).abs()).sum::<i32>();
        for (name, seed) in seeds() {
            if ["Teal", "Green", "Sand", "Persimmon", "Rose", "Orchid", "Red", "Purple", "Cream"].contains(&name.as_str()) {
                let s = scheme_for(seed);
                // the ground, the card containers and the nav indicator all move with the seed
                for (what, a, b) in [
                    ("surface", base.surface, s.surface),
                    ("surface_container", base.surface_container, s.surface_container),
                    ("surface_container_highest", base.surface_container_highest, s.surface_container_highest),
                    ("secondary_container", base.secondary_container, s.secondary_container),
                ] {
                    assert!(dist(a, b) >= 8, "{name}: {what} {:06x} barely differs from the default's {:06x}", b.0 & 0xFFFFFF, a.0 & 0xFFFFFF);
                }
            }
        }
    }

    /// Artwork colours the hero and the show page get: warm, cool, saturated, dark and pale.
    const ART: [u32; 9] = [0xE4A15D, 0xD32F2F, 0x2E9E3E, 0x1E66F5, 0xF2D43A, 0xC9568F, 0x2A3A5E, 0xF0E8D8, 0x808080];

    #[test]
    fn show_accents_stay_readable_on_every_seed_and_artwork() {
        for (name, seed) in seeds() {
            set_app_seed_for_test(seed);
            let base = scheme_for(seed);
            for art in ART {
                let Some(a) = cached_accents(art) else { continue };
                let p = a.blend_into(&base, 1.0);
                for (what, fg, bg, want) in pairs(&p) {
                    let got = cr(fg, bg);
                    assert!(got >= want, "{name} with art {art:06x}: {what} is {got:.2}, needs {want}");
                }
            }
        }
    }

    #[test]
    fn a_show_page_scheme_stays_readable_and_grey_art_keeps_the_app_scheme() {
        for (name, seed) in seeds() {
            for art in ART {
                let p = window_scheme(seed, Some(art));
                if art == 0x808080 {
                    assert_eq!(p.surface, scheme_for(seed).surface, "{name}");
                }
                for (what, fg, bg, want) in pairs(&p) {
                    let got = cr(fg, bg);
                    assert!(got >= want, "{name} with art {art:06x}: {what} is {got:.2}, needs {want}");
                }
            }
        }
    }

    #[test]
    fn artwork_is_turned_toward_the_seed_by_at_most_a_little() {
        set_app_seed_for_test(0x1E66F5);
        // a green poster is turned a little, so it is not the colour it was
        assert_ne!(harmonized(0x2E9E3E), Color::rgb(0x2E9E3E));
        // a grey one has no hue to turn
        assert_eq!(harmonized(0x808080), Color::rgb(0x808080));
        // and the same art is turned the other way under a seed on its other side
        let blue = cached_accents(0x2E9E3E).unwrap().primary;
        set_app_seed_for_test(0xD32F2F);
        let red = cached_accents(0x2E9E3E).unwrap().primary;
        assert_ne!(blue, red, "the accents follow the seed, not a stale cache entry");
    }
}
