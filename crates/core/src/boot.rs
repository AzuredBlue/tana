//! The boot file: the last shelf the engine built, saved in the cache folder so a UI can draw
//! the shelf from disk in a few milliseconds, before any folder scan, network or matching.
//!
//! It holds what a card draws (titles, progress, poster paths, category) and the settings, not
//! the file lists or the long texts, so it stays small (about 1 KB per show) and parses in well
//! under a millisecond per hundred shows. The engine rewrites it (debounced, only when the
//! content changed) after each snapshot. A missing, corrupt or older-format file is just `None`.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use serde::{Deserialize, Serialize};

use crate::library::{Shelf, Show};
use crate::model::Settings;

/// Bumped when the shape of the file changes; other versions are ignored.
const VERSION: u32 = 1;

#[derive(Serialize)]
struct Out<'a> {
    version: u32,
    settings: &'a Settings,
    unlinked_folders: &'a [PathBuf],
    missing_dirs: &'a [PathBuf],
    #[serde(serialize_with = "serialize_cards")]
    shows: &'a [Show],
}

// Keep only one stripped card alive at a time, even on large shelves.
fn serialize_cards<S: serde::Serializer>(shows: &[Show], serializer: S) -> Result<S::Ok, S::Error> {
    serializer.collect_seq(shows.iter().map(Show::for_boot))
}

#[derive(Deserialize)]
struct In {
    version: u32,
    settings: Settings,
    unlinked_folders: Vec<PathBuf>,
    missing_dirs: Vec<PathBuf>,
    shows: Vec<Show>,
}

/// What [`load`] returns: the provisional shelf and the settings it was built with.
#[derive(Debug, Clone)]
pub struct Boot {
    pub settings: Settings,
    /// `provisional == true`: see [`Shelf::provisional`].
    pub shelf: Arc<Shelf>,
}

/// The bytes to save for `shelf`, or `None` when it cannot be written (a path that is not
/// UTF-8).
pub fn encode(shelf: &Shelf, settings: &Settings) -> Option<Vec<u8>> {
    let out = Out {
        version: VERSION,
        settings,
        unlinked_folders: &shelf.unlinked_folders,
        missing_dirs: &shelf.missing_dirs,
        shows: &shelf.shows,
    };
    serde_json::to_vec(&out).ok()
}

/// Writes through a temp file and a rename, without `fsync`: losing the file in a crash only
/// costs a slower first frame.
pub fn write(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = path.with_extension("json.tmp");
    std::fs::write(&tmp, bytes)?;
    crate::store::replace_file(&tmp, path)
}

/// Reads the boot file. One read and one parse; nothing else touches the disk.
pub fn load(path: &Path) -> Option<Boot> {
    let bytes = std::fs::read(path).ok()?;
    let built_at = std::fs::metadata(path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_secs() as i64);
    let file: In = serde_json::from_slice(&bytes).ok()?;
    if file.version != VERSION {
        return None;
    }
    let shelf = Shelf {
        shows: file.shows,
        unlinked_folders: file.unlinked_folders,
        missing_dirs: file.missing_dirs,
        built_at,
        provisional: true,
        ..Default::default()
    };
    Some(Boot { settings: file.settings, shelf: Arc::new(shelf) })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::library::{ProgressSource, ShowKey};
    use crate::model::Media;
    use crate::store::testutil::TempDir;

    fn show() -> Show {
        Show {
            key: ShowKey::Media(191788),
            title: "Aoashi Season 2".into(),
            media: Some(std::sync::Arc::new(Media {
                id: 191788,
                title_romaji: "Ao Ashi 2".into(),
                description: Some("long text".repeat(100)),
                cover_url: Some("https://s4.anilist.co/x.jpg".into()),
                episodes: Some(24),
                ..Default::default()
            })),
            folder: None,
            list_status: None,
            episodes: Vec::new(),
            extras: Vec::new(),
            offset: 0,
            offset_manual: false,
            progress: 3,
            progress_source: ProgressSource::Local,
            next_episode: Some(4),
            unwatched_downloaded: 2,
            total_episodes: Some(24),
            last_file_at: 5,
            last_watched_at: 6,
            poster: Some(PathBuf::from("/cache/posters/191788.jpg")),
            banner: None,
            category: "Seasonal".into(),
            more_folders: Vec::new(),
            shares_folder: false,
        }
    }

    #[test]
    fn a_shelf_comes_back_provisional_without_the_heavy_parts() {
        let dir = TempDir::new();
        let file = dir.0.join("boot.json");
        let shelf = Shelf { shows: vec![show()], built_at: 99, ..Default::default() };
        let settings = Settings { anilist_user: "someone".into(), ..Default::default() };
        write(&file, &encode(&shelf, &settings).unwrap()).unwrap();

        let boot = load(&file).unwrap();
        assert_eq!(boot.settings, settings);
        assert!(boot.shelf.provisional);
        let s = &boot.shelf.shows[0];
        assert_eq!((s.title.as_str(), s.category.as_str(), s.progress), ("Aoashi Season 2", "Seasonal", 3));
        assert_eq!(s.poster.as_deref(), Some(Path::new("/cache/posters/191788.jpg")));
        let media = s.media.as_ref().unwrap();
        assert_eq!((media.episodes, media.description.is_none(), media.cover_url.is_none()), (Some(24), true, true));
    }

    #[test]
    fn missing_corrupt_and_old_files_are_none() {
        let dir = TempDir::new();
        let file = dir.0.join("boot.json");
        assert!(load(&file).is_none());
        std::fs::write(&file, b"{ not json").unwrap();
        assert!(load(&file).is_none());
        std::fs::write(&file, br#"{"version":0,"settings":{},"unlinked_folders":[],"missing_dirs":[],"shows":[]}"#)
            .unwrap();
        assert!(load(&file).is_none());
    }
}
