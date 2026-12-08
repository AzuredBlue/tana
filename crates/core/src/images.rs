//! Poster and banner downloads, resized once into the cache folders.
//!
//! Images come from AniList's CDN, not the API, so they do not go through the governor.

use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result, bail};
use zune_core::bytestream::ZCursor;
use zune_core::colorspace::ColorSpace;
use zune_core::options::DecoderOptions;

use crate::model::Media;

/// Default poster width in device pixels: 2x a 180 px card. The app sets the real value (the card
/// width times the display scale) with `engine::spawn`, `Config::poster_width` or
/// `Command::SetPosterWidth`; the cached files are exactly that wide, so the UI decodes each
/// poster at display size with no resize. A decoded poster costs `width * height * 4` bytes.
pub const POSTER_WIDTH: u32 = 360;
/// Smallest width a poster is kept at.
pub const MIN_POSTER_WIDTH: u32 = 90;
/// Largest width a poster is kept at (AniList's extra-large cover is 460 px wide).
pub const MAX_POSTER_WIDTH: u32 = 460;
/// AniList's extra-large covers are 460 px wide: more than that is never available.
const POSTER_SOURCE_WIDTH: u32 = 440;
pub const BANNER_MAX_WIDTH: u32 = 1600;

/// Up to this poster width (scale 1.1) AniList's `large` cover (230 px) is sharp enough; above
/// it the extra-large one (460 px) is fetched.
const LARGE_COVER_MAX_WIDTH: u32 = 264;

/// The cover to download for a poster `width` pixels wide.
pub fn poster_source(media: &Media, width: u32) -> Option<&str> {
    let (large, extra) = (media.cover_large.as_deref(), media.cover_url.as_deref());
    if width <= LARGE_COVER_MAX_WIDTH { large.or(extra) } else { extra.or(large) }
}

/// Poster width in device pixels for a card `card_px` wide on a display with this scale factor
/// (180 px at 2.0 gives the default 360).
pub fn poster_width_for_card(card_px: f32, scale: f32) -> u32 {
    ((card_px * scale.clamp(1.0, 4.0)).round() as u32).clamp(MIN_POSTER_WIDTH, MAX_POSTER_WIDTH)
}

/// Clamps a requested width to what makes sense to keep.
pub fn clamp_poster_width(width: u32) -> u32 {
    width.clamp(MIN_POSTER_WIDTH, MAX_POSTER_WIDTH)
}

/// Width and height of a JPEG file, read from its header only (a few bytes, no decoding).
pub fn jpeg_dimensions(path: &Path) -> Option<(u32, u32)> {
    let mut file = std::fs::File::open(path).ok()?;
    let mut head = [0u8; 2];
    file.read_exact(&mut head).ok()?;
    if head != [0xFF, 0xD8] {
        return None;
    }
    loop {
        // Skip to the next marker (0xFF followed by a non-zero, non-0xFF byte).
        let mut b = [0u8; 1];
        loop {
            file.read_exact(&mut b).ok()?;
            if b[0] == 0xFF {
                break;
            }
        }
        let mut marker = 0xFF;
        while marker == 0xFF {
            file.read_exact(&mut b).ok()?;
            marker = b[0];
        }
        match marker {
            0x00 | 0x01 | 0xD0..=0xD8 => continue,
            0xD9 | 0xDA => return None,
            _ => {}
        }
        let mut len = [0u8; 2];
        file.read_exact(&mut len).ok()?;
        let len = u64::from(u16::from_be_bytes(len));
        if len < 2 {
            return None;
        }
        let is_sof = matches!(marker, 0xC0..=0xCF) && !matches!(marker, 0xC4 | 0xC8 | 0xCC);
        if is_sof {
            let mut sof = [0u8; 5];
            file.read_exact(&mut sof).ok()?;
            let h = u32::from(u16::from_be_bytes([sof[1], sof[2]]));
            let w = u32::from(u16::from_be_bytes([sof[3], sof[4]]));
            return Some((w, h)).filter(|&(w, h)| w > 0 && h > 0);
        }
        file.seek(SeekFrom::Current(len as i64 - 2)).ok()?;
    }
}

/// How a cached poster file compares with the width wanted now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PosterFit {
    Fine,
    /// Not 2:3 (an older cache, or a cover with another shape): centre-crop it in place. Cards
    /// draw posters in a 2:3 frame with rounded corners, which only show when the image fills
    /// the frame exactly.
    Reshape,
    /// More than 25% wider than wanted: shrink it in place.
    TooBig,
    /// Narrower than 75% of what the screen shows, and AniList has more: download it again.
    TooSmall,
}

/// Reads only the JPEG header. A file that cannot be read counts as fine (it fails to show, and
/// the engine does not loop on it).
pub fn poster_fit(path: &Path, width: u32) -> PosterFit {
    let Some((w, h)) = jpeg_dimensions(path) else { return PosterFit::Fine };
    if (2 * i64::from(h) - 3 * i64::from(w)).abs() > 2 {
        PosterFit::Reshape
    } else if w * 4 > width * 5 {
        PosterFit::TooBig
    } else if w * 4 < width.min(POSTER_SOURCE_WIDTH) * 3 {
        PosterFit::TooSmall
    } else {
        PosterFit::Fine
    }
}
const JPEG_QUALITY: u8 = 88;
const MAX_IMAGE_BYTES: u64 = 20 * 1024 * 1024;

/// A small agent for CDN downloads, with tana's user agent.
pub fn image_agent() -> ureq::Agent {
    ureq::Agent::config_builder()
        .timeout_global(Some(Duration::from_secs(20)))
        .user_agent(format!("tana/{}", env!("CARGO_PKG_VERSION")))
        .max_idle_connections(0)
        .build()
        .into()
}

/// `<dir>/<id>.jpg`, downloading and resizing the cover to `width` px (never enlarged) when it is
/// not there, shrinking a cached one that is wider than needed, and downloading again one that is
/// too small for a sharper screen. `None` when the media has no cover. `agent` defaults to
/// [`image_agent`].
pub fn ensure_poster(
    agent: Option<&ureq::Agent>,
    media: &Media,
    dir: &Path,
    width: u32,
) -> Result<Option<PathBuf>> {
    let path = dir.join(format!("{}.jpg", media.id));
    if path.exists() {
        match poster_fit(&path, width) {
            PosterFit::Fine => return Ok(Some(path)),
            PosterFit::TooBig | PosterFit::Reshape => {
                let bytes = std::fs::read(&path).with_context(|| format!("reading {}", path.display()))?;
                let jpeg = poster_to_jpeg(&bytes, width, false)?;
                write_atomic(&path, &jpeg)?;
                return Ok(Some(path));
            }
            PosterFit::TooSmall if poster_source(media, width).is_none() => return Ok(Some(path)),
            PosterFit::TooSmall => {}
        }
    }
    ensure(agent, media.id, poster_source(media, width), dir, width, false, true, true)
}

/// Same for the banner, 1600 px wide at most (never enlarged).
pub fn ensure_banner(agent: Option<&ureq::Agent>, media: &Media, dir: &Path) -> Result<Option<PathBuf>> {
    ensure(agent, media.id, media.banner_url.as_deref(), dir, BANNER_MAX_WIDTH, false, false, false)
}

fn write_atomic(path: &Path, data: &[u8]) -> Result<()> {
    let tmp = path.with_extension("jpg.tmp");
    std::fs::write(&tmp, data).with_context(|| format!("writing {}", tmp.display()))?;
    crate::store::replace_file(&tmp, path).with_context(|| format!("moving {}", path.display()))?;
    Ok(())
}

#[allow(clippy::too_many_arguments)]
fn ensure(
    agent: Option<&ureq::Agent>,
    id: i32,
    url: Option<&str>,
    dir: &Path,
    width: u32,
    enlarge: bool,
    replace: bool,
    poster: bool,
) -> Result<Option<PathBuf>> {
    let path = dir.join(format!("{id}.jpg"));
    if path.exists() && !replace {
        return Ok(Some(path));
    }
    let Some(url) = url else { return Ok(None) };
    let own;
    let agent = match agent {
        Some(a) => a,
        None => {
            own = image_agent();
            &own
        }
    };
    let bytes = download(agent, url)?;
    let jpeg = if poster {
        poster_to_jpeg(&bytes, width, enlarge)
    } else {
        resize_to_jpeg(&bytes, width, enlarge)
    }
    .with_context(|| format!("image for {id}"))?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    write_atomic(&path, &jpeg)?;
    Ok(Some(path))
}

fn download(agent: &ureq::Agent, url: &str) -> Result<Vec<u8>> {
    let response = agent.get(url).call().with_context(|| format!("downloading {url}"))?;
    response
        .into_body()
        .with_config()
        .limit(MAX_IMAGE_BYTES)
        .read_to_vec()
        .with_context(|| format!("reading {url}"))
}

/// Decodes `bytes`, scales to `width` px wide keeping the aspect (only shrinking unless
/// `enlarge`), and encodes JPEG.
pub fn resize_to_jpeg(bytes: &[u8], width: u32, enlarge: bool) -> Result<Vec<u8>> {
    let img = decode(bytes)?;
    let (w, h) = (img.w, img.h);
    encode_resized(&img, (0, 0, w, h), width, enlarge)
}

/// Like [`resize_to_jpeg`], but first centre-crops to 2:3, so the file fills a poster frame
/// exactly (the height is `width * 1.5`, rounded).
pub fn poster_to_jpeg(bytes: &[u8], width: u32, enlarge: bool) -> Result<Vec<u8>> {
    let img = decode(bytes)?;
    let (w, h) = (img.w, img.h);
    // The largest 2:3 box that fits: full height when the image is wider, full width otherwise.
    let (cw, ch): (u32, u32) = if u64::from(w) * 3 > u64::from(h) * 2 {
        let cw = ((u64::from(h) * 2 / 3) as u32).max(1);
        (cw, (u64::from(cw) * 3).div_ceil(2) as u32)
    } else {
        (w, (((u64::from(w) * 3) / 2) as u32).clamp(1, h))
    };
    let (cw, ch) = (cw.min(w), ch.min(h));
    encode_resized(&img, ((w - cw) / 2, (h - ch) / 2, cw, ch), width, enlarge)
}

/// A decoded picture: 8-bit RGB, no alpha, rows packed.
struct Rgb {
    w: u32,
    h: u32,
    data: Vec<u8>,
}

/// Decodes a JPEG or PNG (what AniList's CDN serves) into RGB. Alpha is dropped.
fn decode(bytes: &[u8]) -> Result<Rgb> {
    if bytes.starts_with(&[0xFF, 0xD8]) {
        let options = DecoderOptions::default().jpeg_set_out_colorspace(ColorSpace::RGB);
        let mut decoder = zune_jpeg::JpegDecoder::new_with_options(ZCursor::new(bytes), options);
        let data = decoder.decode().map_err(|e| anyhow::anyhow!("jpeg: {e:?}"))?;
        let info = decoder.info().context("jpeg without headers")?;
        let (w, h) = (u32::from(info.width), u32::from(info.height));
        if data.len() < w as usize * h as usize * 3 {
            bail!("jpeg: short pixel data");
        }
        Ok(Rgb { w, h, data })
    } else if bytes.starts_with(&[0x89, b'P', b'N', b'G']) {
        let options = DecoderOptions::default().png_set_strip_to_8bit(true);
        let mut decoder = zune_png::PngDecoder::new_with_options(ZCursor::new(bytes), options);
        let raw = decoder.decode_raw().map_err(|e| anyhow::anyhow!("png: {e:?}"))?;
        let (w, h) = decoder.dimensions().context("png without headers")?;
        let space = decoder.colorspace().context("png without colorspace")?;
        let pixels = w * h;
        let data = match space {
            ColorSpace::RGB if raw.len() >= pixels * 3 => raw,
            ColorSpace::RGBA if raw.len() >= pixels * 4 => {
                raw.as_chunks::<4>().0.iter().flat_map(|p| [p[0], p[1], p[2]]).collect()
            }
            ColorSpace::Luma if raw.len() >= pixels => raw.iter().flat_map(|&g| [g, g, g]).collect(),
            ColorSpace::LumaA if raw.len() >= pixels * 2 => {
                raw.as_chunks::<2>().0.iter().flat_map(|p| [p[0], p[0], p[0]]).collect()
            }
            other => bail!("png: unsupported colorspace {other:?}"),
        };
        Ok(Rgb { w: w as u32, h: h as u32, data })
    } else {
        bail!("not a JPEG or PNG image")
    }
}

/// Reads the colours of a cached poster or banner file ([`crate::palette`]); `None` when the
/// file cannot be decoded or the image has no colour. The second value is whether the file was
/// read at all, so a failure can be tried again later.
pub fn file_hues(path: &Path, poster: bool) -> (bool, Option<crate::palette::Hues>) {
    let Ok(bytes) = std::fs::read(path) else { return (false, None) };
    let Ok(img) = decode(&bytes) else { return (false, None) };
    drop(bytes);
    let (w, h) = (img.w as usize, img.h as usize);
    let mut rgb = img.data;
    rgb.truncate(w * h * 3);
    let fade = if poster { crate::palette::COVER_FADE } else { crate::palette::BANNER_FADE };
    (true, crate::palette::hues_of(crate::palette::Raster { width: w, height: h, rgb }, fade))
}

/// For each of `dst` output pixels, the source pixels it covers (`first`) and their weights in
/// 16.16 fixed point, summing to 65536: exact area averaging of `src` input pixels.
fn area_weights(src: u32, dst: u32) -> Vec<(u32, Vec<u32>)> {
    let scale = f64::from(src) / f64::from(dst);
    (0..dst)
        .map(|i| {
            let (a, b) = (f64::from(i) * scale, f64::from(i + 1) * scale);
            let first = a.floor() as u32;
            let last = (b.ceil() as u32).min(src).max(first + 1);
            let mut weights: Vec<f64> = (first..last)
                .map(|p| (b.min(f64::from(p) + 1.0) - a.max(f64::from(p))).max(0.0))
                .collect();
            let total: f64 = weights.iter().sum();
            if total <= 0.0 {
                weights = vec![1.0];
            }
            let total: f64 = weights.iter().sum();
            let mut fixed: Vec<u32> = weights.iter().map(|w| (w / total * 65536.0).round() as u32).collect();
            // Make the sum exact so flat colours stay flat.
            let sum: u32 = fixed.iter().sum();
            if let Some(biggest) = fixed.iter_mut().max() {
                *biggest = (*biggest + 65536).saturating_sub(sum);
            }
            (first.min(src - 1), fixed)
        })
        .collect()
}

/// Crops `region` (x, y, w, h) out of `img`, scales it to `dst_w` px wide keeping the aspect
/// (only shrinking unless `enlarge`) by area averaging, and encodes a 4:2:0 JPEG.
fn encode_resized(img: &Rgb, region: (u32, u32, u32, u32), dst_w: u32, enlarge: bool) -> Result<Vec<u8>> {
    let (rx, ry, rw, rh) = region;
    let (rw, rh) = (rw.max(1), rh.max(1));
    let (out_w, out_h) = if rw > dst_w || (enlarge && rw < dst_w) {
        (dst_w, ((u64::from(rh) * u64::from(dst_w) + u64::from(rw) / 2) / u64::from(rw)).max(1) as u32)
    } else {
        (rw, rh)
    };
    if out_w > u32::from(u16::MAX) || out_h > u32::from(u16::MAX) {
        bail!("image too large");
    }
    let stride = img.w as usize * 3;
    let pixels: Vec<u8> = if (out_w, out_h) == (rw, rh) {
        let mut out = Vec::with_capacity(rw as usize * rh as usize * 3);
        for y in 0..rh as usize {
            let start = (ry as usize + y) * stride + rx as usize * 3;
            out.extend_from_slice(&img.data[start..start + rw as usize * 3]);
        }
        out
    } else {
        // Horizontal pass into a narrow buffer, then vertical.
        let (cols, rows) = (area_weights(rw, out_w), area_weights(rh, out_h));
        let mut narrow = vec![0u8; out_w as usize * rh as usize * 3];
        for y in 0..rh as usize {
            let row = &img.data[(ry as usize + y) * stride + rx as usize * 3..][..rw as usize * 3];
            let dst = &mut narrow[y * out_w as usize * 3..][..out_w as usize * 3];
            for (x, (first, weights)) in cols.iter().enumerate() {
                let mut acc = [32768u32; 3];
                for (k, &wt) in weights.iter().enumerate() {
                    let p = (*first as usize + k) * 3;
                    for c in 0..3 {
                        acc[c] += u32::from(row[p + c]) * wt;
                    }
                }
                for c in 0..3 {
                    dst[x * 3 + c] = (acc[c] >> 16).min(255) as u8;
                }
            }
        }
        let row_len = out_w as usize * 3;
        let mut out = vec![0u8; row_len * out_h as usize];
        for (y, (first, weights)) in rows.iter().enumerate() {
            let dst = &mut out[y * row_len..][..row_len];
            let mut acc = vec![32768u32; row_len];
            for (k, &wt) in weights.iter().enumerate() {
                let src = &narrow[(*first as usize + k) * row_len..][..row_len];
                for (a, &s) in acc.iter_mut().zip(src) {
                    *a += u32::from(s) * wt;
                }
            }
            for (d, a) in dst.iter_mut().zip(&acc) {
                *d = (a >> 16).min(255) as u8;
            }
        }
        out
    };
    let mut out = Vec::with_capacity(pixels.len() / 8);
    let mut encoder = jpeg_encoder::Encoder::new(&mut out, JPEG_QUALITY);
    encoder.set_sampling_factor(jpeg_encoder::SamplingFactor::F_2_2);
    encoder
        .encode(&pixels, out_w as u16, out_h as u16, jpeg_encoder::ColorType::Rgb)
        .map_err(|e| anyhow::anyhow!("jpeg encode: {e}"))?;
    Ok(out)
}

/// The AniList id in a cache file name of the form `<digits>.jpg`; `None` for anything else.
fn cached_image_id(name: &str) -> Option<i32> {
    let stem = name.strip_suffix(".jpg")?;
    if stem.is_empty() || !stem.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    stem.parse().ok()
}

/// Whether cached images may be swept: only when every library folder was readable and the
/// shelf is real and non-empty, so a missing drive never empties the cache.
pub fn sweep_allowed(missing_dirs: usize, scanned_folders: usize, kept: usize) -> bool {
    missing_dirs == 0 && scanned_folders > 0 && kept > 0
}

/// Deletes the `<id>.jpg` files in `dirs` whose id is not in `keep`; other files stay.
/// Returns how many were removed.
pub fn sweep_images(dirs: &[&Path], keep: &std::collections::HashSet<i32>) -> usize {
    let mut removed = 0;
    for dir in dirs {
        let Ok(entries) = std::fs::read_dir(dir) else { continue };
        for entry in entries.flatten() {
            let name = entry.file_name();
            let Some(id) = name.to_str().and_then(cached_image_id) else { continue };
            if !keep.contains(&id) && std::fs::remove_file(entry.path()).is_ok() {
                removed += 1;
            }
        }
    }
    removed
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    /// The tests below were written for 240 px posters; the default is now 360.
    const POSTER_WIDTH: u32 = 240;
    use image::{DynamicImage, ImageFormat, RgbaImage};

    fn png(w: u32, h: u32) -> Vec<u8> {
        let img = RgbaImage::from_fn(w, h, |x, y| image::Rgba([(x % 256) as u8, (y % 256) as u8, 128, 255]));
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgba8(img).write_to(&mut out, ImageFormat::Png).unwrap();
        out.into_inner()
    }

    fn size(jpeg: &[u8]) -> (u32, u32) {
        let img = image::load_from_memory_with_format(jpeg, ImageFormat::Jpeg).unwrap();
        (img.width(), img.height())
    }

    #[test]
    fn poster_is_scaled_to_the_wanted_width_keeping_aspect() {
        let jpeg = resize_to_jpeg(&png(900, 1272), POSTER_WIDTH, false).unwrap();
        assert_eq!(size(&jpeg), (240, 339));
    }

    #[test]
    fn small_images_are_only_enlarged_when_asked() {
        assert_eq!(size(&resize_to_jpeg(&png(200, 300), POSTER_WIDTH, true).unwrap()), (240, 360));
        assert_eq!(size(&resize_to_jpeg(&png(200, 300), POSTER_WIDTH, false).unwrap()), (200, 300));
        assert_eq!(size(&resize_to_jpeg(&png(1000, 300), BANNER_MAX_WIDTH, false).unwrap()), (1000, 300));
        assert_eq!(size(&resize_to_jpeg(&png(3200, 800), BANNER_MAX_WIDTH, false).unwrap()), (1600, 400));
    }

    #[test]
    fn width_follows_the_display_scale() {
        assert_eq!(poster_width_for_card(180.0, 1.0), 180);
        assert_eq!(poster_width_for_card(180.0, 2.0), 360);
        assert_eq!(poster_width_for_card(180.0, 1.5), 270);
        assert_eq!(poster_width_for_card(400.0, 2.0), MAX_POSTER_WIDTH);
        assert_eq!(poster_width_for_card(20.0, 1.0), MIN_POSTER_WIDTH);
        assert_eq!(super::POSTER_WIDTH, 360);
    }

    #[test]
    fn the_large_cover_serves_a_1x_screen_and_the_extra_large_one_the_rest() {
        let both = Media {
            cover_url: Some("xl".into()),
            cover_large: Some("l".into()),
            ..Default::default()
        };
        assert_eq!(poster_source(&both, 180), Some("l"));
        assert_eq!(poster_source(&both, 264), Some("l"));
        assert_eq!(poster_source(&both, 360), Some("xl"));
        // An old cache has only the extra-large URL.
        let old = Media { cover_url: Some("xl".into()), ..Default::default() };
        assert_eq!(poster_source(&old, POSTER_WIDTH), Some("xl"));
        assert_eq!(poster_source(&Media::default(), POSTER_WIDTH), None);
    }

    #[test]
    fn cached_posters_are_checked_against_the_wanted_width() {
        let dir = std::env::temp_dir().join(format!("tana-images-fit-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let file = dir.join("1.jpg");
        std::fs::write(&file, resize_to_jpeg(&png(360, 540), 360, false).unwrap()).unwrap();
        assert_eq!(poster_fit(&file, 240), PosterFit::TooBig);
        assert_eq!(poster_fit(&file, 360), PosterFit::Fine);
        assert_eq!(poster_fit(&file, 480), PosterFit::Fine);
        assert_eq!(poster_fit(&dir.join("missing.jpg"), 240), PosterFit::Fine);
        std::fs::write(&file, resize_to_jpeg(&png(200, 300), 200, false).unwrap()).unwrap();
        assert_eq!(poster_fit(&file, 480), PosterFit::TooSmall);
        assert_eq!(poster_fit(&file, 240), PosterFit::Fine);
        // A too-big file is shrunk in place without any network.
        std::fs::write(&file, resize_to_jpeg(&png(360, 540), 360, false).unwrap()).unwrap();
        let media = Media { id: 1, ..Default::default() };
        assert_eq!(ensure_poster(None, &media, &dir, 240).unwrap(), Some(file.clone()));
        assert_eq!(size(&std::fs::read(&file).unwrap()), (240, 360));
        // A file that is not 2:3 is centre-cropped in place, also without network.
        std::fs::write(&file, resize_to_jpeg(&png(240, 342), 240, false).unwrap()).unwrap();
        assert_eq!(poster_fit(&file, 240), PosterFit::Reshape);
        assert_eq!(ensure_poster(None, &media, &dir, 240).unwrap(), Some(file.clone()));
        assert_eq!(size(&std::fs::read(&file).unwrap()), (228, 342));
        assert_eq!(poster_fit(&file, 240), PosterFit::Fine);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn posters_are_cropped_to_two_thirds() {
        assert_eq!(size(&poster_to_jpeg(&png(900, 1272), POSTER_WIDTH, false).unwrap()), (240, 360));
        // Wider than 2:3 loses its sides; a narrow one loses top and bottom.
        assert_eq!(size(&poster_to_jpeg(&png(1000, 900), POSTER_WIDTH, false).unwrap()), (240, 360));
        assert_eq!(size(&poster_to_jpeg(&png(300, 600), POSTER_WIDTH, false).unwrap()), (240, 360));
        // Never enlarged unless asked; a 200 x 283 file loses its sides to become 188 x 282.
        assert_eq!(size(&poster_to_jpeg(&png(200, 283), POSTER_WIDTH, false).unwrap()), (188, 282));
    }

    #[test]
    fn an_existing_file_is_returned_and_no_url_means_none() {
        let dir = std::env::temp_dir().join(format!("tana-images-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let media = Media { id: 7, ..Default::default() };
        assert_eq!(ensure_poster(None, &media, &dir, POSTER_WIDTH).unwrap(), None);
        std::fs::write(dir.join("7.jpg"), b"x").unwrap();
        assert_eq!(ensure_poster(None, &media, &dir, POSTER_WIDTH).unwrap(), Some(dir.join("7.jpg")));
        assert_eq!(ensure_banner(None, &media, &dir).unwrap(), Some(dir.join("7.jpg")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(resize_to_jpeg(b"not an image", 360, true).is_err());
    }

    #[test]
    fn sweep_deletes_only_unlisted_image_files() {
        let tmp = crate::store::testutil::TempDir::new();
        let (posters, banners) = (tmp.0.join("posters"), tmp.0.join("banners"));
        std::fs::create_dir_all(&posters).unwrap();
        std::fs::create_dir_all(&banners).unwrap();
        for f in [&posters, &banners] {
            for name in ["1.jpg", "2.jpg", "x.jpg", "3.png", "4.jpg.part", ".jpg"] {
                std::fs::write(f.join(name), b"x").unwrap();
            }
        }
        let keep: std::collections::HashSet<i32> = [1].into();
        assert_eq!(sweep_images(&[&posters, &banners], &keep), 2);
        for f in [&posters, &banners] {
            assert!(f.join("1.jpg").exists());
            assert!(!f.join("2.jpg").exists());
            for other in ["x.jpg", "3.png", "4.jpg.part", ".jpg"] {
                assert!(f.join(other).exists(), "{other}");
            }
        }
        // a missing folder is not an error
        assert_eq!(sweep_images(&[&tmp.0.join("none")], &keep), 0);
    }

    #[test]
    fn sweep_guards() {
        assert!(sweep_allowed(0, 3, 5));
        assert!(!sweep_allowed(1, 3, 5), "a library folder is missing");
        assert!(!sweep_allowed(0, 0, 5), "nothing was scanned");
        assert!(!sweep_allowed(0, 3, 0), "the shelf is empty");
    }
}
