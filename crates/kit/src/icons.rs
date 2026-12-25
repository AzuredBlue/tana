//! Icons rasterised at build time (see build.rs) into A8 masks.

use std::borrow::Cow;

static BIN: &[u8] = include_bytes!(concat!(env!("OUT_DIR"), "/icons.bin"));

include!(concat!(env!("OUT_DIR"), "/icons_gen.rs"));

pub struct Mask {
    pub w: u32,
    pub h: u32,
    pub data: Cow<'static, [u8]>,
}

const SIZES: [u32; 3] = [16, 20, 24];

/// The icon at the nearest of 16, 20, 24 logical px. At scales 1 and 2 it is a built mask; at any
/// other the largest one is resampled.
pub fn icon(icon: Icon, size: u32, scale: f32) -> Mask {
    let si = SIZES.iter().enumerate().min_by_key(|(_, s)| s.abs_diff(size)).map(|(i, _)| i).unwrap_or(1);
    let px = (SIZES[si] as f32 * scale).round().max(1.0) as u32;
    let built = |(off, side): (u32, u32)| &BIN[off as usize..(off + side * side) as usize];
    let masks = &TABLE[icon as usize];
    let data = match masks[si * 2..si * 2 + 2].iter().find(|m| m.1 == px) {
        Some(&m) => Cow::Borrowed(built(m)),
        None => {
            let largest = masks[masks.len() - 1];
            Cow::Owned(resample(built(largest), largest.1 as usize, px as usize))
        }
    };
    Mask { w: px, h: px, data }
}

/// Scales a square A8 mask from `from` to `to` px a side: every pixel is the average of the area
/// it covers.
fn resample(src: &[u8], from: usize, to: usize) -> Vec<u8> {
    let step = from as f32 / to as f32;
    // the source pixels under pixel `i`, with how much of each it covers
    let spans: Vec<Vec<(usize, f32)>> = (0..to)
        .map(|i| {
            let (a, b) = (i as f32 * step, ((i + 1) as f32 * step).min(from as f32));
            (a as usize..(b.ceil() as usize)).map(|s| (s, (b.min((s + 1) as f32) - a.max(s as f32)) / step)).collect()
        })
        .collect();
    let mut out = Vec::with_capacity(to * to);
    for ys in &spans {
        for xs in &spans {
            let v: f32 = ys.iter().map(|&(y, wy)| wy * xs.iter().map(|&(x, wx)| wx * f32::from(src[y * from + x])).sum::<f32>()).sum();
            out.push(v.round() as u8);
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn icons_have_the_size_the_scale_asks_for() {
        for (scale, sides) in [(1.0, [16, 20, 24]), (1.25, [20, 25, 30]), (1.5, [24, 30, 36]), (1.75, [28, 35, 42]), (2.0, [32, 40, 48]), (3.0, [48, 60, 72])] {
            for (size, side) in SIZES.into_iter().zip(sides) {
                let m = icon(Icon::Check, size, scale);
                assert_eq!((m.w, m.h, m.data.len()), (side, side, (side * side) as usize), "{size} px at {scale}");
                assert!(m.data.iter().any(|&a| a > 200));
            }
        }
    }

    #[test]
    fn resampling_keeps_the_coverage() {
        assert_eq!(resample(&[255; 48 * 48], 48, 30), vec![255; 30 * 30]);
        // the left half stays the left half
        let half: Vec<u8> = (0..48 * 48).map(|i| if i % 48 < 24 { 255 } else { 0 }).collect();
        let out = resample(&half, 48, 36);
        assert!(out.iter().enumerate().all(|(i, &v)| v == if i % 36 < 18 { 255 } else { 0 }));
    }
}
