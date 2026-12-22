//! Text: embedded Google Sans Flex via ab_glyph, a bounded A8 glyph cache, ellipsis and wrapping,
//! and lazily memory-mapped system fallback fonts for glyphs it lacks (CJK titles, symbols,
//! scripts outside Latin).

use std::collections::{HashMap, HashSet};
use std::path::PathBuf;
use std::sync::Arc;

use ab_glyph::{Font, FontRef, GlyphId, PxScale, ScaleFont, point};

use crate::paint::{Color, Painter};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum Weight {
    Regular = 0,
    Medium = 1,
    SemiBold = 2,
    /// 600 at width 112.5, for headings.
    Heading = 3,
}

/// `size` is the font size in logical px (CSS-like em size).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct TextStyle {
    pub weight: Weight,
    pub size: f32,
}

impl TextStyle {
    pub const fn new(weight: Weight, size: f32) -> TextStyle {
        TextStyle { weight, size }
    }
    pub const fn weighted(self, weight: Weight) -> TextStyle {
        TextStyle { weight, ..self }
    }
}

/// Font index of the first fallback; the embedded faces are below it.
const FALLBACK: u8 = 4;
const MAX_FALLBACKS: usize = 4;
const CACHE_LIMIT: usize = 1 << 20;

struct Glyph {
    w: u16,
    h: u16,
    left: i16,
    top: i16,
    data: Box<[u8]>,
}

/// One laid-out character; positions are physical px relative to the line origin.
struct G {
    ch: char,
    byte: usize,
    font: u8,
    gid: GlyphId,
    x: f32,
    adv: f32,
}

/// System fonts loaded so far, and the characters no system font was found for.
#[derive(Default)]
struct Fallbacks {
    fonts: Vec<FontRef<'static>>,
    files: Vec<(PathBuf, u32)>,
    missed: HashSet<char>,
}

impl Fallbacks {
    /// The loaded font that has `ch`, loading one from the system if none does yet.
    fn pick(&mut self, ch: char) -> Option<(usize, GlyphId)> {
        let has = |f: &FontRef<'static>| Some(f.glyph_id(ch)).filter(|g| g.0 != 0);
        if let Some(hit) = self.fonts.iter().enumerate().find_map(|(i, f)| has(f).map(|g| (i, g))) {
            return Some(hit);
        }
        if self.fonts.len() >= MAX_FALLBACKS || self.missed.contains(&ch) {
            return None;
        }
        for file in system_fonts(ch) {
            if self.files.contains(&file) {
                continue;
            }
            let Ok(f) = std::fs::File::open(&file.0) else { continue };
            let Ok(map) = (unsafe { memmap2::Mmap::map(&f) }) else { continue };
            if !FontRef::try_from_slice_and_index(&map[..], file.1).is_ok_and(|f| f.glyph_id(ch).0 != 0) {
                continue;
            }
            // kept for the rest of the run: glyphs are rasterised from it on demand
            let map: &'static memmap2::Mmap = Box::leak(Box::new(map));
            let Ok(font) = FontRef::try_from_slice_and_index(&map[..], file.1) else { continue };
            let g = font.glyph_id(ch);
            self.fonts.push(font);
            self.files.push(file);
            return Some((self.fonts.len() - 1, g));
        }
        self.missed.insert(ch);
        None
    }
}

pub struct Text {
    scale: f32,
    fonts: [FontRef<'static>; 4],
    fallback: Fallbacks,
    cache: HashMap<(u8, u16, u16, u8), Glyph>,
    old: HashMap<(u8, u16, u16, u8), Glyph>,
    cache_bytes: usize,
    // Short, repeatedly measured captions. Long descriptions bypass this cache.
    layouts: HashMap<String, (TextStyle, Arc<[G]>)>,
}

fn px_scale(f: &FontRef<'_>, size_phys: f32) -> PxScale {
    // ab_glyph scales by ascent+descent; convert so `size_phys` is the em size.
    let upem = f.units_per_em().unwrap_or(1000.0);
    PxScale::from(size_phys * f.height_unscaled() / upem)
}

impl Text {
    pub fn new(scale: f32) -> Text {
        let load = |b: &'static [u8]| FontRef::try_from_slice(b).expect("embedded font");
        Text {
            scale,
            fonts: [
                load(include_bytes!("../assets/fonts/GoogleSansFlex-Regular.ttf")),
                load(include_bytes!("../assets/fonts/GoogleSansFlex-Medium.ttf")),
                load(include_bytes!("../assets/fonts/GoogleSansFlex-SemiBold.ttf")),
                load(include_bytes!("../assets/fonts/GoogleSansFlex-Heading.ttf")),
            ],
            fallback: Fallbacks::default(),
            cache: HashMap::new(),
            old: HashMap::new(),
            cache_bytes: 0,
            layouts: HashMap::new(),
        }
    }

    pub fn set_scale(&mut self, scale: f32) {
        if self.scale != scale {
            self.layouts.clear();
        }
        self.scale = scale;
    }

    /// Ascent and descent (both positive) in logical px.
    pub fn metrics(&self, st: &TextStyle) -> (f32, f32) {
        let f = &self.fonts[st.weight as usize];
        let upem = f.units_per_em().unwrap_or(1000.0);
        (f.ascent_unscaled() / upem * st.size, -f.descent_unscaled() / upem * st.size)
    }

    /// Baseline y for a line box starting at `top` with height `line_h`.
    pub fn baseline_in(&self, top: f32, line_h: f32, st: &TextStyle) -> f32 {
        let (a, d) = self.metrics(st);
        (top + (line_h - (a + d)) / 2.0 + a).round()
    }

    // ---- fallback fonts -------------------------------------------------------------------

    fn pick(&mut self, ch: char, weight: Weight) -> (u8, GlyphId) {
        let id = self.fonts[weight as usize].glyph_id(ch);
        if id.0 != 0 || ch.is_whitespace() {
            return (weight as u8, id);
        }
        match self.fallback.pick(ch) {
            Some((i, g)) => (FALLBACK + i as u8, g),
            None => (weight as u8, id),
        }
    }

    fn font(&self, i: u8) -> &FontRef<'static> {
        match i.checked_sub(FALLBACK) {
            Some(f) => &self.fallback.fonts[f as usize],
            None => &self.fonts[i as usize],
        }
    }

    // ---- layout ---------------------------------------------------------------------------

    fn layout(&mut self, s: &str, size_phys: f32, st: &TextStyle) -> Arc<[G]> {
        let cacheable = s.len() <= 96;
        if cacheable && let Some((style, glyphs)) = self.layouts.get(s) && style == st {
            return glyphs.clone();
        }
        let weight = st.weight;
        let mut out: Vec<G> = Vec::with_capacity(s.len());
        let mut pen = 0.0f32;
        let mut prev: Option<(u8, GlyphId)> = None;
        for (byte, ch) in s.char_indices() {
            let ch = if ch.is_control() { ' ' } else { ch };
            let (fi, gid) = self.pick(ch, weight);
            let font = self.font(fi);
            let sf = font.as_scaled(px_scale(font, size_phys));
            if let Some((pf, pg)) = prev {
                if pf == fi {
                    pen += sf.kern(pg, gid);
                }
            }
            let adv = sf.h_advance(gid);
            out.push(G { ch, byte, font: fi, gid, x: pen, adv });
            pen += adv;
            prev = Some((fi, gid));
        }
        let glyphs: Arc<[G]> = out.into();
        if cacheable {
            if self.layouts.len() >= 128 {
                self.layouts.clear();
            }
            self.layouts.insert(s.to_owned(), (*st, glyphs.clone()));
        }
        glyphs
    }

    fn width_phys(g: &[G]) -> f32 {
        g.last().map(|l| l.x + l.adv).unwrap_or(0.0)
    }

    /// Width in logical px.
    pub fn measure(&mut self, s: &str, st: &TextStyle) -> f32 {
        let g = self.layout(s, st.size * self.scale, st);
        Self::width_phys(&g) / self.scale
    }

    /// Byte index of the character boundary closest to logical x (relative to the text origin).
    pub fn index_at(&mut self, s: &str, st: &TextStyle, x: f32) -> usize {
        let g = self.layout(s, st.size * self.scale, st);
        let xp = x * self.scale;
        for (i, c) in g.iter().enumerate() {
            if xp < c.x + c.adv / 2.0 {
                return g[i].byte;
            }
        }
        s.len()
    }

    // ---- drawing --------------------------------------------------------------------------

    /// Draws a single line with the baseline at `baseline` (logical). Returns its width.
    pub fn draw(&mut self, p: &mut Painter, s: &str, x: f32, baseline: f32, st: &TextStyle, c: Color) -> f32 {
        let size = st.size * self.scale;
        let g = self.layout(s, size, st);
        let by =(baseline * self.scale).round() as i32;
        self.render(p, &g, x * self.scale, by, size, c);
        Self::width_phys(&g) / self.scale
    }

    fn render(&mut self, p: &mut Painter, glyphs: &[G], ox: f32, by: i32, size: f32, c: Color) {
        let sq = (size * 4.0).round() as u16;
        for g in glyphs {
            if g.ch.is_whitespace() {
                continue;
            }
            let fx = ox + g.x;
            let xi = fx.floor();
            let sub = (((fx - xi) * 4.0) as u8).min(3);
            let key = (g.font, g.gid.0, sq, sub);
            if !self.cache.contains_key(&key) {
                // Two generations: when the current one is half the limit it becomes the old one
                // (dropping the previous old one), and glyphs still in use are pulled back from
                // it. Dropping everything at once re-rasterised the whole screen's text in one
                // frame (a spike with CJK titles).
                if self.cache_bytes > CACHE_LIMIT / 2 {
                    self.old = std::mem::take(&mut self.cache);
                    self.cache_bytes = 0;
                }
                let gl = match self.old.remove(&key) {
                    Some(gl) => gl,
                    None => raster(self.font(g.font), g.gid, size, sub),
                };
                self.cache_bytes += gl.data.len() + 32;
                self.cache.insert(key, gl);
            }
            let gl = &self.cache[&key];
            if gl.w > 0 {
                p.blit_a8(xi as i32 + gl.left as i32, by + gl.top as i32, gl.w as usize, gl.h as usize, &gl.data, c);
            }
        }
    }

    // ---- ellipsis -------------------------------------------------------------------------

    /// `s` shortened with an end ellipsis to fit `max_w` logical px.
    pub fn fit_end(&mut self, s: &str, max_w: f32, st: &TextStyle) -> String {
        let size = st.size * self.scale;
        let g = self.layout(s, size, st);
        let max = max_w * self.scale;
        if Self::width_phys(&g) <= max {
            return s.to_string();
        }
        let ell = self.layout("\u{2026}", size, st);
        let ew = Self::width_phys(&ell);
        let mut n = 0;
        while n < g.len() && g[n].x + g[n].adv + ew <= max {
            n += 1;
        }
        let end = if n < g.len() { g[n].byte } else { s.len() };
        format!("{}\u{2026}", s[..end].trim_end())
    }

    /// `s` shortened with a middle ellipsis (keeps the end, e.g. a file extension).
    pub fn fit_middle(&mut self, s: &str, max_w: f32, st: &TextStyle) -> String {
        let size = st.size * self.scale;
        let g = self.layout(s, size, st);
        let max = max_w * self.scale;
        let total = Self::width_phys(&g);
        if total <= max {
            return s.to_string();
        }
        let ell = self.layout("\u{2026}", size, st);
        let ew = Self::width_phys(&ell);
        let n = g.len();
        let head_w = |h: usize| if h == 0 { 0.0 } else { g[h].x };
        let tail_w = |t: usize| if t == 0 { 0.0 } else { total - g[n - t].x };
        let (mut h, mut t) = (0usize, 0usize);
        loop {
            let mut moved = false;
            if h + t + 1 < n && head_w(h) + ew + tail_w(t + 1) <= max {
                t += 1;
                moved = true;
            }
            if h + t + 1 < n && head_w(h + 1) + ew + tail_w(t) <= max {
                h += 1;
                moved = true;
            }
            if !moved {
                break;
            }
        }
        let hb = if h < n { g[h].byte } else { s.len() };
        let tb = if t == 0 { s.len() } else { g[n - t].byte };
        format!("{}\u{2026}{}", &s[..hb], &s[tb..])
    }

    pub fn draw_ellipsis(&mut self, p: &mut Painter, s: &str, x: f32, baseline: f32, max_w: f32, st: &TextStyle, c: Color) -> f32 {
        let t = self.fit_end(s, max_w, st);
        self.draw(p, &t, x, baseline, st, c)
    }

    pub fn draw_middle_ellipsis(&mut self, p: &mut Painter, s: &str, x: f32, baseline: f32, max_w: f32, st: &TextStyle, c: Color) -> f32 {
        let t = self.fit_middle(s, max_w, st);
        self.draw(p, &t, x, baseline, st, c)
    }

    // ---- wrapping -------------------------------------------------------------------------

    /// Greedy word wrap to `max_w`, at most `max_lines`; the last line gets an end ellipsis if
    /// text remains.
    pub fn wrap(&mut self, s: &str, max_w: f32, max_lines: usize, st: &TextStyle) -> Vec<String> {
        let mut lines = Vec::new();
        let mut rest = s.trim();
        let size = st.size * self.scale;
        let max = max_w * self.scale;
        while !rest.is_empty() && lines.len() < max_lines {
            if lines.len() + 1 == max_lines {
                lines.push(self.fit_end(rest, max_w, st));
                break;
            }
            let g = self.layout(rest, size, st);
            let nl = rest.find('\n');
            let mut cut = None;
            for (i, c) in g.iter().enumerate() {
                if nl == Some(c.byte) {
                    cut = Some((c.byte, c.byte + 1));
                    break;
                }
                if c.x + c.adv > max && i > 0 {
                    // break at the last space at or before i, else mid-word
                    match g[..=i].iter().rposition(|q| q.ch == ' ') {
                        Some(sp) if sp > 0 => cut = Some((g[sp].byte, g[sp].byte + 1)),
                        _ => cut = Some((c.byte, c.byte)),
                    }
                    break;
                }
            }
            match cut {
                Some((end, next)) => {
                    lines.push(rest[..end].trim_end().to_string());
                    rest = rest[next..].trim_start();
                }
                None => {
                    lines.push(rest.to_string());
                    rest = "";
                }
            }
        }
        lines
    }

    /// Draws wrapped text; each line occupies `line_h`. Returns the number of lines drawn.
    pub fn draw_wrapped(&mut self, p: &mut Painter, s: &str, x: f32, top: f32, max_w: f32, max_lines: usize, line_h: f32, st: &TextStyle, c: Color) -> usize {
        let lines = self.wrap(s, max_w, max_lines, st);
        for (i, l) in lines.iter().enumerate() {
            let b = self.baseline_in(top + i as f32 * line_h, line_h, st);
            self.draw(p, l, x, b, st, c);
        }
        lines.len()
    }
}

fn raster(font: &FontRef<'_>, gid: GlyphId, size_phys: f32, sub: u8) -> Glyph {
    let g = gid.with_scale_and_position(px_scale(font, size_phys), point(sub as f32 / 4.0, 0.0));
    match font.outline_glyph(g) {
        Some(o) => {
            let b = o.px_bounds();
            let (w, h) = (b.width() as usize, b.height() as usize);
            let mut data = vec![0u8; w * h];
            o.draw(|x, y, v| {
                let i = y as usize * w + x as usize;
                if i < data.len() {
                    data[i] = (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8;
                }
            });
            Glyph { w: w as u16, h: h as u16, left: b.min.x as i16, top: b.min.y as i16, data: data.into_boxed_slice() }
        }
        None => Glyph { w: 0, h: 0, left: 0, top: 0, data: Box::new([]) },
    }
}

/// Font files (path, face index) that may have `ch`, the best first.
#[cfg(unix)]
fn system_fonts(ch: char) -> Vec<(PathBuf, u32)> {
    let out = std::process::Command::new("fc-match")
        .arg("-f")
        .arg("%{file}\n%{index}")
        .arg(format!(":charset={:x}", ch as u32))
        .output();
    let Some(s) = out.ok().and_then(|o| String::from_utf8(o.stdout).ok()) else { return Vec::new() };
    let mut it = s.lines();
    let Some(path) = it.next().map(str::trim).filter(|p| !p.is_empty()) else { return Vec::new() };
    let index = it.next().and_then(|i| i.trim().parse::<u32>().ok()).unwrap_or(0);
    vec![(path.into(), index)]
}

#[cfg(windows)]
fn system_fonts(_ch: char) -> Vec<(PathBuf, u32)> {
    let dir = std::env::var_os("WINDIR").map(PathBuf::from).unwrap_or_else(|| "C:\\Windows".into()).join("Fonts");
    ["YuGothM.ttc", "meiryo.ttc", "msgothic.ttc", "segoeui.ttf", "seguisym.ttf"].iter().map(|f| (dir.join(f), 0)).filter(|f| f.0.exists()).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn caption_layout_follows_style_and_scale() {
        let mut t = Text::new(1.0);
        let st = TextStyle::new(Weight::Regular, 14.0);
        let width = t.measure("Episode 1", &st);
        assert_eq!(width, t.measure("Episode 1", &st));
        assert!(t.measure("Episode 1", &st.weighted(Weight::Heading)) > width);
        assert_eq!(width, t.measure("Episode 1", &st));
        t.set_scale(2.0);
        assert_eq!(width, t.measure("Episode 1", &st));
    }

    #[test]
    fn missing_characters_come_from_system_fonts_and_each_is_looked_up_once() {
        let mut t = Text::new(1.0);
        // an arrow first: the font found for it must not be the only one ever tried
        for ch in ['\u{2192}', '\u{65e5}', '\u{416}'] {
            let (font, gid) = t.pick(ch, Weight::Regular);
            // a machine without such a font leaves the character to the embedded face
            assert!(if font >= FALLBACK { gid.0 != 0 } else { t.fallback.missed.contains(&ch) });
        }
        let n = t.fallback.fonts.len();
        t.pick('\u{2192}', Weight::Regular);
        assert_eq!(n, t.fallback.fonts.len());
    }

    #[test]
    fn ellipsis_and_wrap() {
        let mut t = Text::new(1.0);
        let st = TextStyle::new(Weight::Regular, 14.0);
        let full = "Tensei shitara Slime Datta Ken 3rd Season";
        let w = t.measure(full, &st);
        assert!(w > 100.0);
        let e = t.fit_end(full, 100.0, &st);
        assert!(e.ends_with('\u{2026}') && t.measure(&e, &st) <= 100.0, "{e}");
        let m = t.fit_middle("Frieren - 01 [1080p][ABCDEF12].mkv", 150.0, &st);
        assert!(m.contains('\u{2026}') && m.ends_with(".mkv") && t.measure(&m, &st) <= 150.0, "{m}");
        let lines = t.wrap("one two three four five six seven eight nine ten eleven", 90.0, 3, &st);
        assert_eq!(lines.len(), 3);
        assert!(lines[2].ends_with('\u{2026}'));
        assert!(lines.iter().all(|l| t.measure(l, &st) <= 90.0));
        assert_eq!(t.index_at("abc", &st, 0.0), 0);
        assert_eq!(t.index_at("abc", &st, 1000.0), 3);
    }
}
