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
