//! Where tana keeps its files: settings and links in the config folder, AniList data and images
//! in the cache folder.

use std::path::PathBuf;

/// The app's folder name. Provisional, like the app's name: change it here only.
pub const APP_NAME: &str = "tana";

/// `~/.config/tana` on Linux, `%APPDATA%\tana` on Windows.
pub fn config_dir() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_NAME)
}

/// `~/.cache/tana` on Linux, `%LOCALAPPDATA%\tana` on Windows.
pub fn cache_dir() -> PathBuf {
    dirs::cache_dir().unwrap_or_else(|| PathBuf::from(".")).join(APP_NAME)
}

pub fn posters_dir() -> PathBuf {
    cache_dir().join("posters")
}

pub fn banners_dir() -> PathBuf {
    cache_dir().join("banners")
}

/// `user.json`: settings, folder links and local progress.
pub fn user_file() -> PathBuf {
    config_dir().join("user.json")
}

/// `cache.json`: what AniList last told us.
pub fn cache_file() -> PathBuf {
    cache_dir().join("cache.json")
}

/// `boot.json`: the last shelf, for a first frame before any scan (see `boot.rs`).
pub fn boot_file() -> PathBuf {
    cache_dir().join("boot.json")
}

/// Creates every folder tana writes to.
pub fn ensure_dirs() -> std::io::Result<()> {
    for dir in [config_dir(), cache_dir(), posters_dir(), banners_dir()] {
        std::fs::create_dir_all(dir)?;
    }
    Ok(())
}
