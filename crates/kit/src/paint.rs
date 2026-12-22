//! Software painter over the softbuffer `u32` buffer (premultiplied ARGB).
//!
//! The public API takes logical pixels (`f32`); the buffer is in physical pixels, converted with
//! the painter's scale. Edges snap to whole physical pixels. Images and masks are drawn at their
//! native size (no scaling in the hot path).

use crate::icons::Mask;
use crate::image::Image;

#[derive(Clone, Copy, Debug, PartialEq, Default)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub w: f32,
    pub h: f32,
}

impl Rect {
    pub const fn new(x: f32, y: f32, w: f32, h: f32) -> Rect {
        Rect { x, y, w, h }
    }
    pub fn right(&self) -> f32 {
        self.x + self.w
    }
    pub fn bottom(&self) -> f32 {
        self.y + self.h
    }
    pub fn contains(&self, px: f32, py: f32) -> bool {
        px >= self.x && px < self.x + self.w && py >= self.y && py < self.y + self.h
    }
    pub fn inset(&self, d: f32) -> Rect {
        Rect::new(self.x + d, self.y + d, (self.w - 2.0 * d).max(0.0), (self.h - 2.0 * d).max(0.0))
    }
    pub fn offset(&self, dx: f32, dy: f32) -> Rect {
        Rect::new(self.x + dx, self.y + dy, self.w, self.h)
    }
    pub fn intersect(&self, o: &Rect) -> Rect {
        let x = self.x.max(o.x);
        let y = self.y.max(o.y);
        let r = self.right().min(o.right());
        let b = self.bottom().min(o.bottom());
        Rect::new(x, y, (r - x).max(0.0), (b - y).max(0.0))
    }
    pub fn is_empty(&self) -> bool {
        self.w <= 0.0 || self.h <= 0.0
    }
}

/// Premultiplied ARGB colour.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Color(pub u32);

impl Color {
    pub const TRANSPARENT: Color = Color(0);
    /// Opaque colour from 0xRRGGBB.
    pub const fn rgb(c: u32) -> Color {
        Color(0xFF00_0000 | (c & 0xFF_FFFF))
    }
    /// Colour from 0xRRGGBB and an alpha 0..=255 (premultiplies).
    pub fn rgba(c: u32, a: u8) -> Color {
        Color(mul255(0xFF00_0000 | (c & 0xFF_FFFF), a as u32))
    }
    pub fn alpha(self) -> u8 {
        (self.0 >> 24) as u8
    }
    pub fn is_opaque(self) -> bool {
        self.0 >> 24 == 255
    }
    /// Scale the whole colour by `f` (0..=1), i.e. multiply its opacity.
    pub fn fade(self, f: f32) -> Color {
        Color(mul255(self.0, (f.clamp(0.0, 1.0) * 255.0 + 0.5) as u32))
    }
    pub fn lerp(self, o: Color, t: f32) -> Color {
        let t = (t.clamp(0.0, 1.0) * 256.0) as u32;
        let ch = |s: u32| {
            let a = (self.0 >> s) & 0xFF;
            let b = (o.0 >> s) & 0xFF;
            (((a * (256 - t) + b * t) >> 8).min(255)) << s
        };
        Color(ch(24) | ch(16) | ch(8) | ch(0))
    }
}

/// Multiply all four channels of a premultiplied pixel by `f/255`.
#[inline(always)]
pub(crate) fn mul255(c: u32, f: u32) -> u32 {
    let rb = (c & 0x00FF_00FF) * f + 0x0080_0080;
    let rb = ((rb + ((rb >> 8) & 0x00FF_00FF)) >> 8) & 0x00FF_00FF;
    let ag = ((c >> 8) & 0x00FF_00FF) * f + 0x0080_0080;
    let ag = (ag + ((ag >> 8) & 0x00FF_00FF)) & 0xFF00_FF00;
    rb | ag
}

/// Constant source-over, using the same rounded division by 255 as mul255.
fn blend_row(row: &mut [u32], src: u32) {
    let f = 255 - (src >> 24);
    #[cfg(target_arch = "x86_64")]
    let row = {
        use std::arch::x86_64::*;
        let (blocks, tail) = row.as_chunks_mut::<4>();
        // SAFETY: SSE2 is baseline on x86-64. Each unaligned access covers one
        // complete four-pixel block. The largest product plus bias is 65153.
        unsafe {
            let factor = _mm_set1_epi16(f as i16);
            let source = _mm_set1_epi32(src as i32);
            let scale = |x| {
                let biased = _mm_add_epi16(_mm_mullo_epi16(x, factor), _mm_set1_epi16(128));
                _mm_mulhi_epu16(biased, _mm_set1_epi16(257))
            };
            for block in blocks {
                let p = block.as_mut_ptr().cast();
                let v = _mm_loadu_si128(p);
                let lo = scale(_mm_unpacklo_epi8(v, _mm_setzero_si128()));
                let hi = scale(_mm_unpackhi_epi8(v, _mm_setzero_si128()));
                _mm_storeu_si128(p, _mm_add_epi8(_mm_packus_epi16(lo, hi), source));
            }
        }
        tail
    };
    for d in row {
        *d = src.wrapping_add(mul255(*d, f));
    }
}

#[test]
fn blend_row_matches_source_over() {
    for a in 0..=255 {
        let mut pixels = std::array::from_fn::<_, 259, _>(|i| (i as u8 as u32) * 0x01010101);
        let src = Color::rgba(0x456789, a).0;
        let expected = pixels.map(|p| over(p, src));
        blend_row(&mut pixels, src);
        assert_eq!(pixels, expected);
    }
}

/// Source-over for premultiplied pixels.
#[inline(always)]
pub(crate) fn over(dst: u32, src: u32) -> u32 {
    let a = src >> 24;
    if a == 255 {
        src
    } else if a == 0 {
        dst
    } else {
        src.wrapping_add(mul255(dst, 255 - a))
    }
}

#[inline(always)]
fn gray(px: u32) -> u32 {
    let r = (px >> 16) & 0xFF;
    let g = (px >> 8) & 0xFF;
    let b = px & 0xFF;
    let l = (r * 77 + g * 150 + b * 29) >> 8;
    (px & 0xFF00_0000) | (l << 16) | (l << 8) | l
}

/// `a` moved towards `b` by `t/256`, channel by channel.
#[inline(always)]
fn mix(a: u32, b: u32, t: u32) -> u32 {
    let ch = |s: u32| ((((a >> s) & 0xFF) * (256 - t) + ((b >> s) & 0xFF) * t) >> 8) << s;
    ch(24) | ch(16) | ch(8) | ch(0)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct IRect {
    x0: i32,
    y0: i32,
    x1: i32,
    y1: i32,
}

impl IRect {
    fn intersect(self, o: IRect) -> IRect {
        IRect { x0: self.x0.max(o.x0), y0: self.y0.max(o.y0), x1: self.x1.min(o.x1), y1: self.y1.min(o.y1) }
    }
}

pub struct Painter<'a> {
    buf: &'a mut [u32],
    w: usize,
    h: usize,
    scale: f32,
    clip: IRect,
    stack: Vec<IRect>,
}

const MAX_CORNER: usize = 64;

impl<'a> Painter<'a> {
    pub fn new(buf: &'a mut [u32], w: usize, h: usize, scale: f32) -> Painter<'a> {
        Painter { buf, w, h, scale, clip: IRect { x0: 0, y0: 0, x1: w as i32, y1: h as i32 }, stack: Vec::new() }
    }

    /// Logical size of the surface.
    pub fn size(&self) -> (f32, f32) {
        (self.w as f32 / self.scale, self.h as f32 / self.scale)
    }
    pub fn scale(&self) -> f32 {
        self.scale
    }
    /// Width in physical pixels of a "1 px" line.
    pub fn line_px(&self) -> i32 {
        (self.scale.round() as i32).max(1)
    }

    fn phys(&self, r: Rect) -> IRect {
        let s = self.scale;
        IRect {
            x0: (r.x * s).round() as i32,
            y0: (r.y * s).round() as i32,
            x1: ((r.x + r.w) * s).round() as i32,
            y1: ((r.y + r.h) * s).round() as i32,
        }
    }

    // ---- clip -----------------------------------------------------------------------------

    pub fn push_clip(&mut self, r: Rect) {
        let c = self.phys(r);
        self.push_clip_i(c);
    }
    fn push_clip_i(&mut self, c: IRect) {
        self.stack.push(self.clip);
        self.clip = self.clip.intersect(c);
    }
    pub fn pop_clip(&mut self) {
        if let Some(c) = self.stack.pop() {
            self.clip = c;
        }
    }
    /// Current clip in logical pixels.
    pub fn clip_rect(&self) -> Rect {
        let s = self.scale;
        Rect::new(
            self.clip.x0 as f32 / s,
            self.clip.y0 as f32 / s,
            (self.clip.x1 - self.clip.x0).max(0) as f32 / s,
            (self.clip.y1 - self.clip.y0).max(0) as f32 / s,
        )
    }

    // ---- fills ----------------------------------------------------------------------------

    pub fn clear(&mut self, c: Color) {
        // The next draws immediately read and blend over this ground.
        self.buf.fill(c.0);
    }

    pub fn fill_rect(&mut self, r: Rect, c: Color) {
        let p = self.phys(r);
        self.fill_rect_i(p, c);
    }

    fn fill_rect_i(&mut self, p: IRect, c: Color) {
        if c.alpha() == 0 {
            return;
        }
        let p = p.intersect(self.clip);
        if p.x1 <= p.x0 || p.y1 <= p.y0 {
            return;
        }
        for y in p.y0..p.y1 {
            let row = &mut self.buf[y as usize * self.w + p.x0 as usize..y as usize * self.w + p.x1 as usize];
            if c.is_opaque() {
                row.fill(c.0);
            } else {
                blend_row(row, c.0);
            }
        }
    }

    pub fn fill_rounded_rect(&mut self, r: Rect, radius: f32, c: Color) {
        self.fill_rounded_rect4(r, [radius; 4], c);
    }

    /// Radii order: top-left, top-right, bottom-right, bottom-left (logical px).
    pub fn fill_rounded_rect4(&mut self, r: Rect, radii: [f32; 4], c: Color) {
        if c.alpha() == 0 {
            return;
        }
        let p = self.phys(r);
        let opaque = c.is_opaque();
        let col = c.0;
        let s = self.scale;
        self.rrect_rows(
            p,
            radii.map(|v| v * s),
            |s, _, _| {
                if opaque {
                    s.fill(col)
                } else {
                    blend_row(s, col);
                }
            },
            |d, _, _, cov| *d = over(*d, mul255(col, cov)),
        );
    }

    /// Paints everything of `outer` that lies outside the rounded rect `inner`: the strips around
    /// it and the inverse corners, whose anti-aliasing is the exact complement of
    /// `fill_rounded_rect4` with the same rect and radii (top-left, top-right, bottom-right,
    /// bottom-left; 0 leaves a corner square). Nothing inside `inner` is touched.
    pub fn fill_outside_rounded(&mut self, outer: Rect, inner: Rect, radii: [f32; 4], c: Color) {
        if c.alpha() == 0 {
            return;
        }
        let (o, i) = (self.phys(outer), self.phys(inner));
        let saved = self.clip;
        self.clip = self.clip.intersect(o);
        if i.x1 <= i.x0 || i.y1 <= i.y0 {
            self.fill_rect_i(o, c);
        } else {
            self.fill_rect_i(IRect { y1: i.y0, ..o }, c);
            self.fill_rect_i(IRect { y0: i.y1, ..o }, c);
            self.fill_rect_i(IRect { x0: o.x0, x1: i.x0, ..i }, c);
            self.fill_rect_i(IRect { x0: i.x1, x1: o.x1, ..i }, c);
            let cap = ((i.x1 - i.x0).min(i.y1 - i.y0) as f32 / 2.0).min(MAX_CORNER as f32);
            // each corner's outermost pixel and the direction inwards from it
            let corners = [(i.x0, i.y0, 1, 1), (i.x1 - 1, i.y0, -1, 1), (i.x1 - 1, i.y1 - 1, -1, -1), (i.x0, i.y1 - 1, 1, -1)];
            for ((x, y, dx, dy), radius) in corners.into_iter().zip(radii) {
                let rad = (radius * self.scale).clamp(0.0, cap);
                let n = rad.ceil() as i32;
                for j in 0..n {
                    for k in 0..n {
                        let cov = (255 - corner_cov(k as f32 + 0.5, j as f32 + 0.5, rad)) as f32 / 255.0;
                        if cov > 0.0 {
                            self.blend(x + dx * k, y + dy * j, c, cov);
                        }
                    }
                }
            }
        }
        self.clip = saved;
    }

    /// Vertical linear gradient from `top` to `bottom`.
    pub fn fill_gradient_v(&mut self, r: Rect, top: Color, bottom: Color) {
        let p = self.phys(r);
        let h = (p.y1 - p.y0).max(1);
        let vis = p.intersect(self.clip);
        if vis.x1 <= vis.x0 {
            return;
        }
        for y in vis.y0..vis.y1 {
            let t = (y - p.y0) as f32 / (h - 1).max(1) as f32;
            let c = top.lerp(bottom, t);
            let row = &mut self.buf[y as usize * self.w + vis.x0 as usize..y as usize * self.w + vis.x1 as usize];
            if c.is_opaque() {
                row.fill(c.0);
            } else {
                blend_row(row, c.0);
            }
        }
    }

    // ---- strokes --------------------------------------------------------------------------

    pub fn hline(&mut self, x0: f32, x1: f32, y: f32, c: Color) {
        let lw = self.line_px();
        let mut p = self.phys(Rect::new(x0, y, x1 - x0, 0.0));
        p.y1 = p.y0 + lw;
        self.fill_rect_i(p, c);
    }

    pub fn vline(&mut self, x: f32, y0: f32, y1: f32, c: Color) {
        let lw = self.line_px();
        let mut p = self.phys(Rect::new(x, y0, 0.0, y1 - y0));
        p.x1 = p.x0 + lw;
        self.fill_rect_i(p, c);
    }

    /// 1 px (logical) border drawn inside `r`.
    pub fn stroke_rect(&mut self, r: Rect, c: Color) {
        let lw = self.line_px();
        let p = self.phys(r);
        self.fill_rect_i(IRect { x0: p.x0, y0: p.y0, x1: p.x1, y1: p.y0 + lw }, c);
        self.fill_rect_i(IRect { x0: p.x0, y0: p.y1 - lw, x1: p.x1, y1: p.y1 }, c);
        self.fill_rect_i(IRect { x0: p.x0, y0: p.y0 + lw, x1: p.x0 + lw, y1: p.y1 - lw }, c);
        self.fill_rect_i(IRect { x0: p.x1 - lw, y0: p.y0 + lw, x1: p.x1, y1: p.y1 - lw }, c);
    }

    /// 1 px (logical) anti-aliased rounded border drawn inside `r`.
    pub fn stroke_rounded_rect(&mut self, r: Rect, radius: f32, c: Color) {
        let bw = self.line_px() as f32;
        self.stroke_rrect(r, radius, bw, c);
    }

    /// Anti-aliased rounded border `width` logical px wide, drawn inside `r`.
    pub fn stroke_rounded_rect_w(&mut self, r: Rect, radius: f32, width: f32, c: Color) {
        let bw = (width * self.scale).round().max(1.0);
        self.stroke_rrect(r, radius, bw, c);
    }

    fn stroke_rrect(&mut self, r: Rect, radius: f32, bw: f32, c: Color) {
        let p = self.phys(r);
        let (w, h) = ((p.x1 - p.x0) as f32, (p.y1 - p.y0) as f32);
        if w < 1.0 || h < 1.0 {
            return;
        }
        let rad = (radius * self.scale).min(w / 2.0).min(h / 2.0).max(0.0);
        // Outside the corner squares the stroke is an integer-width strip.
        // Paint those spans once and reserve distance calculations for corners.
        let band = rad.max(bw).ceil() as i32;
        let vis = p.intersect(self.clip);
        let split = 2 * band <= p.x1 - p.x0 && 2 * band <= p.y1 - p.y0;
        if split {
            let b = bw as i32;
            let (x0, x1) = (p.x0 + band, p.x1 - band);
            let (y0, y1) = (p.y0 + band, p.y1 - band);
            self.fill_rect_i(IRect { x0, x1, y0: p.y0, y1: p.y0 + b }, c);
            self.fill_rect_i(IRect { x0, x1, y0: p.y1 - b, y1: p.y1 }, c);
            self.fill_rect_i(IRect { y0, y1, x0: p.x0, x1: p.x0 + b }, c);
            self.fill_rect_i(IRect { y0, y1, x0: p.x1 - b, x1: p.x1 }, c);
        }
        for y in vis.y0..vis.y1 {
            let ly = y - p.y0;
            if split && ly >= band && y < p.y1 - band {
                continue;
            }
            let mut x = vis.x0;
            while x < vis.x1 {
                let lx = x - p.x0;
                if split && lx >= band && x < p.x1 - band {
                    x = p.x1 - band;
                    continue;
                }
                let px = lx as f32 + 0.5 - w / 2.0;
                let py = ly as f32 + 0.5 - h / 2.0;
                let qx = px.abs() - (w / 2.0 - rad);
                let qy = py.abs() - (h / 2.0 - rad);
                let d = (qx.max(0.0).powi(2) + qy.max(0.0).powi(2)).sqrt() + qx.max(qy).min(0.0) - rad;
                let outer = (0.5 - d).clamp(0.0, 1.0);
                let inner = (0.5 - (d + bw)).clamp(0.0, 1.0);
                let cov = ((outer - inner).clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
                if cov > 0 {
                    let d = &mut self.buf[y as usize * self.w + x as usize];
                    *d = over(*d, mul255(c.0, cov));
                }
                x += 1;
            }
        }
    }

    // ---- polygons and waves ---------------------------------------------------------------

    #[inline]
    fn blend(&mut self, x: i32, y: i32, c: Color, cov: f32) {
        if x < self.clip.x0 || x >= self.clip.x1 || y < self.clip.y0 || y >= self.clip.y1 {
            return;
        }
        let a = (cov.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        if a > 0 {
            let d = &mut self.buf[y as usize * self.w + x as usize];
            *d = over(*d, mul255(c.0, a));
        }
    }

    /// Fills a simple polygon (logical px, any winding) with 4 vertical samples per pixel row and
    /// exact horizontal coverage.
    pub fn fill_polygon(&mut self, pts: &[(f32, f32)], c: Color) {
        const SUB: usize = 4;
        let n = pts.len();
        if n < 3 || c.alpha() == 0 {
            return;
        }
        let s = self.scale;
        let (mut ymin, mut ymax, mut xmin, mut xmax) = (f32::MAX, f32::MIN, f32::MAX, f32::MIN);
        for &(x, y) in pts {
            ymin = ymin.min(y);
            ymax = ymax.max(y);
            xmin = xmin.min(x);
            xmax = xmax.max(x);
        }
        let y0 = ((ymin * s).floor() as i32).max(self.clip.y0);
        let y1 = ((ymax * s).ceil() as i32).min(self.clip.y1);
        let x0 = ((xmin * s).floor() as i32).max(self.clip.x0);
        let x1 = ((xmax * s).ceil() as i32).min(self.clip.x1);
        if x1 <= x0 || y1 <= y0 {
            return;
        }
        let mut cov = vec![0f32; (x1 - x0) as usize];
        let mut xs: Vec<f32> = Vec::with_capacity(8);
        for y in y0..y1 {
            cov.fill(0.0);
            for sy in 0..SUB {
                let yy = (y as f32 + (sy as f32 + 0.5) / SUB as f32) / s;
                xs.clear();
                for i in 0..n {
                    let (ax, ay) = pts[i];
                    let (bx, by) = pts[(i + 1) % n];
                    if (ay <= yy && by > yy) || (by <= yy && ay > yy) {
                        xs.push(ax + (yy - ay) / (by - ay) * (bx - ax));
                    }
                }
                xs.sort_by(|a, b| a.total_cmp(b));
                for pair in xs.chunks_exact(2) {
                    let (a, b) = (pair[0] * s, pair[1] * s);
                    let ia = (a.floor() as i32).max(x0);
                    let ib = (b.ceil() as i32).min(x1);
                    for px in ia..ib {
                        let l = a.max(px as f32);
                        let r = b.min(px as f32 + 1.0);
                        if r > l {
                            cov[(px - x0) as usize] += (r - l) / SUB as f32;
                        }
                    }
                }
            }
            for (i, &k) in cov.iter().enumerate() {
                if k > 0.0 {
                    self.blend(x0 + i as i32, y, c, k);
                }
            }
        }
    }

    /// A ring segment of `thickness` around `(cx, cy)`: outer radius `r_out`, angles in radians
    /// from the +x axis, increasing clockwise on screen. `round` adds round caps.
    #[allow(clippy::too_many_arguments)]
    pub fn fill_arc(&mut self, cx: f32, cy: f32, r_out: f32, thickness: f32, a0: f32, a1: f32, round: bool, c: Color) {
        let (a0, a1) = if a1 < a0 { (a1, a0) } else { (a0, a1) };
        let r_in = (r_out - thickness).max(0.0);
        let steps = (((a1 - a0) * r_out / 1.5).ceil() as usize).clamp(2, 240);
        let mut pts = Vec::with_capacity(steps * 2 + 2);
        for i in 0..=steps {
            let a = a0 + (a1 - a0) * i as f32 / steps as f32;
            pts.push((cx + r_out * a.cos(), cy + r_out * a.sin()));
        }
        for i in (0..=steps).rev() {
            let a = a0 + (a1 - a0) * i as f32 / steps as f32;
            pts.push((cx + r_in * a.cos(), cy + r_in * a.sin()));
        }
        self.fill_polygon(&pts, c);
        if round {
            let rm = (r_out + r_in) / 2.0;
            for a in [a0, a1] {
                let (x, y) = (cx + rm * a.cos(), cy + rm * a.sin());
                self.fill_rounded_rect(Rect::new(x - thickness / 2.0, y - thickness / 2.0, thickness, thickness), thickness / 2.0, c);
            }
        }
    }

    /// A sine stroke from `x0` to `x1` (logical): centre line `yc`, amplitude `amp`, `wavelength`
    /// and `phase` in radians, `thickness`. Round caps. A flat line when `amp` is 0.
    #[allow(clippy::too_many_arguments)]
    pub fn stroke_wave(&mut self, x0: f32, x1: f32, yc: f32, amp: f32, wavelength: f32, phase: f32, thickness: f32, c: Color) {
        if x1 <= x0 || c.alpha() == 0 {
            return;
        }
        let s = self.scale;
        let y_at = |x: f32| yc + amp * (std::f32::consts::TAU * x / wavelength + phase).sin();
        let half = thickness * s / 2.0;
        let (px0, px1) = (((x0 + thickness / 2.0) * s).floor() as i32, ((x1 - thickness / 2.0) * s).ceil() as i32);
        for px in px0..px1 {
            let x = (px as f32 + 0.5) / s;
            let y = y_at(x) * s;
            let (top, bot) = (y - half, y + half);
            for py in (top.floor() as i32)..(bot.ceil() as i32) {
                let cov = bot.min(py as f32 + 1.0) - top.max(py as f32);
                self.blend(px, py, c, cov);
            }
        }
        for x in [x0 + thickness / 2.0, x1 - thickness / 2.0] {
            let y = y_at(x);
            self.fill_rounded_rect(Rect::new(x - thickness / 2.0, y - thickness / 2.0, thickness, thickness), thickness / 2.0, c);
        }
    }

    // ---- images and masks -----------------------------------------------------------------

    /// Draws `img` at its native size with its top-left at `dst`'s top-left, clipped to `dst`.
    /// `radius` rounds the image's corners (logical px), `opacity` is 0..=1.
    pub fn draw_image(&mut self, img: &Image, dst: Rect, radius: f32, opacity: f32, grayscale: bool) {
        self.draw_image_toned(img, dst, radius, opacity, if grayscale { 1.0 } else { 0.0 });
    }

    /// `draw_image` with the colour taken out by `grey` (0 = as is, 1 = fully grayscale).
    pub fn draw_image_toned(&mut self, img: &Image, dst: Rect, radius: f32, opacity: f32, grey: f32) {
        let d = self.phys(dst);
        let p = IRect { x0: d.x0, y0: d.y0, x1: d.x0 + img.w as i32, y1: d.y0 + img.h as i32 };
        self.push_clip_i(d);
        self.image_rows(img, p, (p.x0, p.y0), [radius; 4], opacity, grey);
        self.pop_clip();
    }

    /// Fills the rounded rect `dst` with `img` cropped to it: centred, at its native size, so
    /// decode the image to cover `dst` (`decode_jpeg_cover`). Radii are top-left, top-right,
    /// bottom-right, bottom-left (logical px). Where the image is smaller than `dst` nothing is
    /// drawn.
    pub fn draw_image_cropped(&mut self, img: &Image, dst: Rect, radii: [f32; 4], opacity: f32) {
        let d = self.phys(dst);
        let (iw, ih) = (img.w as i32, img.h as i32);
        let x = d.x0 + (d.x1 - d.x0 - iw).div_euclid(2);
        let y = d.y0 + (d.y1 - d.y0 - ih).div_euclid(2);
        self.push_clip_i(IRect { x0: x, y0: y, x1: x + iw, y1: y + ih });
        self.image_rows(img, d, (x, y), radii, opacity, 0.0);
        self.pop_clip();
    }

    /// Paints the pixels of `img`, placed with its top-left at `origin`, inside the rounded
    /// `shape`. The clip must lie within the image.
    fn image_rows(&mut self, img: &Image, shape: IRect, origin: (i32, i32), radii: [f32; 4], opacity: f32, grey: f32) {
        let gt = (grey.clamp(0.0, 1.0) * 256.0 + 0.5) as u32;
        let tone = |v: u32| match gt {
            0 => v,
            256.. => gray(v),
            t => mix(v, gray(v), t),
        };
        let grayscale = gt > 0;
        let op = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        let plain = img.opaque && op == 255 && !grayscale;
        let iwu = img.w as isize;
        let px: &[u32] = &img.px;
        // the image pixel under row `ly`, column `lx` of the shape
        let base = (shape.y0 - origin.1) as isize * iwu + (shape.x0 - origin.0) as isize;
        let at = move |ly: usize, lx: usize| (base + ly as isize * iwu + lx as isize) as usize;
        let s = self.scale;
        self.rrect_rows(
            shape,
            radii.map(|v| v * s),
            |s, ly, lx0| {
                let o = at(ly, lx0);
                if plain {
                    s.copy_from_slice(&px[o..o + s.len()]);
                } else if img.opaque {
                    // The entire span has the same alpha, including toned posters.
                    let src = &px[o..o + s.len()];
                    for (d, &v) in s.iter_mut().zip(src) {
                        *d = mul255(tone(v), op).wrapping_add(mul255(*d, 255 - op));
                    }
                } else {
                    for (i, d) in s.iter_mut().enumerate() {
                        let mut v = px[o + i];
                        if grayscale {
                            v = tone(v);
                        }
                        if op < 255 {
                            v = mul255(v, op);
                        }
                        *d = over(*d, v);
                    }
                }
            },
            |d, ly, lx, cov| {
                let mut v = px[at(ly, lx)];
                if grayscale {
                    v = tone(v);
                }
                *d = over(*d, mul255(v, cov * op / 255));
            },
        );
    }

    /// Draws an A8 mask (icon) centred in `dst`, tinted with `c`.
    pub fn draw_mask(&mut self, m: &Mask, dst: Rect, c: Color) {
        let d = self.phys(dst);
        let x = d.x0 + ((d.x1 - d.x0) - m.w as i32).div_euclid(2);
        let y = d.y0 + ((d.y1 - d.y0) - m.h as i32).div_euclid(2);
        self.blit_a8(x, y, m.w as usize, m.h as usize, m.data, c);
    }

    /// Like `draw_mask`, mirrored left to right.
    pub fn draw_mask_flipped(&mut self, m: &Mask, dst: Rect, c: Color) {
        let flipped: Vec<u8> = m.data.chunks(m.w as usize).flat_map(|row| row.iter().rev().copied()).collect();
        let d = self.phys(dst);
        let x = d.x0 + ((d.x1 - d.x0) - m.w as i32).div_euclid(2);
        let y = d.y0 + ((d.y1 - d.y0) - m.h as i32).div_euclid(2);
        self.blit_a8(x, y, m.w as usize, m.h as usize, &flipped, c);
    }

    /// Blends an A8 coverage bitmap at physical position (x, y).
    pub(crate) fn blit_a8(&mut self, x: i32, y: i32, w: usize, h: usize, data: &[u8], c: Color) {
        let vis = IRect { x0: x, y0: y, x1: x + w as i32, y1: y + h as i32 }.intersect(self.clip);
        if vis.x1 <= vis.x0 || vis.y1 <= vis.y0 {
            return;
        }
        let opaque = c.is_opaque();
        for yy in vis.y0..vis.y1 {
            let src = &data[(yy - y) as usize * w..][..w];
            let dst = &mut self.buf[yy as usize * self.w..][..self.w];
            for xx in vis.x0..vis.x1 {
                let a = src[(xx - x) as usize] as u32;
                if a == 0 {
                    continue;
                }
                let d = &mut dst[xx as usize];
                if a == 255 && opaque {
                    *d = c.0;
                } else {
                    *d = over(*d, mul255(c.0, a));
                }
            }
        }
    }

    // ---- rounded row walker ---------------------------------------------------------------

    /// Walks the rows of `r` (physical), clipped. `mid` gets the fully covered span of a row
    /// (slice, row within `r`, first column within `r`); `edge` gets each partially covered
    /// corner pixel (pixel, row, column, coverage 1..=255).
    fn rrect_rows(
        &mut self,
        r: IRect,
        radii: [f32; 4],
        mut mid: impl FnMut(&mut [u32], usize, usize),
        mut edge: impl FnMut(&mut u32, usize, usize, u32),
    ) {
        let w = (r.x1 - r.x0).max(0);
        let h = (r.y1 - r.y0).max(0);
        if w == 0 || h == 0 {
            return;
        }
        let cap = (w.min(h) as f32 / 2.0).min(MAX_CORNER as f32);
        let rad = radii.map(|v| v.clamp(0.0, cap));
        let vis = r.intersect(self.clip);
        for y in vis.y0..vis.y1 {
            let ly = y - r.y0;
            let (rl, top_l) = if (ly as f32) < rad[0] {
                (rad[0], true)
            } else if (h - ly) as f32 <= rad[3] {
                (rad[3], false)
            } else {
                (0.0, true)
            };
            let (rr, top_r) = if (ly as f32) < rad[1] {
                (rad[1], true)
            } else if (h - ly) as f32 <= rad[2] {
                (rad[2], false)
            } else {
                (0.0, true)
            };
            let cl = rl.ceil() as i32;
            let cr = rr.ceil() as i32;
            let v_l = if top_l { ly as f32 + 0.5 } else { (h - ly) as f32 - 0.5 };
            let v_r = if top_r { ly as f32 + 0.5 } else { (h - ly) as f32 - 0.5 };
            let row_off = y as usize * self.w;
            // left corner
            for lx in 0..cl {
                let x = r.x0 + lx;
                if x < vis.x0 || x >= vis.x1 {
                    continue;
                }
                let cov = corner_cov(lx as f32 + 0.5, v_l, rl);
                if cov > 0 {
                    edge(&mut self.buf[row_off + x as usize], ly as usize, lx as usize, cov);
                }
            }
            // right corner
            for k in 0..cr {
                let lx = w - 1 - k;
                let x = r.x0 + lx;
                if x < vis.x0 || x >= vis.x1 {
                    continue;
                }
                let cov = corner_cov(k as f32 + 0.5, v_r, rr);
                if cov > 0 {
                    edge(&mut self.buf[row_off + x as usize], ly as usize, lx as usize, cov);
                }
            }
            // middle
            let xa = (r.x0 + cl).max(vis.x0);
            let xb = (r.x1 - cr).min(vis.x1);
            if xb > xa {
                mid(&mut self.buf[row_off + xa as usize..row_off + xb as usize], ly as usize, (xa - r.x0) as usize);
            }
        }
    }
}

/// Coverage 0..=255 of a pixel at distance (u, v) from a rounded corner's outer edges.
#[inline]
fn corner_cov(u: f32, v: f32, r: f32) -> u32 {
    if r <= 0.0 || u >= r || v >= r {
        return 255;
    }
    let d = ((r - u) * (r - u) + (r - v) * (r - v)).sqrt();
    ((r - d + 0.5).clamp(0.0, 1.0) * 255.0 + 0.5) as u32
}

/// Area-average, cover-crop resize of `src` to `w` x `h` (one-off, load time).
pub fn resize_cover(src: &Image, w: u32, h: u32) -> Image {
    let mut rgb = Vec::with_capacity(src.px.len() * 3);
    for p in src.px.iter() {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    crate::image::resize_cover_rgb(&rgb, src.w, src.h, w, h)
}

#[cfg(test)]
mod tests {
    use super::*;

    const W: usize = 80;

    fn paint(scale: f32, f: impl FnOnce(&mut Painter)) -> Vec<u32> {
        let mut buf = vec![0u32; W * W];
        f(&mut Painter::new(&mut buf, W, W, scale));
        buf
    }

    #[test]
    fn filling_outside_a_rounded_rect_is_the_complement_of_filling_it() {
        let white = Color::rgb(0xFFFFFF);
        for scale in [1.0, 1.25, 1.5, 2.0] {
            let (outer, inner) = (Rect::new(2.0, 3.0, 36.0, 34.0), Rect::new(6.0, 8.0, 27.0, 25.0));
            let radii = [9.0, 12.0, 0.0, 4.0];
            let out = paint(scale, |p| p.fill_outside_rounded(outer, inner, radii, white));
            let ins = paint(scale, |p| p.fill_rounded_rect4(inner, radii, white));
            let whole = paint(scale, |p| p.fill_rect(outer, white));
            for (i, ((o, n), w)) in out.iter().zip(&ins).zip(&whole).enumerate() {
                assert_eq!((o >> 24) + (n >> 24), w >> 24, "scale {scale}, pixel {},{}", i % W, i / W);
            }
        }
    }

    #[test]
    fn filling_outside_keeps_to_the_clip() {
        let buf = paint(1.0, |p| {
            p.push_clip(Rect::new(0.0, 0.0, 20.0, 80.0));
            p.fill_outside_rounded(Rect::new(0.0, 0.0, 80.0, 80.0), Rect::new(10.0, 10.0, 60.0, 60.0), [12.0; 4], Color::rgb(0xFF0000));
        });
        assert!(buf.iter().enumerate().all(|(i, &v)| i % W < 20 || v == 0));
        assert_ne!(buf[10 * W + 10], 0, "the inverse corner");
        assert_eq!(buf[40 * W + 15], 0, "inside");
    }

    #[test]
    fn a_cropped_image_is_centred_and_rounded_per_corner() {
        // 40 x 20 pixels, each holding its own position
        let px: Vec<u32> = (0..800).map(|i| 0xFF00_0000 | (i / 40) << 8 | (i % 40)).collect();
        let img = Image { w: 40, h: 20, px: px.into(), opaque: true };
        let buf = paint(1.0, |p| p.draw_image_cropped(&img, Rect::new(10.0, 10.0, 30.0, 16.0), [0.0, 0.0, 8.0, 8.0], 1.0));
        let at = |x: usize, y: usize| buf[y * W + x];
        // 5 columns and 2 rows are cropped off each side
        assert_eq!(at(10, 10), 0xFF00_0000 | 2 << 8 | 5);
        assert_eq!(at(39, 10), 0xFF00_0000 | 2 << 8 | 34);
        assert_eq!((at(10, 25), at(39, 25)), (0, 0), "bottom corners are round");
        assert_eq!((at(9, 15), at(40, 15), at(20, 9), at(20, 26)), (0, 0, 0, 0));
        // smaller than the slot: centred, the rest untouched
        let buf = paint(1.0, |p| p.draw_image_cropped(&img, Rect::new(0.0, 0.0, 60.0, 30.0), [4.0; 4], 1.0));
        assert_eq!((buf[5 * W + 9], buf[5 * W + 10]), (0, 0xFF00_0000));
    }
}
