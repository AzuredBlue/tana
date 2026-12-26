//! Folders and lists made up for the matching tests.

use std::path::PathBuf;
use std::sync::Arc;

use tana_core::model::{Cache, ListEntry, ListStatus, Media};
use tana_core::parse::parse_file_name;
use tana_core::scan::{FolderScan, VideoFile};

pub fn folder(name: &str, files: &[&str]) -> FolderScan {
    let path = PathBuf::from("/lib").join(name);
    let video = |file: &&str| {
        Arc::new(VideoFile {
            path: path.join(file),
            file_name: file.to_string(),
            size: 1,
            modified: 1,
            parsed: parse_file_name(file),
            in_subfolder: false,
        })
    };
    let mut files: Vec<Arc<VideoFile>> = files.iter().map(video).collect();
    files.sort_by_key(|f| (f.parsed.episode, f.parsed.version));
    FolderScan { path, name: name.into(), files, modified: 1, category: String::new() }
}

/// The cache of a user whose list has every entry of `list` with this status.
pub fn cache_of(list: &[Media], status: ListStatus) -> Cache {
    let mut cache = Cache::default();
    for m in list {
        cache.media.insert(m.id, m.clone().into());
        cache.list.push(ListEntry { media_id: m.id, status, progress: 0, updated_at: 0 });
    }
    cache
}
