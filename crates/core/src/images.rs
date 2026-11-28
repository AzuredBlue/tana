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

pub const POSTER_WIDTH: u32 = 360;
pub const BANNER_MAX_WIDTH: u32 = 1600;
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

/// `<dir>/<id>.jpg`, downloading and resizing the cover to 360 px wide when it is not there.
/// `None` when the media has no cover. `agent` defaults to [`image_agent`].
pub fn ensure_poster(agent: Option<&ureq::Agent>, media: &Media, dir: &Path) -> Result<Option<PathBuf>> {
    ensure(agent, media.id, media.cover_url.as_deref(), dir, POSTER_WIDTH, true)
}

/// Same for the banner, 1600 px wide at most (never enlarged).
pub fn ensure_banner(agent: Option<&ureq::Agent>, media: &Media, dir: &Path) -> Result<Option<PathBuf>> {
    ensure(agent, media.id, media.banner_url.as_deref(), dir, BANNER_MAX_WIDTH, false)
}

fn ensure(
    agent: Option<&ureq::Agent>,
    id: i32,
    url: Option<&str>,
    dir: &Path,
    width: u32,
    enlarge: bool,
) -> Result<Option<PathBuf>> {
    let path = dir.join(format!("{id}.jpg"));
    if path.exists() {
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
    let jpeg = resize_to_jpeg(&bytes, width, enlarge).with_context(|| format!("image for {id}"))?;
    std::fs::create_dir_all(dir).with_context(|| format!("creating {}", dir.display()))?;
    let tmp = dir.join(format!("{id}.jpg.tmp"));
    std::fs::write(&tmp, &jpeg).with_context(|| format!("writing {}", tmp.display()))?;
    std::fs::rename(&tmp, &path).with_context(|| format!("moving {}", path.display()))?;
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
    fn poster_is_scaled_to_360_keeping_aspect() {
        let jpeg = resize_to_jpeg(&png(900, 1272), POSTER_WIDTH, true).unwrap();
        assert_eq!(size(&jpeg), (360, 509));
    }

    #[test]
    fn small_posters_are_enlarged_banners_are_not() {
        assert_eq!(size(&resize_to_jpeg(&png(200, 300), POSTER_WIDTH, true).unwrap()), (360, 540));
        assert_eq!(size(&resize_to_jpeg(&png(1000, 300), BANNER_MAX_WIDTH, false).unwrap()), (1000, 300));
        assert_eq!(size(&resize_to_jpeg(&png(3200, 800), BANNER_MAX_WIDTH, false).unwrap()), (1600, 400));
    }

    #[test]
    fn an_existing_file_is_returned_and_no_url_means_none() {
        let dir = std::env::temp_dir().join(format!("tana-images-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let media = Media { id: 7, ..Default::default() };
        assert_eq!(ensure_poster(None, &media, &dir).unwrap(), None);
        std::fs::write(dir.join("7.jpg"), b"x").unwrap();
        assert_eq!(ensure_poster(None, &media, &dir).unwrap(), Some(dir.join("7.jpg")));
        assert_eq!(ensure_banner(None, &media, &dir).unwrap(), Some(dir.join("7.jpg")));
        std::fs::remove_dir_all(&dir).unwrap();
    }

    #[test]
    fn garbage_is_an_error() {
        assert!(resize_to_jpeg(b"not an image", 360, true).is_err());
    }
}
