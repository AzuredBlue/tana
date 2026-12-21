//! Reading the library folders: which shows are on disk and which video files each holds.
//!
//! Only names, sizes and modified times are read. Each child folder of a library folder is a show.
//! A child with no videos of its own but subfolders with videos (`Show/Season 2/`) gives one show
//! per subfolder. Videos in a show folder's own subfolders (`Extras/`) are kept as extras.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::UNIX_EPOCH;

use serde::{Deserialize, Serialize};

use crate::parse::{ParsedName, is_video, parse_file_name};

/// How deep below a show folder videos are looked for.
const MAX_DEPTH: usize = 4;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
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

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct FolderScan {
    /// The real folder: what links are keyed by.
    pub path: PathBuf,
    /// For display: the folder's name, or "Parent / Sub" for a season subfolder.
    pub name: String,
    /// Sorted by (episode, version, name); files with no episode come last.
    /// The engine and shelf snapshots share these immutable records.
    pub files: Vec<Arc<VideoFile>>,
    /// Newest file's modified time, epoch seconds.
    pub modified: i64,
    /// The first folder between the library root and the show: `Seasonal` for
    /// `Anime/Seasonal/<show>`, `Series` for `Anime/Series/<pack>/<Season 2>`. Empty when the
    /// show sits directly in the root. See [`category_of`].
    pub category: String,
}

/// The category of a show found under `root`: the first folder name between the root and the
/// show's own folder (or, for a film file, the folder holding it), "" when there is none.
pub fn category_of(root: &Path, show: &Path) -> String {
    let Ok(rel) = show.strip_prefix(root) else { return String::new() };
    let mut parts = rel.components();
    // The last component is the show itself.
    let (Some(first), Some(_)) = (parts.next(), parts.next()) else { return String::new() };
    first.as_os_str().to_string_lossy().into_owned()
}

impl FolderScan {
    /// A film found loose in a library folder is a show whose path is the video file itself.
    pub fn is_single_file(&self) -> bool {
        self.files.len() == 1 && self.files[0].path == self.path
    }

    /// The folder to show in a file manager: the path, or the folder holding it when the path is a
    /// video file (a film, or loose episodes of one show grouped under their first file).
    pub fn containing_dir(&self) -> &Path {
        match self.path.parent() {
            Some(parent) if self.files.iter().any(|f| f.path == self.path) => parent,
            _ => &self.path,
        }
    }
}

fn is_hidden(name: &str) -> bool {
    // The recycle bin and volume folders sit at the top of a drive that is used as a search root.
    name.starts_with('.')
        || name == "$RECYCLE.BIN"
        || name.eq_ignore_ascii_case("System Volume Information")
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

fn entry_is_dir(entry: &std::fs::DirEntry) -> bool {
    entry.file_type().is_ok_and(|ft| ft.is_dir() || (ft.is_symlink() && entry.path().is_dir()))
}

/// Child directories (not hidden), sorted by name.
fn subdirs(dir: &Path) -> Vec<PathBuf> {
    let mut out: Vec<PathBuf> = std::fs::read_dir(dir)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| !is_hidden(&e.file_name().to_string_lossy()) && entry_is_dir(e))
        .map(|e| e.path())
        .collect();
    out.sort();
    out
}

type Previous<'a> = HashMap<&'a std::ffi::OsStr, &'a Arc<VideoFile>>;

/// Videos in `dir`, and (when `deep`) in the folders below it, marked `in_subfolder`.
fn collect_videos(dir: &Path, deep: bool, depth: usize, previous: &Previous, out: &mut Vec<Arc<VideoFile>>) {
    let Ok(entries) = std::fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let file_name = entry.file_name().to_string_lossy().into_owned();
        if is_hidden(&file_name) {
            continue;
        }
        let path = entry.path();
        // The entry's own type comes with the listing; only a link needs a look at its target.
        if entry_is_dir(&entry) {
            if deep && depth < MAX_DEPTH {
                collect_videos(&path, true, depth + 1, previous, out);
            }
            continue;
        }
        if !is_video(&path) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        let in_subfolder = depth != 0;
        let modified = epoch(meta.modified());
        if let Some(&old) = previous.get(path.as_os_str())
            && old.in_subfolder == in_subfolder && old.size == meta.len() && old.modified == modified
        {
            out.push(old.clone());
            continue;
        }
        out.push(Arc::new(VideoFile {
            parsed: parse_file_name(&file_name),
            file_name,
            size: meta.len(),
            modified,
            path,
            in_subfolder,
        }));
    }
}

fn sort_files(files: &mut [Arc<VideoFile>]) {
    files.sort_by(|a, b| {
        let key = |f: &VideoFile| (f.parsed.episode.is_none(), f.parsed.episode, f.parsed.version);
        key(a).cmp(&key(b)).then_with(|| a.file_name.cmp(&b.file_name))
    });
}

/// A folder whose only numbered files are season 0 ("S00E01") holds an OVA or a special on its own:
/// those files are its episodes, not extras of some other show.
fn promote_specials(files: &mut [Arc<VideoFile>]) {
    let has_episodes = files.iter().any(|f| !f.in_subfolder && !f.parsed.extra && f.parsed.episode.is_some());
    if has_episodes {
        return;
    }
    for file in files.iter_mut().filter(|f| !f.in_subfolder && f.parsed.special.is_some()) {
        let file = Arc::make_mut(file);
        file.parsed.episode = file.parsed.special.take();
        file.parsed.extra = false;
        file.parsed.version = file.parsed.version.max(1);
    }
}

fn make_scan(path: PathBuf, name: String, mut files: Vec<Arc<VideoFile>>) -> FolderScan {
    promote_specials(&mut files);
    sort_files(&mut files);
    let modified = files.iter().map(|f| f.modified).max().unwrap_or(0);
    FolderScan { path, name, files, modified, category: String::new() }
}

/// How many folders deep a library is searched for shows (a category, a pack, a season).
const MAX_NEST: usize = 4;

/// Scans every library folder, sorted by path. Folders that are hidden or hold no videos are
/// skipped.
///
/// - A folder with videos of its own is a show; videos in its subfolders are extras.
/// - A folder with none gives one show per subfolder with videos ("Pack / Season 2"), however
///   deep (`Series/Fire Force S01-S02/Fire Force S02/`).
/// - A video that is no episode of anything, because it sits loose in a library folder or among
///   unrelated films (`Movies/`), is a show of its own: a film. The show's path is the file.
pub fn scan_library(roots: &[PathBuf]) -> Vec<FolderScan> {
    rescan_library(roots, &[])
}

pub(crate) fn rescan_library(roots: &[PathBuf], last: &[FolderScan]) -> Vec<FolderScan> {
    // Season-zero files may have been promoted based on their old neighbours.
    let previous: Previous = last.iter().flat_map(|s| &s.files)
        .filter(|f| f.parsed.season != Some(0))
        .map(|f| (f.path.as_os_str(), f)).collect();
    let mut out = Vec::new();
    for root in roots {
        let mut found = Vec::new();
        let mut loose = Vec::new();
        collect_videos(root, false, 0, &previous, &mut loose);
        found.extend(group_loose(loose));
        for child in subdirs(root) {
            scan_dir(&child, name_of(&child), 1, &previous, &mut found);
        }
        for scan in &mut found {
            scan.category = category_of(root, &scan.path);
        }
        found.sort_by(|a, b| a.path.cmp(&b.path));
        out.extend(found);
    }
    out
}

/// A video that is a show by itself.
fn film_scan(file: Arc<VideoFile>) -> FolderScan {
    let name = file.path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    let path = file.path.clone();
    make_scan(path, name, vec![file])
}

/// What loose episodes of one show have in common: its name without the season, the season, and
/// the part. Files named "Title S2 - 01" and "Title - 01" are different shows to AniList.
fn loose_key(file: &VideoFile) -> Option<(String, Option<u32>, Option<u32>)> {
    if file.parsed.extra || file.parsed.episode.is_none() || file.parsed.title.is_empty() {
        return None;
    }
    let key = crate::matcher::title_key(&file.parsed.title);
    Some((key.base, key.season.or(file.parsed.season), key.part))
}

/// Videos with no folder of their own: episodes of the same show (two or more) are one show, named
/// by their title and keyed by the first episode's file; every other video, a film or a lone
/// episode, is a show by itself.
fn group_loose(files: Vec<Arc<VideoFile>>) -> Vec<FolderScan> {
    let mut groups: std::collections::BTreeMap<_, Vec<Arc<VideoFile>>> = std::collections::BTreeMap::new();
    let mut out = Vec::new();
    for file in files {
        match loose_key(&file) {
            Some(key) => groups.entry(key).or_default().push(file),
            None => out.push(film_scan(file)),
        }
    }
    for (_, mut files) in groups {
        if files.len() == 1 {
            out.push(film_scan(files.remove(0)));
            continue;
        }
        let name = files.iter().map(|f| f.parsed.title.as_str()).min().unwrap_or_default().to_string();
        let mut scan = make_scan(PathBuf::new(), name, files);
        scan.path = scan.files[0].path.clone();
        out.push(scan);
    }
    out
}

/// A folder that holds loose episodes of three or more unrelated shows is a category, not a show
/// ("Seasonal/" with this week's downloads): the shows in it, if none is named like the folder.
fn split_category(dir: &Path, files: &[Arc<VideoFile>]) -> Option<Vec<FolderScan>> {
    // A season usually repeats the same title on every episode.
    let titles: HashSet<_> = files.iter()
        .filter(|f| !f.parsed.extra && f.parsed.episode.is_some() && !f.parsed.title.is_empty())
        .map(|f| f.parsed.title.as_str()).collect();
    if titles.len() < 3 {
        return None;
    }
    let mut keys: Vec<_> = titles.into_iter().map(|t| crate::matcher::title_key(t).base).collect();
    keys.sort();
    keys.dedup();
    let own = crate::matcher::title_key(&name_of(dir)).base;
    let is_show_folder = keys
        .iter()
        .any(|k| crate::matcher::contained_words(k, &own) || crate::matcher::contained_words(&own, k));
    (keys.len() >= 3 && !is_show_folder).then(|| {
        let shows = files
            .iter()
            .filter(|f| !f.parsed.extra && !crate::parse::is_promo_or_menu(&f.file_name))
            .cloned()
            .collect();
        group_loose(shows)
    })
}

fn is_extras_subdir(dir: &Path) -> bool {
    let lower = name_of(dir).to_lowercase();
    matches!(
        lower.as_str(),
        "extra"
            | "extras"
            | "special"
            | "specials"
            | "sp"
            | "sps"
            | "bonus"
            | "menu"
            | "menus"
            | "ncop"
            | "nced"
            | "op"
            | "ed"
            | "pv"
            | "pvs"
            | "preview"
            | "previews"
            | "trailer"
            | "trailers"
            | "teaser"
            | "teasers"
            | "cm"
            | "cms"
            | "creditless"
            | "featurettes"
            | "cds"
            | "scans"
            | "ost"
    )
}

fn dir_has_show_videos(dir: &Path, depth: usize) -> bool {
    if is_extras_subdir(dir) {
        return false;
    }
    let mut direct = Vec::new();
    collect_videos(dir, false, 0, &Previous::new(), &mut direct);
    if direct.iter().any(|f| !f.parsed.extra && !crate::parse::is_promo_or_menu(&f.file_name)) {
        return true;
    }
    depth < MAX_NEST && subdirs(dir).into_iter().any(|s| dir_has_show_videos(&s, depth + 1))
}

/// Direct videos that look like loose films rather than episodes of one show: multiple distinct
/// titles (mostly unnumbered), or unnumbered film(s) next to subfolders holding their own shows.
fn should_split_films(dir: &Path, direct: &[Arc<VideoFile>], depth: usize) -> bool {
    if !direct.iter().any(|f| f.parsed.episode.is_none() && f.parsed.range.is_none() && !f.parsed.extra) {
        return false;
    }
    let features: Vec<&Arc<VideoFile>> = direct
        .iter()
        .filter(|f| !f.parsed.extra && !crate::parse::is_promo_or_menu(&f.file_name))
        .collect();
    if features.is_empty() {
        return false;
    }
    let unnumbered = features
        .iter()
        .filter(|f| f.parsed.episode.is_none() && f.parsed.range.is_none())
        .count();
    let mut titles: Vec<String> = features
        .iter()
        .map(|f| crate::matcher::simplify(&f.parsed.title))
        .filter(|t| !t.is_empty())
        .collect();
    titles.sort();
    titles.dedup();
    if titles.len() >= 2
        && unnumbered >= 1
        && (unnumbered * 2 >= features.len() || titles.len() == features.len())
    {
        return true;
    }
    unnumbered == features.len()
        && depth < MAX_NEST
        && subdirs(dir).iter().any(|s| dir_has_show_videos(s, depth + 1))
}

/// "01 - Bakemonogatari" as "Bakemonogatari": a leading number of up to three digits and a dash
/// or dot, followed by a space.
fn strip_ordinal(name: &str) -> Option<&str> {
    let rest = name.trim_start_matches(|c: char| c.is_ascii_digit());
    let digits = name.len() - rest.len();
    if !(1..=3).contains(&digits) {
        return None;
    }
    let rest = rest.trim_start().strip_prefix(['-', '.'])?;
    let title = rest.strip_prefix(' ')?.trim();
    (!title.is_empty()).then_some(title)
}

fn scan_dir(dir: &Path, name: String, depth: usize, previous: &Previous, out: &mut Vec<FolderScan>) {
    let mut files = Vec::new();
    collect_videos(dir, false, 0, previous, &mut files);
    if files.is_empty() {
        // A pack or a category: its subfolders are the shows.
        if depth < MAX_NEST {
            let subs: Vec<PathBuf> = subdirs(dir).into_iter().filter(|s| !is_extras_subdir(s)).collect();
            // "01 - Bakemonogatari", "02 - Kizumonogatari": a pack that numbers its parts. The
            // number orders them and is no part of the title.
            let numbered = subs.len() >= 2 && subs.iter().all(|s| strip_ordinal(&name_of(s)).is_some());
            for sub in subs {
                // A show is named by its own folder ("Kaiju No. 8"), never by the category or
                // section folders above it (those are `FolderScan::category`). Only a bare
                // "Season 2" folder needs its parent to say which show it is.
                let own = name_of(&sub);
                let own = if numbered { strip_ordinal(&own).unwrap_or(&own).to_string() } else { own };
                let display = if crate::matcher::is_season_only(&own) { format!("{} / {own}", name_of(dir)) } else { own };
                scan_dir(&sub, display, depth + 1, previous, out);
            }
        }
        return;
    }
    let category = split_category(dir, &files);
    if category.is_some() || should_split_films(dir, &files, depth) {
        match category {
            Some(scans) => out.extend(scans),
            None => {
                for file in files {
                    if !file.parsed.extra && !crate::parse::is_promo_or_menu(&file.file_name) {
                        out.push(film_scan(file));
                    }
                }
            }
        }
        if depth < MAX_NEST {
            for sub in subdirs(dir) {
                if !is_extras_subdir(&sub) {
                    scan_dir(&sub, name_of(&sub), depth + 1, previous, out);
                }
            }
        }
        return;
    }
    // A show folder: what is in its subfolders is extra.
    for sub in subdirs(dir) {
        collect_videos(&sub, true, 1, previous, &mut files);
    }
    out.push(make_scan(dir.to_path_buf(), name, files));
}

/// One directory found by a name-only walk of search roots (no files read or parsed).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CandidateDir {
    pub path: PathBuf,
    pub name: String,
    pub parent_name: Option<String>,
    pub depth: usize,
}

/// Normalized key for comparing directory paths (case- and slash-insensitive on Windows,
/// without trailing separators except drive/filesystem roots).
pub(crate) fn dir_key(path: &Path) -> String {
    dir_key_for(&path.to_string_lossy(), cfg!(windows))
}

fn dir_key_for(s: &str, windows: bool) -> String {
    let mut key = if windows { strip_verbatim(s).replace('/', "\\").to_lowercase() } else { s.to_owned() };
    let min_len = if windows && key.as_bytes().get(1) == Some(&b':') { 3 } else { 1 };
    while key.len() > min_len && (key.ends_with('\\') || key.ends_with('/')) {
        key.pop();
    }
    key
}

/// `\\?\C:\Anime` (what `canonicalize` returns on Windows) as `C:\Anime`, and `\\?\UNC\srv\share`
/// as `\\srv\share`. Anything else is returned as is.
pub fn strip_verbatim(s: &str) -> std::borrow::Cow<'_, str> {
    if let Some(rest) = s.strip_prefix(r"\\?\UNC\") {
        return format!(r"\\{rest}").into();
    }
    match s.strip_prefix(r"\\?\") {
        Some(rest) if rest.as_bytes().get(1) == Some(&b':') => rest.into(),
        _ => s.into(),
    }
}

/// Whether `path` is `root` or inside it, comparing like the platform's file system does
/// (case-insensitive on Windows).
pub fn path_within(path: &Path, root: &Path) -> bool {
    within_for(&path.to_string_lossy(), &root.to_string_lossy(), cfg!(windows))
}

fn within_for(path: &str, root: &str, windows: bool) -> bool {
    let (p, r) = (dir_key_for(path, windows), dir_key_for(root, windows));
    if !windows {
        return Path::new(&p).starts_with(Path::new(&r));
    }
    p == r || p.strip_prefix(&r).is_some_and(|rest| r.ends_with('\\') || rest.starts_with('\\'))
}

/// Walks `roots` by directory name only, up to `MAX_NEST` levels deep, skipping hidden folders
/// and anything in `skip` (and their descendants). Does not read or parse any files.
pub fn list_candidate_dirs(roots: &[PathBuf], skip: &[PathBuf]) -> Vec<CandidateDir> {
    let skip_keys: HashSet<String> = skip.iter().map(|p| dir_key(p)).collect();
    let mut visited = HashSet::new();
    let mut out = Vec::new();
    for root in roots {
        if !root.is_dir() || skip_keys.contains(&dir_key(root)) {
            continue;
        }
        walk_candidate_dirs(root, None, 1, &skip_keys, &mut visited, &mut out);
    }
    out
}

fn walk_candidate_dirs(
    dir: &Path,
    parent_name: Option<String>,
    depth: usize,
    skip_keys: &HashSet<String>,
    visited: &mut HashSet<String>,
    out: &mut Vec<CandidateDir>,
) {
    for child in subdirs(dir) {
        let key = dir_key(&child);
        if skip_keys.contains(&key) {
            continue;
        }
        let name = name_of(&child);
        if visited.insert(key) {
            out.push(CandidateDir {
                path: child.clone(),
                name: name.clone(),
                parent_name: parent_name.clone(),
                depth,
            });
        }
        if depth < MAX_NEST {
            walk_candidate_dirs(&child, Some(name), depth + 1, skip_keys, visited, out);
        }
    }
}

/// Scans one folder (and, when it holds no direct videos, its subfolders up to `MAX_NEST`),
/// using `display_name` as its name when given.
pub fn scan_folder(dir: &Path, display_name: Option<&str>) -> Vec<FolderScan> {
    if !dir.is_dir() {
        return Vec::new();
    }
    let name = display_name.map(str::to_owned).unwrap_or_else(|| name_of(dir));
    let mut out = Vec::new();
    scan_dir(dir, name, 1, &Previous::new(), &mut out);
    out.sort_by(|a, b| a.path.cmp(&b.path));
    out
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
    fn windows_paths_compare_without_case_slashes_or_verbatim_prefix() {
        assert_eq!(strip_verbatim(r"\\?\C:\Anime"), r"C:\Anime");
        assert_eq!(strip_verbatim(r"\\?\UNC\nas\anime"), r"\\nas\anime");
        assert_eq!(strip_verbatim("/home/a"), "/home/a");
        assert_eq!(dir_key_for(r"\\?\D:/Anime\", true), r"d:\anime");
        assert_eq!(dir_key_for(r"D:\", true), r"d:\");
        assert!(within_for(r"D:\Anime\Show", r"d:\anime", true));
        assert!(within_for(r"D:\Anime", r"d:\ANIME\", true));
        assert!(within_for(r"D:\Anime", "d:\\", true));
        assert!(!within_for(r"D:\Anime2", r"D:\Anime", true));
        assert!(!within_for(r"E:\Anime", r"D:\Anime", true));
        assert!(!within_for("/a/Show", "/a/show", false));
        assert!(within_for("/a/show/x", "/a/show", false));
        assert!(!within_for("/a/showx", "/a/show", false));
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
    fn nested_shows_are_named_by_their_own_folder() {
        let dir = TempDir::new();
        touch(&dir.0.join("Seasonal").join("Dandadan").join("[SubsPlease] Dandadan - 01 (1080p).mkv"), 1);
        touch(&dir.0.join("Seasonal").join("Fall 2025").join("Kaiju No. 8").join("Kaiju No. 8 - 01.mkv"), 1);
        touch(&dir.0.join("Non seasonal").join("Cowboy Bebop").join("Cowboy Bebop - 01.mkv"), 1);
        touch(&dir.0.join("Seasonal").join("Frieren").join("Season 2").join("Frieren - 01.mkv"), 1);
        let scans = scan_library(&[dir.0.clone()]);
        let mut named: Vec<_> = scans.iter().map(|s| (s.name.as_str(), s.category.as_str())).collect();
        named.sort();
        assert_eq!(
            named,
            [
                ("Cowboy Bebop", "Non seasonal"),
                ("Dandadan", "Seasonal"),
                ("Frieren / Season 2", "Seasonal"),
                ("Kaiju No. 8", "Seasonal"),
            ]
        );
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
    fn a_folder_of_unrelated_films_is_one_show_per_film() {
        let dir = TempDir::new();
        let movies = dir.0.join("Movies");
        touch(&movies.join("[RAI] The Garden of Words (BDRip 1080p Hi10 FLAC) [19F46A7A].mkv"), 5);
        touch(&movies.join("[Okay-Subs] The Boy and the Heron (2023) (UHD BD 1108p) [CC33DF8A].mkv"), 6);
        touch(&movies.join("Josee.the.Tiger.and.the.Fish.2020.1080p.BluRay.Opus2.0.H.265-LYS1TH3A").join(
            "Josee.the.Tiger.and.the.Fish.2020.1080p.BluRay.Opus5.1.H.265-LYS1TH3A.mkv",
        ), 7);
        let scans = scan_library(&[dir.0.clone()]);
        let names: Vec<_> = scans.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(
            names,
            [
                "Josee.the.Tiger.and.the.Fish.2020.1080p.BluRay.Opus2.0.H.265-LYS1TH3A",
                "[Okay-Subs] The Boy and the Heron (2023) (UHD BD 1108p) [CC33DF8A]",
                "[RAI] The Garden of Words (BDRip 1080p Hi10 FLAC) [19F46A7A]",
            ]
        );
        let heron = &scans[1];
        assert_eq!(heron.path, movies.join("[Okay-Subs] The Boy and the Heron (2023) (UHD BD 1108p) [CC33DF8A].mkv"));
        assert_eq!(heron.files.len(), 1);
        assert!(!heron.files[0].in_subfolder);
        assert_eq!(heron.files[0].size, 6);
    }

    #[test]
    fn video_files_in_a_library_folder_are_films() {
        let dir = TempDir::new();
        touch(&dir.0.join("The Lord of the Rings The Two Towers (2002) Theatrical Cut [1080p x265 10bit FS76 Joy].mkv"), 1);
        touch(&dir.0.join("Yomi no Tsugai").join("[SubsPlease] Yomi no Tsugai - 03 (1080p) [C212B7B5].mkv"), 1);
        let scans = scan_library(&[dir.0.clone()]);
        assert_eq!(scans.len(), 2);
        assert!(scans[0].path.is_file());
        assert!(scans[0].is_single_file());
        assert_eq!(scans[0].containing_dir(), dir.0.as_path());
        assert!(!scans[1].is_single_file());
        assert_eq!(scans[1].containing_dir(), scans[1].path.as_path());
        assert_eq!(scans[0].files.len(), 1);
        assert_eq!(scans[1].name, "Yomi no Tsugai");
    }

    #[test]
    fn season_folders_two_levels_down_hold_their_own_episodes() {
        let dir = TempDir::new();
        let pack = dir.0.join("Series").join("Fire Force S01-S02 1080p Dual Audio BDRip 10 bits DD x265-EMBER");
        let s2 = pack.join("Fire Force S02 1080p Dual Audio BDRip 10 bits DD x265-EMBER");
        touch(&s2.join("Fire Force S02E01 1080p.mkv"), 1);
        touch(&s2.join("Fire Force S02E02 1080p.mkv"), 1);
        touch(&s2.join("Extras").join("Fire Force NCOP.mkv"), 1);
        let scans = scan_library(&[dir.0.clone()]);
        assert_eq!(scans.len(), 1);
        assert_eq!(scans[0].path, s2);
        assert_eq!(scans[0].files.iter().filter(|f| !f.in_subfolder).count(), 2);
        assert!(scans[0].name.ends_with("Fire Force S02 1080p Dual Audio BDRip 10 bits DD x265-EMBER"));
    }

    #[test]
    fn category_is_the_first_folder_between_the_root_and_the_show() {
        let dir = TempDir::new();
        let root = dir.0.join("Anime");
        touch(&root.join("Seasonal").join("Aoashi Season 2").join("[SubsPlease] Ao Ashi S2 - 01 (1080p) [6DCF3E95].mkv"), 1);
        touch(&root.join("Seasonal").join("Blue Box Season 2").join("Blue.Box.S02E01.1080p.NF.WEB-DL.mkv"), 1);
        touch(&root.join("Movies").join("[RAI] The Garden of Words (BDRip 1080p Hi10 FLAC) [19F46A7A].mkv"), 5);
        touch(&root.join("Movies").join("[Okay-Subs] The Boy and the Heron (2023) (UHD BD 1108p) [CC33DF8A].mkv"), 6);
        let s2 = root.join("Series").join("Fire Force S01-S02 1080p Dual Audio BDRip").join("Fire Force S02 1080p BDRip");
        touch(&s2.join("Fire Force S02E01 1080p.mkv"), 1);
        touch(&root.join("Series").join("Frieren").join("Frieren - 01.mkv"), 1);
        touch(&root.join("Grand Blue Dreaming Season 3").join("Grand Blue - 01.mkv"), 1);
        touch(&root.join("Your Name (2016) [1080p].mkv"), 9);
        let scans = scan_library(&[root.clone()]);
        let cat = |needle: &str| {
            let s = scans.iter().find(|s| s.name.contains(needle)).unwrap_or_else(|| panic!("no {needle}"));
            s.category.clone()
        };
        assert_eq!(cat("Aoashi"), "Seasonal");
        assert_eq!(cat("Blue Box"), "Seasonal");
        assert_eq!(cat("Garden of Words"), "Movies");
        assert_eq!(cat("Boy and the Heron"), "Movies");
        assert_eq!(cat("Fire Force S02"), "Series");
        assert_eq!(cat("Frieren"), "Series");
        assert_eq!(cat("Grand Blue"), "");
        assert_eq!(cat("Your Name"), "");
        assert_eq!(category_of(&root, &root.join("Show")), "");
        assert_eq!(category_of(&root, &root.join("A").join("B").join("C")), "A");
        assert_eq!(category_of(&root, Path::new("/elsewhere/Show")), "");
    }

    #[test]
    fn one_title_with_odd_numbering_stays_one_show() {
        let dir = TempDir::new();
        let show = dir.0.join("[Okay-Subs] Uma Musume Pretty Derby - BNW no Chikai (BD 1080p)");
        for n in 1..=3 {
            touch(&show.join(format!("[Okay-Subs] Uma Musume Pretty Derby - S00E0{n} (BD 1080p) [276A20D{n}].mkv")), 1);
        }
        let scans = scan_library(&[dir.0.clone()]);
        assert_eq!(scans.len(), 1);
        assert_eq!(scans[0].files.len(), 3);
    }

    #[test]
    fn missing_root_is_ignored() {
        assert!(scan_library(&[PathBuf::from("/definitely/not/here")]).is_empty());
    }

    #[test]
    fn candidate_walk_skips_library_and_hidden_and_stops_at_depth_4() {
        let root = TempDir::new();
        let seasonal = root.0.join("Seasonal");
        let series = root.0.join("Series");
        touch(&seasonal.join("Frieren").join("Frieren - 01.mkv"), 1);
        touch(&series.join("Nichijou (2011) [BD 1080p]").join("Nichijou - 01.mkv"), 1);
        std::fs::create_dir_all(root.0.join(".hidden").join("Secret")).unwrap();
        // Depth 1: d1, 2: d2, 3: d3, 4: d4, 5: d5 (too deep).
        std::fs::create_dir_all(root.0.join("d1").join("d2").join("d3").join("d4").join("d5")).unwrap();

        let candidates = list_candidate_dirs(&[root.0.clone()], std::slice::from_ref(&seasonal));
        let names: Vec<_> = candidates.iter().map(|c| c.name.as_str()).collect();
        assert!(names.contains(&"Series"));
        assert!(names.contains(&"Nichijou (2011) [BD 1080p]"));
        assert!(names.contains(&"d4"));
        assert!(!names.contains(&"d5"));
        assert!(!names.contains(&"Seasonal"));
        assert!(!names.contains(&"Frieren"));
        assert!(!names.contains(&".hidden"));
        assert!(!names.contains(&"Secret"));

        let nichijou = candidates
            .iter()
            .find(|c| c.name == "Nichijou (2011) [BD 1080p]")
            .unwrap();
        assert_eq!(nichijou.parent_name.as_deref(), Some("Series"));
        assert_eq!(nichijou.depth, 2);

        let top = candidates.iter().find(|c| c.name == "Series").unwrap();
        assert_eq!(top.parent_name, None);
        assert_eq!(top.depth, 1);
    }

    #[test]
    fn scan_folder_reads_one_show_with_display_name() {
        let root = TempDir::new();
        let s2 = root.0.join("Ao Ashi").join("Season 2");
        touch(&s2.join("[SubsPlease] Ao Ashi S2 - 01 (1080p).mkv"), 10);
        let scans = scan_folder(&s2, Some("Ao Ashi / Season 2"));
        assert_eq!(scans.len(), 1);
        assert_eq!(scans[0].name, "Ao Ashi / Season 2");
        assert_eq!(scans[0].files.len(), 1);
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
            // A film (with an extra or two) has no numbers; a series numbers its episodes, with at
            // most a film or an extra beside them.
            let unnumbered = s.files.iter().filter(|f| f.parsed.episode.is_none() && !f.parsed.extra).count();
            assert!(unnumbered <= 2, "{}", s.name);
        }
    }

    #[test]
    fn specials_and_extras_beside_season_folders_are_not_shows() {
        let dir = TempDir::new();
        let show = dir.0.join("Some Show");
        for season in ["Season 1", "Season 2"] {
            touch(&show.join(season).join("Some Show - 01.mkv"), 1);
            touch(&show.join(season).join("Some Show - 02.mkv"), 1);
        }
        touch(&show.join("Season 1").join("Some Show - NCOP.mkv"), 1);
        touch(&show.join("Specials").join("Some Show - S00E01.mkv"), 1);
        touch(&show.join("Extras").join("Some Show - NCED.mkv"), 1);
        touch(&show.join("Extras").join("Some Show - PV 1.mkv"), 1);
        touch(&show.join("NCOP").join("Some Show - NCOP 1.mkv"), 1);
        touch(&show.join("Menu").join("Menu.mkv"), 1);
        let scans = scan_library(&[dir.0.clone()]);
        let names: Vec<_> = scans.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Some Show / Season 1", "Some Show / Season 2"]);
        // The opening in the season folder is a file of that season, kept apart from its episodes.
        let numbered = scans[0].files.iter().filter(|f| f.parsed.episode.is_some()).count();
        assert_eq!((numbered, scans[0].files.len()), (2, 3));
    }

    #[test]
    fn loose_episodes_of_one_show_in_a_library_folder_are_one_show() {
        let dir = TempDir::new();
        for ep in ["01", "02", "03"] {
            touch(&dir.0.join(format!("[SubsPlease] Dandadan - {ep} (1080p) [ABCD1234].mkv")), 1);
        }
        touch(&dir.0.join("[SubsPlease] Dandadan S2 - 01 (1080p) [ABCD1234].mkv"), 1);
        touch(&dir.0.join("[SubsPlease] Dandadan S2 - 02 (1080p) [ABCD1234].mkv"), 1);
        touch(&dir.0.join("[SubsPlease] Frieren - 07 (1080p) [ABCD1234].mkv"), 1);
        touch(&dir.0.join("Your Name (2016).mkv"), 1);
        touch(&dir.0.join("[Group] Dandadan - NCOP.mkv"), 1);
        let scans = scan_library(std::slice::from_ref(&dir.0));
        let mut summary: Vec<_> = scans.iter().map(|s| (s.name.as_str(), s.files.len())).collect();
        summary.sort();
        assert_eq!(
            summary,
            [
                ("Dandadan", 3),
                ("Dandadan S2", 2),
                ("Your Name (2016)", 1),
                ("[Group] Dandadan - NCOP", 1),
                // A lone episode stays a show of its own, named by its file.
                ("[SubsPlease] Frieren - 07 (1080p) [ABCD1234]", 1),
            ]
        );
        // The group is keyed by its first episode's file, and "open folder" goes to the library.
        let dandadan = scans.iter().find(|s| s.name == "Dandadan").unwrap();
        assert_eq!(dandadan.path, dir.0.join("[SubsPlease] Dandadan - 01 (1080p) [ABCD1234].mkv"));
        assert_eq!(dandadan.containing_dir(), dir.0.as_path());
    }

    #[test]
    fn a_category_folder_of_loose_episodes_is_split_by_show() {
        let dir = TempDir::new();
        let seasonal = dir.0.join("Seasonal");
        for show in ["Dandadan", "Frieren", "Kaiju No. 8"] {
            for ep in ["01", "02"] {
                touch(&seasonal.join(format!("[SubsPlease] {show} - {ep} (1080p).mkv")), 1);
            }
        }
        touch(&seasonal.join("Orv").join("Orv - 01.mkv"), 1);
        let scans = scan_library(std::slice::from_ref(&dir.0));
        let mut names: Vec<_> = scans.iter().map(|s| (s.name.as_str(), s.files.len(), s.category.as_str())).collect();
        names.sort();
        assert_eq!(
            names,
            [("Dandadan", 2, "Seasonal"), ("Frieren", 2, "Seasonal"), ("Kaiju No. 8", 2, "Seasonal"), ("Orv", 1, "Seasonal")]
        );

        // A show folder whose files spell the title two ways stays one show.
        let dir = TempDir::new();
        let show = dir.0.join("Frieren");
        touch(&show.join("[SubsPlease] Sousou no Frieren - 01 (1080p).mkv"), 1);
        touch(&show.join("[SubsPlease] Frieren - 02 (1080p).mkv"), 1);
        touch(&show.join("Frieren - 03.mkv"), 1);
        touch(&show.join("Frieren Beyond Journeys End - 04.mkv"), 1);
        assert_eq!(scan_library(std::slice::from_ref(&dir.0)).len(), 1);
    }

    #[test]
    fn movies_folder_splits_loose_films_and_subfolders() {
        let dir = TempDir::new();
        let movies = dir.0.join("Movies");
        // Case 1: 1 loose film + subfolders holding their own shows.
        touch(&movies.join("Your Name (2016) [1080p].mkv"), 1);
        touch(&movies.join("Spirited Away").join("Spirited Away (2001).mkv"), 1);
        touch(&movies.join("Madoka Magica").join("Madoka Magica Movie 3.mkv"), 1);
        let scans = scan_library(std::slice::from_ref(&dir.0));
        let names: Vec<_> = scans.iter().map(|s| s.name.as_str()).collect();
        assert_eq!(names, ["Madoka Magica", "Spirited Away", "Your Name (2016) [1080p]"]);
        assert!(scans.iter().all(|s| s.category == "Movies"));

        // Case 2: multiple loose films including OVA, "(DTS-HD MA 5.1)", Evangelion 2.22, Movie 3.
        let dir2 = TempDir::new();
        let movies2 = dir2.0.join("Movies");
        touch(&movies2.join("Madoka Magica Movie 3.mkv"), 1);
        touch(&movies2.join("Evangelion 2.22 (DTS-HD MA 5.1).mkv"), 1);
        touch(&movies2.join("ReZero - Memory Snow OVA.mkv"), 1);
        let scans2 = scan_library(std::slice::from_ref(&dir2.0));
        assert_eq!(scans2.len(), 3);
        assert!(scans2.iter().all(|s| s.is_single_file()));

        // Case 3: a single film folder with an Extras subfolder stays one show.
        let dir3 = TempDir::new();
        let film_dir = dir3.0.join("Your Name (2016)");
        touch(&film_dir.join("Your Name (2016).mkv"), 1);
        touch(&film_dir.join("Extras").join("Trailer.mkv"), 1);
        let scans3 = scan_library(std::slice::from_ref(&dir3.0));
        assert_eq!(scans3.len(), 1);
        assert_eq!(scans3[0].path, film_dir);
        assert_eq!(scans3[0].files.len(), 2);
        assert_eq!(scans3[0].files.iter().filter(|f| f.in_subfolder).count(), 1);
        assert_eq!(scans3[0].files.iter().filter(|f| !f.in_subfolder).count(), 1);
    }

    #[test]
    fn a_pack_that_numbers_its_parts_names_them_without_the_number() {
        let dir = TempDir::new();
        let pack = dir.0.join("[MTBB] Monogatari Series (BD 1080p)");
        touch(&pack.join("04 - Nekomonogatari (Black)/[MTBB] Nekomonogatari (Black) - 01v2 [9AD4CBD1].mkv"), 1);
        touch(&pack.join("13 - Owarimonogatari S1/[MTBB] Owarimonogatari S1 - 01 [03068297].mkv"), 1);
        touch(&pack.join("hueg5ujz8qc51.png"), 1);
        let names: Vec<_> = scan_library(&[dir.0.clone()]).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["Nekomonogatari (Black)", "Owarimonogatari S1"]);
        assert_eq!(strip_ordinal("01 - Bakemonogatari"), Some("Bakemonogatari"));
        assert_eq!(strip_ordinal("86 - Eighty Six"), Some("Eighty Six"));
        assert_eq!(strip_ordinal("86 Eighty Six"), None);
        assert_eq!(strip_ordinal("2001-A Space Odyssey"), None);
        // One numbered folder among others is not a numbered pack.
        let lone = dir.0.join("Lone");
        touch(&lone.join("01 - Part/[G] Lone - 01.mkv"), 1);
        touch(&lone.join("Sequel/[G] Lone Sequel - 01.mkv"), 1);
        let names: Vec<_> = scan_folder(&lone, None).into_iter().map(|s| s.name).collect();
        assert_eq!(names, ["01 - Part", "Sequel"]);
    }

    #[test]
    fn rescan_reuses_only_unchanged_files_and_reclassifies_specials() {
        let dir = TempDir::new();
        let roots = std::slice::from_ref(&dir.0);
        let show = dir.0.join("Show");
        touch(&show.join("Show S00E01.mkv"), 1);
        let first = scan_library(roots);
        assert_eq!(first[0].files[0].parsed.episode, Some(1));
        let regular = show.join("Show S01E01.mkv");
        touch(&regular, 2);
        let second = rescan_library(roots, &first);
        assert_eq!(second, scan_library(roots));
        assert!(second[0].files[1].parsed.extra);
        let third = rescan_library(roots, &second);
        assert!(Arc::ptr_eq(&second[0].files[0], &third[0].files[0]));
        touch(&regular, 3);
        let fourth = rescan_library(roots, &third);
        assert_eq!(fourth[0].files[0].size, 3);
        std::fs::remove_file(regular).unwrap();
        assert_eq!(rescan_library(roots, &fourth), first);
    }

    #[test]
    fn a_folder_of_season_zero_files_holds_their_episodes() {
        let dir = TempDir::new();
        let ova = dir.0.join("[Okay-Subs] Uma Musume Pretty Derby - BNW no Chikai (BD 1080p)");
        for n in 1..=3 {
            touch(&ova.join(format!("[Okay-Subs] Uma Musume Pretty Derby - S00E0{n} (BD 1080p) [276A20D2].mkv")), 1);
        }
        let scans = scan_library(&[dir.0.clone()]);
        let eps: Vec<_> = scans[0].files.iter().map(|f| (f.parsed.episode, f.parsed.extra)).collect();
        assert_eq!(eps, [(Some(1), false), (Some(2), false), (Some(3), false)]);

        // Beside the show's own episodes they stay extras.
        let show = dir.0.join("Show");
        touch(&show.join("Show - S01E01.mkv"), 1);
        touch(&show.join("Show - S00E01.mkv"), 1);
        let scan = &scan_folder(&show, None)[0];
        assert_eq!(scan.files.iter().filter(|f| f.parsed.extra).count(), 1);
    }
}
