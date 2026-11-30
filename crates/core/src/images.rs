//! Poster and banner downloads, resized once into the cache folders.
//!
//! Images come from AniList's CDN, not the API, so they do not go through the governor.

use std::io::Cursor;
use std::path::{Path, PathBuf};
use std::time::Duration;

use anyhow::{Context, Result};
use image::codecs::jpeg::JpegEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ImageReader};

use crate::model::Media;

/// Poster width in device pixels at scale 1. Cards are 150 to about 250 px wide, so 240 is what is
/// drawn; every poster costs `width * height * 4` bytes decoded, twice (decoded copy plus the GPU
/// upload buffer), so nothing larger than the screen needs is kept.
pub const POSTER_WIDTH: u32 = 240;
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

/// Poster width for a display scale factor (2.0 on a HiDPI screen).
pub fn poster_width_for_scale(scale: f32) -> u32 {
    ((POSTER_WIDTH as f32 * scale.clamp(1.0, 2.0)).round() as u32).max(POSTER_WIDTH)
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
    let Ok(reader) = ImageReader::open(path).and_then(|r| r.with_guessed_format()) else {
        return PosterFit::Fine;
    };
    let Ok((w, h)) = reader.into_dimensions() else { return PosterFit::Fine };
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
    std::fs::rename(&tmp, path).with_context(|| format!("moving {}", path.display()))?;
    Ok(())
}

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
    let img = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?.decode()?;
    encode_resized(img, width, enlarge)
}

/// Like [`resize_to_jpeg`], but first centre-crops to 2:3, so the file fills a poster frame
/// exactly (the height is `width * 1.5`, rounded).
pub fn poster_to_jpeg(bytes: &[u8], width: u32, enlarge: bool) -> Result<Vec<u8>> {
    let img = ImageReader::new(Cursor::new(bytes)).with_guessed_format()?.decode()?;
    let (w, h) = (img.width(), img.height());
    // The largest 2:3 box that fits: full height when the image is wider, full width otherwise.
    let (cw, ch): (u32, u32) = if u64::from(w) * 3 > u64::from(h) * 2 {
        let cw = ((u64::from(h) * 2 / 3) as u32).max(1);
        (cw, ((u64::from(cw) * 3 + 1) / 2) as u32)
    } else {
        (w, (((u64::from(w) * 3) / 2) as u32).clamp(1, h))
    };
    let (cw, ch) = (cw.min(w), ch.min(h));
    let img = img.crop_imm((w - cw) / 2, (h - ch) / 2, cw, ch);
    encode_resized(img, width, enlarge)
}

fn encode_resized(img: DynamicImage, width: u32, enlarge: bool) -> Result<Vec<u8>> {
    let img = if img.width() > width || (enlarge && img.width() < width) {
        let src_w = u64::from(img.width()).max(1);
        let height = ((u64::from(img.height()) * u64::from(width) + src_w / 2) / src_w).max(1) as u32;
        img.resize_exact(width, height, FilterType::Lanczos3)
    } else {
        img
    };
    // JPEG has no alpha.
    let rgb = DynamicImage::ImageRgb8(img.to_rgb8());
    let mut out = Vec::new();
    rgb.write_with_encoder(JpegEncoder::new_with_quality(&mut out, JPEG_QUALITY))?;
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use image::{ImageFormat, RgbaImage};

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
        assert_eq!(poster_width_for_scale(1.0), 240);
        assert_eq!(poster_width_for_scale(1.5), 360);
        assert_eq!(poster_width_for_scale(2.0), 480);
        assert_eq!(poster_width_for_scale(0.5), 240);
    }

    #[test]
    fn the_large_cover_serves_a_1x_screen_and_the_extra_large_one_the_rest() {
        let both = Media {
            cover_url: Some("xl".into()),
            cover_large: Some("l".into()),
            ..Default::default()
        };
        assert_eq!(poster_source(&both, poster_width_for_scale(1.0)), Some("l"));
        assert_eq!(poster_source(&both, poster_width_for_scale(1.1)), Some("l"));
        assert_eq!(poster_source(&both, poster_width_for_scale(1.5)), Some("xl"));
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
}
