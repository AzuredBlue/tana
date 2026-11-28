//! Reading the library folders: which shows are on disk and which video files each holds.
//!
//! Only names, sizes and modified times are read. Each child folder of a library folder is a show.
//! A child with no videos of its own but subfolders with videos (`Show/Season 2/`) gives one show
//! per subfolder. Videos in a show folder's own subfolders (`Extras/`) are kept as extras.

use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

use crate::parse::{ParsedName, is_video, parse_file_name};

/// How deep below a show folder videos are looked for.
const MAX_DEPTH: usize = 4;

#[derive(Debug, Clone, PartialEq)]
pub struct VideoFile {
    pub path: PathBuf,
    pub file_name: String,
    pub size: u64,
    /// Epoch seconds.
    pub modified: i64,
    pub parsed: ParsedName,
    /// Lives in a subfolder of the show folder (extras, specials), not directly in it.
    pub in_subfolder: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub struct FolderScan {
    /// The real folder: what links are keyed by.
    pub path: PathBuf,
    /// For display: the folder's name, or "Parent / Sub" for a season subfolder.
    pub name: String,
    /// Sorted by (episode, version, name); files with no episode come last.
    pub files: Vec<VideoFile>,
    /// Newest file's modified time, epoch seconds.
    pub modified: i64,
}

fn is_hidden(name: &str) -> bool {
    name.starts_with('.')
}

fn name_of(path: &Path) -> String {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default()
}

fn epoch(time: std::io::Result<std::time::SystemTime>) -> i64 {
    time.ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

/// Child directories (not hidden), sorted by name.
fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !is_hidden(&e.file_name().to_string_lossy()))
        .map(|e| e.path())
        .filter(|p| p.is_dir())
        .collect();
    out.sort();
    out
}

/// Videos in `dir`, and (when `deep`) in the folders below it, marked `in_subfolder`.
fn collect_videos(dir: &Path, deep: bool, depth: usize, in_subfolder: bool, out: &mut Vec<VideoFile>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if is_hidden(&file_name) {
            continue;
        }
        let path = entry.path();
        if path.is_dir() {
            if deep && depth < MAX_DEPTH {
                collect_videos(&path, true, depth + 1, true, out);
            }
            continue;
        }
        if !is_video(&path) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        out.push(VideoFile {
            parsed: parse_file_name(&file_name),
            file_name,
            size: meta.len(),
            modified: epoch(meta.modified()),
            path,
            in_subfolder,
        });
    }
}

fn sort_files(files: &mut [VideoFile]) {
    files.sort_by(|a, b| {
        let key = |f: &VideoFile| (f.parsed.episode.is_none(), f.parsed.episode, f.parsed.version, f.file_name.clone());
        key(a).cmp(&key(b))
    });
}

fn make_scan(path: PathBuf, name: String, mut files: Vec<VideoFile>) -> FolderScan {
    sort_files(&mut files);
    let modified = files.iter().map(|f| f.modified).max().unwrap_or(0);
    FolderScan { path, name, files, modified }
}

/// Scans every library folder. Children that are hidden or hold no videos are skipped.
pub fn scan_library(roots: &[PathBuf]) -> Vec<FolderScan> {
    let mut out = Vec::new();
    for root in roots {
        scan_root_shows(root, &mut out);
    }
    out
}

/// All videos of a show folder: its own, then those in its subfolders as extras.
fn show_files(dir: &Path) -> Vec<VideoFile> {
    let mut files = Vec::new();
    collect_videos(dir, true, 0, false, &mut files);
    files
}

fn scan_root_shows(root: &Path, out: &mut Vec<FolderScan>) {
    for child in subdirs(root) {
        let name = name_of(&child);
        let files = show_files(&child);
        if files.is_empty() {
            continue;
        }
        if files.iter().any(|f| !f.in_subfolder) {
            out.push(make_scan(child, name, files));
            continue;
        }
        // No videos directly in the folder: each subfolder with videos is a show.
        for sub in subdirs(&child) {
            let files = show_files(&sub);
            if !files.is_empty() {
                let display = format!("{name} / {}", name_of(&sub));
                out.push(make_scan(sub, display, files));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::store::testutil::TempDir;

    fn touch(path: &Path, bytes: usize) {
        std::fs::create_dir_all(path.parent().unwrap()).unwrap();
        std::fs::write(path, vec![0u8; bytes]).unwrap();
    }

    #[test]
    fn plain_show_folder() {
        let dir = TempDir::new();
        let show = dir.0.join("Aoashi Season 2");
        touch(&show.join("[SubsPlease] Ao Ashi S2 - 02 (1080p) [2D7BF5AF].mkv"), 10);
        touch(&show.join("[SubsPlease] Ao Ashi S2 - 01 (1080p) [6DCF3E95].mkv"), 20);
        touch(&show.join("notes.txt"), 1);
        touch(&show.join("episode.mkv.part"), 1);
        touch(&show.join(".hidden.mkv"), 1);
        let scans = scan_library(&[dir.0.clone()]);
        assert_eq!(scans.len(), 1);
        let s = &scans[0];
        assert_eq!((s.name.as_str(), &s.path), ("Aoashi Season 2", &show));
        let eps: Vec<_> = s.files.iter().map(|f| f.parsed.episode).collect();
        assert_eq!(eps, [Some(1), Some(2)]);
        assert_eq!(s.files[0].size, 20);
        assert!(s.modified > 0);
        assert!(s.files.iter().all(|f| !f.in_subfolder));
    }

    #[test]
    fn versions_sort_after_the_original_and_extras_last() {
        let dir = TempDir::new();
        let show = dir.0.join("Show");
        touch(&show.join("[G] Show - 03v2 [1080p].mkv"), 1);
        touch(&show.join("[G] Show - 03 [1080p].mkv"), 1);
        touch(&show.join("[G] Show - NCOP1 [1080p].mkv"), 1);
        touch(&show.join("[G] Show - 01 [1080p].mkv"), 1);
        let s = &scan_library(&[dir.0.clone()])[0];
        let order: Vec<_> = s.files.iter().map(|f| (f.parsed.episode, f.parsed.version)).collect();
        assert_eq!(order, [(Some(1), 1), (Some(3), 1), (Some(3), 2), (None, 0)]);
    }

    #[test]
    fn extras_in_subfolders() {
        let dir = TempDir::new();
        let show = dir.0.join("Show");
        touch(&show.join("Show - 01.mkv"), 1);
        touch(&show.join("Extras").join("Show - NCED.mkv"), 1);
        let scans = scan_library(&[dir.0.clone()]);
        assert_eq!(scans.len(), 1);
        let extras: Vec<_> = scans[0].files.iter().filter(|f| f.in_subfolder).collect();
        assert_eq!(extras.len(), 1);
        assert_eq!(extras[0].file_name, "Show - NCED.mkv");
    }

    #[test]
    fn season_subfolders_are_separate_shows() {
        let dir = TempDir::new();
        let parent = dir.0.join("Some Show");
        touch(&parent.join("Season 1").join("Some Show - 01.mkv"), 1);
        touch(&parent.join("Season 2").join("Some Show - 01.mkv"), 1);
        touch(&parent.join("Season 2").join("Extras").join("Some Show - NCOP.mkv"), 1);
        touch(&dir.0.join("Empty").join("readme.txt"), 1);
        touch(&dir.0.join(".hidden").join("x - 01.mkv"), 1);
        let scans = scan_library(&[dir.0.clone()]);
        let names: Vec<_> = scans.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Some Show / Season 1", "Some Show / Season 2"]);
        assert_eq!(scans[1].path, parent.join("Season 2"));
        assert_eq!(scans[1].files.len(), 2);
        assert!(scans[1].files[1].in_subfolder);
    }

    #[test]
    fn missing_root_is_ignored() {
        assert!(scan_library(&[PathBuf::from("/definitely/not/here")]).is_empty());
    }

    /// Run with `TANA_TEST_LIBRARY=<anime dir> cargo test -p tana-core -- --ignored real_library`.
    #[test]
    #[ignore]
    fn real_library() {
        let root = PathBuf::from(
            std::env::var_os("TANA_TEST_LIBRARY").expect("set TANA_TEST_LIBRARY to an anime folder"),
        );
        let scans = scan_library(&[root]);
        assert!(!scans.is_empty());
        for s in &scans {
            assert!(s.files.iter().all(|f| f.parsed.episode.is_some()), "{}", s.name);
        }
    }
}
