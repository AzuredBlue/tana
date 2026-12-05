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
                for d in row {
                    *d = over(*d, c.0);
                }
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
        self.rrect_rows(
            p,
            radii,
            |s, _, _| {
                if opaque {
                    s.fill(col)
                } else {
                    for d in s {
                        *d = over(*d, col);
                    }
                }
            },
            |d, _, _, cov| *d = over(*d, mul255(col, cov)),
        );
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
                for d in row {
                    *d = over(*d, c.0);
                }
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
        let p = self.phys(r);
        let bw = self.line_px() as f32;
        let (w, h) = ((p.x1 - p.x0) as f32, (p.y1 - p.y0) as f32);
        if w < 1.0 || h < 1.0 {
            return;
        }
        let rad = (radius * self.scale).min(w / 2.0).min(h / 2.0).max(0.0);
        let band = (rad + bw).ceil() as i32 + 1;
        let vis = p.intersect(self.clip);
        for y in vis.y0..vis.y1 {
            let ly = y - p.y0;
            let edge_row = ly < band || (p.y1 - p.y0) - ly <= band;
            let mut x = vis.x0;
            while x < vis.x1 {
                let lx = x - p.x0;
                // skip the empty interior of middle rows
                if !edge_row && lx >= bw as i32 + 1 && lx < (p.x1 - p.x0) - bw as i32 - 1 {
                    x = (p.x1 - bw as i32 - 1).max(x + 1);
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

    // ---- images and masks -----------------------------------------------------------------

    /// Draws `img` at its native size with its top-left at `dst`'s top-left, clipped to `dst`.
    /// `radius` rounds the image's corners (logical px), `opacity` is 0..=1.
    pub fn draw_image(&mut self, img: &Image, dst: Rect, radius: f32, opacity: f32, grayscale: bool) {
        let d = self.phys(dst);
        let (iw, ih) = (img.w as i32, img.h as i32);
        let p = IRect { x0: d.x0, y0: d.y0, x1: d.x0 + iw, y1: d.y0 + ih };
        self.push_clip_i(d);
        let op = (opacity.clamp(0.0, 1.0) * 255.0 + 0.5) as u32;
        let plain = img.opaque && op == 255 && !grayscale;
        let iwu = iw as usize;
        let px = &img.px;
        let rad = radius * self.scale;
        self.rrect_rows(
            p,
            [rad; 4],
            |s, ly, lx0| {
                let o = ly * iwu + lx0;
                if plain {
                    s.copy_from_slice(&px[o..o + s.len()]);
                } else {
                    for (i, d) in s.iter_mut().enumerate() {
                        let mut v = px[o + i];
                        if grayscale {
                            v = gray(v);
                        }
                        if op < 255 {
                            v = mul255(v, op);
                        }
                        *d = over(*d, v);
                    }
                }
            },
            |d, ly, lx, cov| {
                let mut v = px[ly * iwu + lx];
                if grayscale {
                    v = gray(v);
                }
                *d = over(*d, mul255(v, cov * op / 255));
            },
        );
        self.pop_clip();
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
    for p in &src.px {
        rgb.extend_from_slice(&[(p >> 16) as u8, (p >> 8) as u8, *p as u8]);
    }
    crate::image::resize_cover_rgb(&rgb, src.w, src.h, w, h)
}
