//! Representative colours of a show's banner or poster, used to colour its page. Ported from
//! kisetsu's palette code: median-cut quantising of a small thumbnail, grouped into hue families.
//!
//! Work on raw RGB from tana's own decoder; run it once per image (see the engine's image
//! worker), never per frame.

pub mod quantize;
pub mod thumbnail;

use serde::{Deserialize, Serialize};

pub use thumbnail::Raster;

/// The size an image is shrunk to before its colours are read.
const SAMPLE_SIZE: (usize, usize) = (96, 54);
const CLUSTERS: usize = 16;
const MIN_COLOURFULNESS: f64 = 0.03;
const MIN_ACCENT_CHROMA: f64 = 0.08;
/// A dark or grey image still has a colour to give when some of it is this vivid, such as neon
/// lines on black.
const VIVID_ACCENT_CHROMA: f64 = 0.3;
const MIN_TINT_CHROMA: f64 = 0.04;
const FAMILIES: usize = 12;
const SECONDARY_MIN_DISTANCE: f64 = 60.0;
const SECONDARY_MIN_SCORE: f64 = 0.15;
/// Drawn skin is a light orange: these hues at this lightness or above. Pinks and salmons, and
/// anything darker, are clothes, hair or light, and count in full.
const SKIN_HUES: (f64, f64) = (18.0, 40.0);
const SKIN_MIN_LIGHTNESS: f64 = 0.75;
const SKIN_WEIGHT: f64 = 0.4;
/// The part of an image (top and bottom, as fractions of its height) at the foot of the show
/// page's banner, where the banner fades into the page: a banner's lower edge, or the middle of a
/// poster, which the page crops to a wide band when it stands in for a banner.
pub const BANNER_FADE: Fade = Fade(0.65, 1.0);
pub const COVER_FADE: Fade = Fade(0.35, 0.65);

/// A band of an image, by the fractions of its height where it starts and ends.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Fade(pub f64, pub f64);

/// The colours that stand for an image.
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
pub struct Hues {
    pub accent_hue: u16,
    pub accent_saturation: f64,
    pub secondary_hue: u16,
    pub tint_hue: u16,
    pub tint_saturation: f64,
}

/// What was read from a show's downloaded images, kept in the cache next to the media. An image is
/// read once, when it is first decoded; `*_read` tells "read, no colour" from "not read yet".
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Palette {
    pub poster: Option<Hues>,
    pub banner: Option<Hues>,
    pub poster_read: bool,
    pub banner_read: bool,
}

impl Palette {
    /// The hues the page uses: the banner's when it has colour, else the poster's.
    pub fn hues(&self) -> Option<Hues> {
        self.banner.or(self.poster)
    }
}

/// Lightness (HLS) of the seed colour built from the accent hue and saturation.
const SEED_LIGHTNESS: f64 = 0.5;
/// Lightness (HLS) of the colour built from the tint, for the banner fade.
const TINT_LIGHTNESS: f64 = 0.4;

impl crate::model::Media {
    /// The hues extracted from the banner (preferred) or the poster.
    pub fn hues(&self) -> Option<Hues> {
        self.palette.hues()
    }

    /// RGB seed for the show page's scheme: the extracted accent (hue and saturation at a fixed
    /// mid lightness), else AniList's `cover_color`, else `None` (the app seed).
    pub fn accent_seed(&self) -> Option<[u8; 3]> {
        self.hues()
            .map(|h| rgb_from_hls(h.accent_hue, h.accent_saturation, SEED_LIGHTNESS))
            .or_else(|| parse_hex(self.cover_color.as_deref()?))
    }

    /// RGB colour of the banner fade's tint (banner hues preferred), `None` without hues.
    pub fn tint_seed(&self) -> Option<[u8; 3]> {
        self.hues().map(|h| rgb_from_hls(h.tint_hue, h.tint_saturation, TINT_LIGHTNESS))
    }
}

/// `#rrggbb` (the `#` optional) as RGB.
pub fn parse_hex(text: &str) -> Option<[u8; 3]> {
    let t = text.trim().trim_start_matches('#');
    if t.len() != 6 || !t.is_ascii() {
        return None;
    }
    let v = u32::from_str_radix(t, 16).ok()?;
    Some([(v >> 16) as u8, (v >> 8) as u8, v as u8])
}

/// The colours that represent an image, or `None` when it has no real colour.
///
/// The accent comes from the hue family that stands out most in the whole image (how much of it
/// the family covers, and how vivid it is, with skin counting for less). The tint comes from the
/// family that covers most of the `fade` band, the part of the image the page's own colour takes
/// over from, so the page carries on from it.
pub fn hues_of(image: Raster, fade: Fade) -> Option<Hues> {
    if image.width == 0 || image.height == 0 || image.rgb.len() < image.width * image.height * 3 {
        return None;
    }
    let top = ((image.height as f64 * fade.0) as usize).min(image.height - 1);
    let bottom = (top + 1).max((image.height as f64 * fade.1) as usize).min(image.height);
    let band = image.rows(top, bottom).thumbnail(SAMPLE_SIZE);
    let sample = image.thumbnail(SAMPLE_SIZE);
    let (colourfulness, families) = families_of(&sample);
    let (_, band_families) = families_of(&band);

    let accent = first_greatest(&families, |family| family.score)?;
    if accent.chroma < MIN_ACCENT_CHROMA
        || (colourfulness < MIN_COLOURFULNESS && accent.chroma < VIVID_ACCENT_CHROMA)
    {
        return None;
    }
    let tinted: Vec<Family> = band_families
        .iter()
        .filter(|family| family.chroma >= MIN_TINT_CHROMA && !family.skin)
        .copied()
        .collect();
    let tint = first_greatest(&tinted, |family| family.share).unwrap_or(accent);
    let mut secondary: Option<Family> = None;
    for family in &families {
        let apart = (family.hue - accent.hue).abs();
        let apart = apart.min(360.0 - apart);
        if apart >= SECONDARY_MIN_DISTANCE
            && family.score >= accent.score * SECONDARY_MIN_SCORE
            && secondary.is_none_or(|best| family.score > best.score)
        {
            secondary = Some(*family);
        }
    }
    let secondary_hue = secondary.map_or_else(|| (accent.hue + 35.0).rem_euclid(360.0), |f| f.hue);
    Some(Hues {
        accent_hue: whole_degrees(accent.hue),
        accent_saturation: accent.saturation,
        secondary_hue: whole_degrees(secondary_hue),
        tint_hue: whole_degrees(tint.hue),
        tint_saturation: tint.saturation,
    })
}

fn whole_degrees(hue: f64) -> u16 {
    (hue.round_ties_even() as i64).rem_euclid(360) as u16
}

/// The first of `items` with the greatest `key`.
fn first_greatest(items: &[Family], key: impl Fn(&Family) -> f64) -> Option<Family> {
    let mut best: Option<Family> = None;
    for item in items {
        if best.is_none_or(|current| key(item) > key(&current)) {
            best = Some(*item);
        }
    }
    best
}

/// The colours of one hue, merged.
#[derive(Debug, Clone, Copy)]
struct Family {
    share: f64,
    hue: f64,
    saturation: f64,
    chroma: f64,
    skin: bool,
    score: f64,
}

/// Hue (a fraction of a turn), lightness and saturation of an RGB colour in `0..=1`.
fn hls(r: f64, g: f64, b: f64) -> (f64, f64, f64) {
    let max = r.max(g).max(b);
    let min = r.min(g).min(b);
    let sum = max + min;
    let range = max - min;
    let lightness = sum / 2.0;
    if min == max {
        return (0.0, lightness, 0.0);
    }
    let saturation = if lightness <= 0.5 { range / sum } else { range / (2.0 - max - min) };
    let (rc, gc, bc) = ((max - r) / range, (max - g) / range, (max - b) / range);
    let hue = if r == max {
        bc - gc
    } else if g == max {
        2.0 + rc - bc
    } else {
        4.0 + gc - rc
    };
    ((hue / 6.0).rem_euclid(1.0), lightness, saturation)
}

/// The image's hue families and how colourful the image is overall.
///
/// The image is reduced to a handful of colour clusters, which are grouped by hue; near-black and
/// near-white clusters belong to no family.
fn families_of(image: &Raster) -> (f64, Vec<Family>) {
    let swatches = quantize::quantize(&image.rgb, CLUSTERS);
    let total: u32 = swatches.iter().map(|swatch| swatch.pixels).sum();
    if total == 0 {
        return (0.0, Vec::new());
    }
    // Per family, in order of first appearance: share, then share-weighted r, g, b and chroma.
    let mut sums: Vec<(usize, [f64; 5])> = Vec::new();
    let mut colourfulness = 0.0;
    for swatch in &swatches {
        let [r, g, b] = swatch.rgb.map(f64::from);
        let (hue, lightness, saturation) = hls(r / 255.0, g / 255.0, b / 255.0);
        let share = f64::from(swatch.pixels) / f64::from(total);
        let chroma = saturation * (1.0 - (2.0 * lightness - 1.0).abs());
        colourfulness += share * chroma;
        if !(0.10..=0.93).contains(&lightness) {
            continue;
        }
        let key = (hue * FAMILIES as f64) as usize % FAMILIES;
        let at = match sums.iter().position(|(existing, _)| *existing == key) {
            Some(at) => at,
            None => {
                sums.push((key, [0.0; 5]));
                sums.len() - 1
            }
        };
        let family = &mut sums[at].1;
        family[0] += share;
        family[1] += share * r;
        family[2] += share * g;
        family[3] += share * b;
        family[4] += share * chroma;
    }
    let families = sums
        .into_iter()
        .map(|(_, [share, r, g, b, chroma_sum])| {
            let (hue, lightness, saturation) = hls(r / share / 255.0, g / share / 255.0, b / share / 255.0);
            let degrees = hue * 360.0;
            let skin = (SKIN_HUES.0..=SKIN_HUES.1).contains(&degrees) && lightness >= SKIN_MIN_LIGHTNESS;
            let chroma = chroma_sum / share;
            let weight = if skin { SKIN_WEIGHT } else { 1.0 };
            Family { share, hue: degrees, saturation, chroma, skin, score: share.powf(0.6) * (chroma + 0.04) * weight }
        })
        .collect();
    (colourfulness, families)
}

/// An RGB colour at `hue` degrees and HLS `saturation`, at lightness `lightness` (both `0..=1`).
pub fn rgb_from_hls(hue: u16, saturation: f64, lightness: f64) -> [u8; 3] {
    let h = f64::from(hue % 360) / 360.0;
    let s = saturation.clamp(0.0, 1.0);
    let l = lightness.clamp(0.0, 1.0);
    let m2 = if l <= 0.5 { l * (1.0 + s) } else { l + s - l * s };
    let m1 = 2.0 * l - m2;
    let channel = |t: f64| -> u8 {
        let t = t.rem_euclid(1.0);
        let v = if t < 1.0 / 6.0 {
            m1 + (m2 - m1) * t * 6.0
        } else if t < 0.5 {
            m2
        } else if t < 2.0 / 3.0 {
            m1 + (m2 - m1) * (2.0 / 3.0 - t) * 6.0
        } else {
            m1
        };
        (v * 255.0).round().clamp(0.0, 255.0) as u8
    };
    [channel(h + 1.0 / 3.0), channel(h), channel(h - 1.0 / 3.0)]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn solid(width: usize, height: usize, f: impl Fn(usize, usize) -> [u8; 3]) -> Raster {
        let mut rgb = Vec::with_capacity(width * height * 3);
        for y in 0..height {
            for x in 0..width {
                rgb.extend_from_slice(&f(x, y));
            }
        }
        Raster { width, height, rgb }
    }

    fn apart(a: u16, b: u16) -> u16 {
        let d = a.abs_diff(b);
        d.min(360 - d)
    }

    #[test]
    fn a_two_colour_image_gives_the_larger_vivid_area_as_accent() {
        // 70% blue on top, 30% red at the bottom.
        let image = solid(120, 180, |_, y| if y < 126 { [30, 60, 220] } else { [220, 40, 40] });
        let hues = hues_of(image, BANNER_FADE).expect("colourful image");
        assert!(apart(hues.accent_hue, 227) < 10, "accent {}", hues.accent_hue);
        assert!(apart(hues.secondary_hue, 0) < 10, "secondary {}", hues.secondary_hue);
        // The banner fade band is the bottom third, all red.
        assert!(apart(hues.tint_hue, 0) < 10, "tint {}", hues.tint_hue);
        assert!(hues.accent_saturation > 0.5);
    }

    #[test]
    fn the_cover_band_is_the_middle_of_the_image() {
        let image = solid(60, 90, |_, y| if (30..60).contains(&y) { [20, 200, 60] } else { [220, 40, 40] });
        let hues = hues_of(image, COVER_FADE).unwrap();
        assert!(apart(hues.tint_hue, 133) < 10, "tint {}", hues.tint_hue);
    }

    #[test]
    fn grey_and_dark_images_have_no_colour() {
        assert_eq!(hues_of(solid(64, 64, |x, _| [(x * 4) as u8; 3]), BANNER_FADE), None);
        assert_eq!(hues_of(solid(64, 64, |_, _| [3, 3, 6]), COVER_FADE), None);
        assert_eq!(hues_of(solid(64, 64, |_, _| [128, 128, 128]), COVER_FADE), None);
    }

    #[test]
    fn a_skin_heavy_image_picks_the_other_accent() {
        // Mostly light skin, a smaller area of vivid blue.
        let image = solid(100, 100, |x, _| if x < 70 { [250, 215, 180] } else { [30, 70, 230] });
        let hues = hues_of(image, BANNER_FADE).unwrap();
        assert!(apart(hues.accent_hue, 225) < 15, "accent {}", hues.accent_hue);
    }

    #[test]
    fn degenerate_images_are_none_not_a_panic() {
        assert_eq!(hues_of(Raster { width: 0, height: 0, rgb: Vec::new() }, BANNER_FADE), None);
        assert_eq!(hues_of(Raster { width: 4, height: 4, rgb: vec![0; 5] }, BANNER_FADE), None);
        assert_eq!(hues_of(solid(1, 1, |_, _| [200, 30, 30]), BANNER_FADE).map(|h| apart(h.accent_hue, 0) < 5), Some(true));
    }

    #[test]
    fn hls_round_trips_through_rgb() {
        let (h, l, s) = hls(0.2, 0.4, 0.8);
        let [r, g, b] = rgb_from_hls((h * 360.0).round() as u16, s, l);
        assert!(r.abs_diff(51) <= 2 && g.abs_diff(102) <= 2 && b.abs_diff(204) <= 2, "{r} {g} {b}");
    }

    #[test]
    fn thumbnails_keep_proportions() {
        let t = solid(1600, 400, |_, _| [1, 2, 3]).thumbnail(SAMPLE_SIZE);
        assert_eq!((t.width, t.height), (96, 24));
        let t = solid(360, 540, |_, _| [1, 2, 3]).thumbnail(SAMPLE_SIZE);
        assert_eq!((t.width, t.height), (36, 54));
    }
}

#[cfg(test)]
mod media_tests {
    use super::*;
    use crate::model::{Cache, Media};

    fn hues(accent: u16) -> Hues {
        Hues { accent_hue: accent, accent_saturation: 0.8, secondary_hue: 10, tint_hue: 120, tint_saturation: 0.5 }
    }

    #[test]
    fn the_seed_prefers_extracted_colours_then_cover_color_then_nothing() {
        let mut m = Media { cover_color: Some("#e4a15d".into()), ..Media::default() };
        assert_eq!(m.accent_seed(), Some([0xe4, 0xa1, 0x5d]));
        assert_eq!(m.tint_seed(), None);
        m.palette.poster = Some(hues(240));
        let seed = m.accent_seed().unwrap();
        assert!(seed[2] > seed[0] && seed[2] > seed[1], "blue seed {seed:?}");
        assert!(m.tint_seed().is_some());
        m.palette.banner = Some(hues(0));
        let seed = m.accent_seed().unwrap();
        assert!(seed[0] > seed[1] && seed[0] > seed[2], "the banner wins: {seed:?}");
        assert_eq!(Media::default().accent_seed(), None);
        let bad = Media { cover_color: Some("nope".into()), ..Media::default() };
        assert_eq!(bad.accent_seed(), None);
    }

    #[test]
    fn old_caches_load_and_new_ones_round_trip() {
        let old = r##"{"media":{"7":{"id":7,"title_romaji":"X","title_english":null,"title_native":null,
            "format":null,"status":null,"episodes":null,"season":null,"season_year":null,"start_year":null,
            "cover_url":null,"cover_color":"#112233","banner_url":null,"description":null,
            "average_score":null,"next_airing":null,"site_url":null}}}"##;
        let cache: Cache = serde_json::from_str(old).unwrap();
        assert_eq!(cache.media[&7].palette, Palette::default());
        assert_eq!(cache.media[&7].accent_seed(), Some([0x11, 0x22, 0x33]));

        let mut cache = cache;
        std::sync::Arc::make_mut(cache.media.get_mut(&7).unwrap()).palette =
            Palette { poster: Some(hues(200)), banner: None, poster_read: true, banner_read: true };
        let back: Cache = serde_json::from_str(&serde_json::to_string(&cache).unwrap()).unwrap();
        assert_eq!(back.media[&7].palette, cache.media[&7].palette);
    }

    #[test]
    fn hex_parsing_is_strict() {
        assert_eq!(parse_hex("#ff0080"), Some([255, 0, 128]));
        assert_eq!(parse_hex("ff0080"), Some([255, 0, 128]));
        assert_eq!(parse_hex("#fff"), None);
        assert_eq!(parse_hex("#gggggg"), None);
    }
}

#[cfg(test)]
mod cost {
    use super::*;

    /// `cargo test -p tana-core --release -- --ignored --nocapture palette_cost`
    #[test]
    #[ignore]
    fn palette_cost() {
        for noise in [24, 6] {
            cost_with(noise);
        }
    }

    fn cost_with(noise: i32) {
        let (w, h) = (360usize, 540usize);
        let mut seed = 12345u32;
        let mut rgb = Vec::with_capacity(w * h * 3);
        for y in 0..h {
            for x in 0..w {
                seed = seed.wrapping_mul(1664525).wrapping_add(1013904223);
                let n = (seed >> 24) as i32 % noise;
                let c = |base: i32| (base + n).clamp(0, 255) as u8;
                rgb.extend([c(x as i32 * 255 / w as i32), c(y as i32 * 255 / h as i32), c(120)]);
            }
        }
        let image = Raster { width: w, height: h, rgb };
        let runs = 200;
        let t = std::time::Instant::now();
        for _ in 0..runs {
            std::hint::black_box(hues_of(image.clone(), COVER_FADE));
        }
        println!("hues_of 360x540 noise {noise} (incl. clone): {:?} per image", t.elapsed() / runs);
    }
}

#[cfg(test)]
mod files {
    /// `TANA_PALETTE_DIR=<dir of jpgs> cargo test -p tana-core --release -- --ignored --nocapture palette_files`
    #[test]
    #[ignore]
    fn palette_files() {
        let Some(dir) = std::env::var_os("TANA_PALETTE_DIR") else { return };
        for entry in std::fs::read_dir(dir).unwrap().flatten() {
            let path = entry.path();
            let t = std::time::Instant::now();
            let (read, hues) = crate::images::file_hues(&path, true);
            println!("{} read={read} {:?} {:?}", path.display(), t.elapsed(), hues);
        }
    }
}
