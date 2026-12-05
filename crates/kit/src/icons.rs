//! Icons rasterised at build time (see build.rs) into A8 masks.

static BIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icons.bin"));

include!(concat!(env!("OUT_DIR"), "/icons_gen.rs"));

#[derive(Clone, Copy)]
pub struct Mask {
    pub w: u32,
    pub h: u32,
    pub data: &'static [u8],
}

const SIZES: [u32; 5] = [16, 20, 24, 32, 40];

/// The icon at the nearest of 16, 20, 24, 32, 40 logical px, for scale 1 (below 1.5) or 2.
pub fn icon(icon: Icon, size: u32, scale: f32) -> Mask {
    let si = SIZES.iter().enumerate().min_by_key(|(_, s)| s.abs_diff(size)).map(|(i, _)| i).unwrap_or(1);
    let sc = if scale < 1.5 { 0 } else { 1 };
    let (off, px) = TABLE[icon as usize][si * 2 + sc];
    Mask { w: px, h: px, data: &BIN[off as usize..(off + px * px) as usize] }
}
