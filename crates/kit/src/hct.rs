//! A small HCT (CAM16 hue and chroma, L* tone) implementation, enough to build a Tonal Spot dark
//! scheme from one seed colour: the whole scheme (`tonal_spot_dark`) or only its accent roles
//! (`Accents`, for per-show colour). No allocation, no tables.

use crate::paint::Color;
use crate::tokens::Palette;

const WHITE: [f64; 3] = [95.047, 100.0, 108.883];
const BG_LSTAR: f64 = 50.0;
const SURROUND: f64 = 2.0;

fn srgb_to_linear(c: u8) -> f64 {
    let v = c as f64 / 255.0;
    if v <= 0.040045 { v / 12.92 * 100.0 } else { ((v + 0.055) / 1.055).powf(2.4) * 100.0 }
}

fn linear_to_srgb(l: f64) -> u8 {
    let v = (l / 100.0).clamp(0.0, 1.0);
    let d = if v <= 0.0031308 { v * 12.92 } else { 1.055 * v.powf(1.0 / 2.4) - 0.055 };
    (d * 255.0).round().clamp(0.0, 255.0) as u8
}

fn y_from_lstar(l: f64) -> f64 {
    let ft = (l + 16.0) / 116.0;
    if ft.powi(3) > 216.0 / 24389.0 { ft.powi(3) * 100.0 } else { (116.0 * ft - 16.0) / (24389.0 / 27.0) * 100.0 }
}

/// CAM16 viewing conditions (the standard ones: D65, 50 L* background, average surround).
struct View {
    n: f64,
    aw: f64,
    nbb: f64,
    c: f64,
    fl: f64,
    z: f64,
    rgb_d: [f64; 3],
}

impl View {
    fn new() -> View {
        let la = 200.0 / std::f64::consts::PI * y_from_lstar(50.0) / 100.0;
        let [x, y, z] = WHITE;
        let rw = 0.401288 * x + 0.650173 * y - 0.051461 * z;
        let gw = -0.250268 * x + 1.204414 * y + 0.045854 * z;
        let bw = -0.002079 * x + 0.048952 * y + 0.953127 * z;
        let f = 0.8 + SURROUND / 10.0;
        let c = 0.59 + (0.69 - 0.59) * (SURROUND - 1.0).clamp(0.0, 1.0);
        let d = (f * (1.0 - (1.0 / 3.6) * ((-la - 42.0) / 92.0).exp())).clamp(0.0, 1.0);
        let rgb_d = [d * (100.0 / rw) + 1.0 - d, d * (100.0 / gw) + 1.0 - d, d * (100.0 / bw) + 1.0 - d];
        let k = 1.0 / (5.0 * la + 1.0);
        let k4 = k.powi(4);
        let k4f = 1.0 - k4;
        let fl = k4 * la + 0.1 * k4f * k4f * (5.0 * la).cbrt();
        let n = y_from_lstar(BG_LSTAR) / WHITE[1];
        let z = 1.48 + n.sqrt();
        let nbb = 0.725 / n.powf(0.2);
        let adapt = |v: f64, d: f64| {
            let t = (fl * d * v / 100.0).powf(0.42);
            400.0 * t / (t + 27.13)
        };
        let aw = (40.0 * adapt(rw, rgb_d[0]) + 20.0 * adapt(gw, rgb_d[1]) + adapt(bw, rgb_d[2])) / 20.0 * nbb;
        View { n, aw, nbb, c, fl, z, rgb_d }
    }

    /// `(hue degrees, chroma)` of an sRGB colour.
    fn hue_chroma(&self, rgb: [u8; 3]) -> (f64, f64) {
        let [r, g, b] = [srgb_to_linear(rgb[0]), srgb_to_linear(rgb[1]), srgb_to_linear(rgb[2])];
        let x = 0.41233895 * r + 0.35762064 * g + 0.18051042 * b;
        let y = 0.2126 * r + 0.7152 * g + 0.0722 * b;
        let z = 0.01932141 * r + 0.11916382 * g + 0.95034478 * b;
        let cone = [0.401288 * x + 0.650173 * y - 0.051461 * z, -0.250268 * x + 1.204414 * y + 0.045854 * z, -0.002079 * x + 0.048952 * y + 0.953127 * z];
        let a: Vec<f64> = (0..3)
            .map(|i| {
                let t = (self.fl * (self.rgb_d[i] * cone[i]).abs() / 100.0).powf(0.42);
                (self.rgb_d[i] * cone[i]).signum() * 400.0 * t / (t + 27.13)
            })
            .collect();
        let (ra, ga, ba) = (a[0], a[1], a[2]);
        let aa = (11.0 * ra - 12.0 * ga + ba) / 11.0;
        let bb = (ra + ga - 2.0 * ba) / 9.0;
        let u = (20.0 * ra + 20.0 * ga + 21.0 * ba) / 20.0;
        let p2 = (40.0 * ra + 20.0 * ga + ba) / 20.0;
        let hue = bb.atan2(aa).to_degrees().rem_euclid(360.0);
        let j = 100.0 * (p2 * self.nbb / self.aw).max(0.0).powf(self.c * self.z);
        let e = 0.25 * (((hue.to_radians()) + 2.0).cos() + 3.8);
        let t = 50000.0 / 13.0 * e * self.nbb * aa.hypot(bb) / (u + 0.305);
        let alpha = t.powf(0.9) * (1.64 - 0.29f64.powf(self.n)).powf(0.73);
        (hue, alpha * (j / 100.0).sqrt())
    }

    /// The sRGB colour of exactly this hue, chroma and tone, or `None` outside the gamut.
    fn solve_exact(&self, hue: f64, chroma: f64, tone: f64) -> Option<[u8; 3]> {
        let y = y_from_lstar(tone);
        let hr = hue.to_radians();
        let mut j = y.sqrt() * 11.0;
        let t_inner = 1.0 / (1.64 - 0.29f64.powf(self.n)).powf(0.73);
        let e = 0.25 * ((hr + 2.0).cos() + 3.8);
        let p1 = e * (50000.0 / 13.0) * self.nbb;
        let (hs, hc) = (hr.sin(), hr.cos());
        for iter in 0..5 {
            let jn = j / 100.0;
            let alpha = if chroma == 0.0 || j == 0.0 { 0.0 } else { chroma / jn.sqrt() };
            let t = (alpha * t_inner).powf(1.0 / 0.9);
            let ac = self.aw * jn.powf(1.0 / self.c / self.z);
            let p2 = ac / self.nbb;
            let gamma = 23.0 * (p2 + 0.305) * t / (23.0 * p1 + 11.0 * t * hc + 108.0 * t * hs);
            let (a, b) = (gamma * hc, gamma * hs);
            let ra = (460.0 * p2 + 451.0 * a + 288.0 * b) / 1403.0;
            let ga = (460.0 * p2 - 891.0 * a - 261.0 * b) / 1403.0;
            let ba = (460.0 * p2 - 220.0 * a - 6300.0 * b) / 1403.0;
            let inv = |x: f64| {
                let ax = x.abs();
                x.signum() * (27.13 * ax / (400.0 - ax)).max(0.0).powf(1.0 / 0.42)
            };
            let (rc, gc, bc) = (inv(ra), inv(ga), inv(ba));
            let lr = 1373.2198709594231 * rc - 1100.4251190754821 * gc - 7.278681089101213 * bc;
            let lg = -271.815969077903 * rc + 559.6580465940733 * gc - 32.46047482791194 * bc;
            let lb = 1.9622899599665666 * rc - 57.173814538844006 * gc + 308.7233197812385 * bc;
            if lr < 0.0 || lg < 0.0 || lb < 0.0 {
                return None;
            }
            let fnj = 0.2126 * lr + 0.7152 * lg + 0.0722 * lb;
            if fnj <= 0.0 {
                return None;
            }
            if iter == 4 || (fnj - y).abs() < 0.002 {
                if lr > 100.01 || lg > 100.01 || lb > 100.01 {
                    return None;
                }
                return Some([linear_to_srgb(lr), linear_to_srgb(lg), linear_to_srgb(lb)]);
            }
            j -= (fnj - y) * j / (2.0 * fnj);
        }
        None
    }

    /// The colour of this hue and tone with the largest chroma up to `chroma` that fits sRGB.
    fn solve(&self, hue: f64, chroma: f64, tone: f64) -> Color {
        if tone <= 0.0 || tone >= 100.0 {
            let v = linear_to_srgb(y_from_lstar(tone.clamp(0.0, 100.0)));
            return Color::rgb(u32::from_be_bytes([0, v, v, v]));
        }
        let pack = |c: [u8; 3]| Color::rgb(u32::from_be_bytes([0, c[0], c[1], c[2]]));
        if let Some(c) = self.solve_exact(hue, chroma, tone) {
            return pack(c);
        }
        // bisect the chroma down to the gamut edge
        let (mut lo, mut hi) = (0.0, chroma);
        let mut best = self.solve_exact(hue, 0.0, tone).unwrap_or([128; 3]);
        for _ in 0..12 {
            let mid = (lo + hi) / 2.0;
            match self.solve_exact(hue, mid, tone) {
                Some(c) => {
                    best = c;
                    lo = mid;
                }
                None => hi = mid,
            }
        }
        pack(best)
    }
}

/// The accent roles of a Tonal Spot dark scheme (primary, secondary, tertiary and their
/// containers); every surface, outline and error role is left to the app's own scheme.
#[derive(Clone, Copy, PartialEq, Debug)]
pub struct Accents {
    pub primary: Color,
    pub on_primary: Color,
    pub primary_container: Color,
    pub on_primary_container: Color,
    pub secondary: Color,
    pub on_secondary: Color,
    pub secondary_container: Color,
    pub on_secondary_container: Color,
    pub tertiary: Color,
    pub on_tertiary: Color,
    pub tertiary_container: Color,
    pub on_tertiary_container: Color,
    pub inverse_primary: Color,
}

impl Accents {
    /// Tonal Spot (dark) accents for `seed`, or `None` for a grey seed (chroma under 8), which
    /// has no hue worth following.
    pub fn tonal_spot(seed: Color) -> Option<Accents> {
        let px = seed.0;
        let rgb = [(px >> 16) as u8, (px >> 8) as u8, px as u8];
        let v = View::new();
        let (hue, chroma) = v.hue_chroma(rgb);
        if chroma < 8.0 {
            return None;
        }
        let p = |h: f64, c: f64, t: f64| v.solve(h, c, t);
        let th = (hue + 60.0).rem_euclid(360.0);
        Some(Accents {
            primary: p(hue, 36.0, 80.0),
            on_primary: p(hue, 36.0, 20.0),
            primary_container: p(hue, 36.0, 30.0),
            on_primary_container: p(hue, 36.0, 90.0),
            secondary: p(hue, 16.0, 80.0),
            on_secondary: p(hue, 16.0, 20.0),
            secondary_container: p(hue, 16.0, 30.0),
            on_secondary_container: p(hue, 16.0, 90.0),
            tertiary: p(th, 24.0, 80.0),
            on_tertiary: p(th, 24.0, 20.0),
            tertiary_container: p(th, 24.0, 30.0),
            on_tertiary_container: p(th, 24.0, 90.0),
            inverse_primary: p(hue, 36.0, 40.0),
        })
    }

    /// The accent roles of `pal` replaced by `self` blended `t` of the way (0: `pal` as it is).
    pub fn blend_into(&self, pal: &Palette, t: f32) -> Palette {
        let m = |a: Color, b: Color| a.lerp(b, t);
        Palette {
            primary: m(pal.primary, self.primary),
            on_primary: m(pal.on_primary, self.on_primary),
            primary_container: m(pal.primary_container, self.primary_container),
            on_primary_container: m(pal.on_primary_container, self.on_primary_container),
            secondary: m(pal.secondary, self.secondary),
            on_secondary: m(pal.on_secondary, self.on_secondary),
            secondary_container: m(pal.secondary_container, self.secondary_container),
            on_secondary_container: m(pal.on_secondary_container, self.on_secondary_container),
            tertiary: m(pal.tertiary, self.tertiary),
            on_tertiary: m(pal.on_tertiary, self.on_tertiary),
            tertiary_container: m(pal.tertiary_container, self.tertiary_container),
            on_tertiary_container: m(pal.on_tertiary_container, self.on_tertiary_container),
            inverse_primary: m(pal.inverse_primary, self.inverse_primary),
            ..*pal
        }
    }
}

/// `seed`'s hue at another `chroma` and `tone` (e.g. a dark container tinted by a show).
pub fn tinted(seed: Color, chroma: f64, tone: f64) -> Color {
    let px = seed.0;
    let v = View::new();
    let (hue, _) = v.hue_chroma([(px >> 16) as u8, (px >> 8) as u8, px as u8]);
    v.solve(hue, chroma, tone)
}

/// The whole Tonal Spot dark scheme of `seed` (material-color-utilities SchemeTonalSpot, 2021
/// spec, contrast 0): primary (hue, 36), secondary (hue, 16), tertiary (hue + 60, 24), neutral
/// (hue, 6) and neutral variant (hue, 8) tonal palettes; error roles are the fixed M3 ones.
pub fn tonal_spot_dark(seed: Color) -> Palette {
    let px = seed.0;
    let v = View::new();
    let (hue, _) = v.hue_chroma([(px >> 16) as u8, (px >> 8) as u8, px as u8]);
    let p = |h: f64, c: f64, t: f64| v.solve(h, c, t);
    let th = (hue + 60.0).rem_euclid(360.0);
    let n = |t: f64| p(hue, 6.0, t);
    let nv = |t: f64| p(hue, 8.0, t);
    Palette {
        primary: p(hue, 36.0, 80.0),
        on_primary: p(hue, 36.0, 20.0),
        primary_container: p(hue, 36.0, 30.0),
        on_primary_container: p(hue, 36.0, 90.0),
        secondary: p(hue, 16.0, 80.0),
        on_secondary: p(hue, 16.0, 20.0),
        secondary_container: p(hue, 16.0, 30.0),
        on_secondary_container: p(hue, 16.0, 90.0),
        tertiary: p(th, 24.0, 80.0),
        on_tertiary: p(th, 24.0, 20.0),
        tertiary_container: p(th, 24.0, 30.0),
        on_tertiary_container: p(th, 24.0, 90.0),
        error: Color::rgb(0xFFB4AB),
        on_error: Color::rgb(0x690005),
        error_container: Color::rgb(0x93000A),
        on_error_container: Color::rgb(0xFFDAD6),
        surface: n(6.0),
        on_surface: n(90.0),
        on_surface_variant: nv(80.0),
        surface_container_lowest: n(4.0),
        surface_container_low: n(10.0),
        surface_container: n(12.0),
        surface_container_high: n(17.0),
        surface_container_highest: n(22.0),
        outline: nv(60.0),
        outline_variant: nv(30.0),
        inverse_surface: n(90.0),
        inverse_on_surface: n(20.0),
        inverse_primary: p(hue, 36.0, 40.0),
        scrim: Color::rgb(0x000000),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_whole_scheme_of_the_app_seed() {
        let s = tonal_spot_dark(Color::rgb(0x8DA2F5));
        for (got, want) in [
            (s.surface, 0x121318),
            (s.surface_container_low, 0x1A1B21),
            (s.surface_container, 0x1E1F25),
            (s.surface_container_high, 0x292A2F),
            (s.surface_container_highest, 0x34343A),
            (s.on_surface, 0xE3E1E9),
            (s.on_surface_variant, 0xC6C5D0),
            (s.outline, 0x90909A),
            (s.outline_variant, 0x45464F),
            (s.primary, 0xB7C4FF),
        ] {
            assert!(near(got, want, 4), "{:06x} vs {want:06x}", got.0 & 0xFFFFFF);
        }
    }

    fn near(a: Color, b: u32, tol: i32) -> bool {
        let ch = |c: u32, s: u32| ((c >> s) & 0xFF) as i32;
        [16, 8, 0].iter().all(|&s| (ch(a.0, s) - ch(b, s)).abs() <= tol)
    }

    #[test]
    fn the_app_seed_gives_the_app_scheme() {
        // the accent roles tana's theme.rs holds (Tonal Spot, dark) for seed #8DA2F5
        let a = Accents::tonal_spot(Color::rgb(0x8DA2F5)).unwrap();
        assert!(near(a.primary, 0xB7C4FF, 6), "{:06x}", a.primary.0 & 0xFFFFFF);
        assert!(near(a.on_primary, 0x1E2D61, 6), "{:06x}", a.on_primary.0 & 0xFFFFFF);
        assert!(near(a.primary_container, 0x354479, 6), "{:06x}", a.primary_container.0 & 0xFFFFFF);
        assert!(near(a.secondary_container, 0x424659, 6), "{:06x}", a.secondary_container.0 & 0xFFFFFF);
        assert!(near(a.tertiary, 0xE3BADA, 8), "{:06x}", a.tertiary.0 & 0xFFFFFF);
    }

    #[test]
    fn greys_have_no_accent_and_warm_seeds_are_warm() {
        assert!(Accents::tonal_spot(Color::rgb(0x808080)).is_none());
        assert!(Accents::tonal_spot(Color::rgb(0xFFFFFF)).is_none());
        let a = Accents::tonal_spot(Color::rgb(0xE4A15D)).unwrap();
        let (r, b) = ((a.primary.0 >> 16) & 0xFF, a.primary.0 & 0xFF);
        assert!(r > b, "an orange seed gives a warm primary");
    }
}
