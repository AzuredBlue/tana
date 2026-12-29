//! Reading and writing `user.json` and `cache.json`.
//!
//! Writes go to `<file>.tmp` and are renamed over the real file, so a crash never leaves half a
//! file. A file that does not parse is moved to `<file>.corrupt` (never deleted) and the default
//! is used, so a bad file cannot stop the app from starting.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::model::Cache;

/// How long a new window waits for one that is just closing (its window stays up to 2 s).
const LOCK_GRACE: Duration = if cfg!(test) { Duration::from_millis(200) } else { Duration::from_millis(2500) };
/// How long it waits for one marked by [`mark_closing`]: as long as that process may go on.
const LOCK_CLOSING: Duration = Duration::from_secs(32);

/// [`lock_user`], waiting for a window that is closing. `None` when another one stays open.
pub(crate) fn wait_lock_user(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    let closing = with_suffix(path, ".closing");
    let start = Instant::now();
    loop {
        if let Some(file) = lock_user(path)? {
            let _ = std::fs::remove_file(&closing);
            return Ok(Some(file));
        }
        let wait = if closing.exists() { LOCK_CLOSING } else { LOCK_GRACE };
        if start.elapsed() >= wait {
            return Ok(None);
        }
        std::thread::sleep(Duration::from_millis(20));
    }
}

/// Says that the window holding the lock is closed and only its last save is left.
pub(crate) fn mark_closing(path: &Path) {
    let _ = std::fs::write(with_suffix(path, ".closing"), "");
}

fn lock_user(path: &Path) -> std::io::Result<Option<std::fs::File>> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let file = std::fs::File::options()
        .create(true)
        .truncate(false)
        .write(true)
        .open(with_suffix(path, ".lock"))?;
    match file.try_lock() {
        Ok(()) => Ok(Some(file)),
        Err(std::fs::TryLockError::WouldBlock) => Ok(None),
        Err(std::fs::TryLockError::Error(e)) => Err(e),
    }
}

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.file_name().map(OsString::from).unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

/// Reads a JSON file. Missing: the default. Corrupt: a warning, the file moved aside to
/// `<file>.corrupt`, and the default. An error means the file is still there and may be good:
/// it must not be overwritten (see [`move_unread_aside`]).
pub fn try_load_json<T: DeserializeOwned + Default>(path: &Path) -> std::io::Result<T> {
    let bytes = match retry_transient(|| std::fs::read(path)) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(T::default()),
        Err(e) => return Err(e),
    };
    match serde_json::from_slice(&bytes) {
        Ok(v) => Ok(v),
        Err(e) => {
            let aside = recovery_path(path, ".corrupt")?;
            log::warn!("{} is corrupt ({e}); moving it to {}", path.display(), aside.display());
            replace_file(path, &aside)?;
            Ok(T::default())
        }
    }
}

/// [`try_load_json`], with the default for a file that cannot be read.
pub fn load_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    try_load_json(path).unwrap_or_else(|e| {
        log::warn!("cannot read {}: {e}", path.display());
        T::default()
    })
}

/// A previous recovery copy may be the only copy of the user's choices.
fn recovery_path(path: &Path, suffix: &str) -> std::io::Result<PathBuf> {
    let base = with_suffix(path, suffix);
    let mut candidate = base.clone();
    let mut n = 0;
    loop {
        match candidate.symlink_metadata() {
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(candidate),
            Err(e) => return Err(e),
            Ok(_) => {
                n += 1;
                candidate = with_suffix(&base, &format!(".{n}"));
            }
        }
    }
}

/// Moves a file that could not be read to `<file>.unreadable`, before a new one takes its place.
pub fn move_unread_aside(path: &Path) -> std::io::Result<()> {
    match replace_file(path, &recovery_path(path, ".unreadable")?) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(()),
        other => other,
    }
}

/// Writes JSON atomically: temp file in the same folder, flushed, then renamed over the target.
pub fn save_json<T: Serialize>(path: &Path, value: &T) -> anyhow::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = with_suffix(path, ".tmp");
    let json = serde_json::to_vec_pretty(value)?;
    let mut file = std::fs::File::create(&tmp)?;
    file.write_all(&json)?;
    file.sync_all()?;
    drop(file);
    replace_file(&tmp, path)?;
    Ok(())
}

/// Writes `bytes` through a temp file and a rename, creating the folder. There is no flush to the
/// disk: for files that can be made again, unlike [`save_json`]'s.
pub fn write_atomic(path: &Path, bytes: &[u8]) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        std::fs::create_dir_all(dir)?;
    }
    let tmp = with_suffix(path, ".tmp");
    std::fs::write(&tmp, bytes)?;
    replace_file(&tmp, path)
}

/// `rename` that replaces an existing target (on Windows, MoveFileEx with replace).
pub fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    retry_transient(|| std::fs::rename(from, to))
}

/// On Windows a file fails with "access denied" or "sharing violation" while an antivirus
/// scanner, the search indexer or a backup tool has it open for a moment, so `f` is retried a few
/// times.
fn retry_transient<T>(mut f: impl FnMut() -> std::io::Result<T>) -> std::io::Result<T> {
    let mut tries = 0;
    loop {
        match f() {
            Err(e) if cfg!(windows) && tries < 8 && is_transient(&e) => {
                tries += 1;
                std::thread::sleep(std::time::Duration::from_millis(15 * tries));
            }
            other => return other,
        }
    }
}

/// Windows codes: 5 access denied, 32 sharing violation, 33 lock violation.
fn is_transient(e: &std::io::Error) -> bool {
    e.kind() == std::io::ErrorKind::PermissionDenied || matches!(e.raw_os_error(), Some(5 | 32 | 33))
}

/// How long after its last use the cache leaves the memory.
const PARK_AFTER: Duration = Duration::from_secs(3);

/// The AniList cache, in memory only while it is used. It holds the user's whole list with its
/// titles and descriptions (about 4 KB of heap per entry), and between syncs only the shows on the
/// shelf are needed, which the shelf has. So the engine parks it when idle and it is read again
/// (a few milliseconds) by the next access.
pub(crate) struct ParkedCache {
    file: PathBuf,
    /// `None` while parked.
    held: Option<Cache>,
    /// The file has everything `held` has.
    saved: bool,
    used: Instant,
    list_synced_at: i64,
    media_refreshed_at: i64,
}

impl ParkedCache {
    pub fn load(file: &Path) -> Self {
        let mut cache = Self { file: file.to_path_buf(), held: None, saved: true, used: Instant::now(), list_synced_at: 0, media_refreshed_at: 0 };
        cache.get();
        cache
    }

    pub fn get(&mut self) -> &Cache {
        self.used = Instant::now();
        self.held.get_or_insert_with(|| load_json::<Cache>(&self.file))
    }

    /// The cache to change. It then stays in memory until [`Self::save`].
    pub fn edit(&mut self) -> &mut Cache {
        (self.used, self.saved) = (Instant::now(), false);
        self.held.get_or_insert_with(|| load_json::<Cache>(&self.file))
    }

    pub fn list_synced_at(&self) -> i64 {
        self.held.as_ref().map_or(self.list_synced_at, |c| c.list_synced_at)
    }

    pub fn media_refreshed_at(&self) -> i64 {
        self.held.as_ref().map_or(self.media_refreshed_at, |c| c.media_refreshed_at)
    }

    /// Writes what changed. When it fails the cache stays in memory.
    pub fn save(&mut self) -> anyhow::Result<()> {
        if let Some(cache) = self.held.as_ref().filter(|_| !self.saved) {
            save_json(&self.file, cache)?;
            self.saved = true;
        }
        Ok(())
    }

    /// When [`Self::park`] may free the cache: some time after its last use. `None` while parked,
    /// or while it has changes the file does not.
    pub fn park_due(&self) -> Option<Instant> {
        (self.held.is_some() && self.saved).then(|| self.used + PARK_AFTER)
    }

    /// Frees the cache if it is due. True when it did.
    pub fn park(&mut self, now: Instant) -> bool {
        let due = self.park_due().is_some_and(|at| at <= now);
        if due {
            self.remember_times();
            self.held = None;
        }
        due
    }

    fn remember_times(&mut self) {
        if let Some(c) = &self.held {
            (self.list_synced_at, self.media_refreshed_at) = (c.list_synced_at, c.media_refreshed_at);
        }
    }
}

#[cfg(test)]
pub(crate) mod testutil {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicU32, Ordering};

    /// A fresh empty folder under the system temp dir, removed on drop.
    pub struct TempDir(pub PathBuf);

    impl TempDir {
        pub fn new() -> Self {
            static N: AtomicU32 = AtomicU32::new(0);
            let dir = std::env::temp_dir().join(format!(
                "tana-test-{}-{}",
                std::process::id(),
                N.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = std::fs::remove_dir_all(&dir);
            std::fs::create_dir_all(&dir).unwrap();
            Self(dir)
        }
    }

    impl Drop for TempDir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::testutil::TempDir;
    use super::*;
    use crate::model::{FolderLink, LocalProgress, ListEntry, ListStatus, UserData};

    #[test]
    fn a_parked_cache_comes_back_and_unsaved_changes_are_never_dropped() {
        let dir = TempDir::new();
        let file = dir.0.join("cache.json");
        let mut cache = ParkedCache::load(&file);
        cache.edit().list_synced_at = 7;
        cache.edit().searches.insert("frieren".into(), vec![1]);
        let later = Instant::now() + 2 * PARK_AFTER;
        cache.park(later);
        assert!(cache.park_due().is_none() && cache.held.is_some(), "not in the file yet");

        cache.save().unwrap();
        cache.park(Instant::now());
        assert!(cache.held.is_some(), "just used");
        cache.park(later);
        assert!(cache.held.is_none());
        assert_eq!(cache.list_synced_at(), 7, "known without reading the file");
        assert!(cache.held.is_none());
        assert_eq!(cache.get().searches["frieren"], [1]);
    }

    #[test]
    fn missing_file_gives_default() {
        let dir = TempDir::new();
        assert_eq!(load_json::<UserData>(&dir.0.join("user.json")), UserData::default());
    }

    #[test]
    fn the_old_minimise_setting_loads_as_stay() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        std::fs::write(&path, r#"{"settings":{"anilist_user":"me","after_play":"Minimize"}}"#).unwrap();
        let settings = load_json::<UserData>(&path).settings;
        assert_eq!(settings.anilist_user, "me");
        assert_eq!(settings.after_play, crate::model::AfterPlay::Stay);
    }

    #[test]
    fn a_link_with_the_old_remembered_offset_still_loads() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        std::fs::write(&path, r#"{"links":{"/a/b":{"media_id":7,"manual":false,"offset":null,"auto_offset":-3}}}"#)
            .unwrap();
        let link = &load_json::<UserData>(&path).links["/a/b"];
        assert_eq!((link.media_id, link.seen), (Some(7), None));
    }

    #[test]
    fn user_round_trip() {
        let dir = TempDir::new();
        let path = dir.0.join("sub").join("user.json");
        let mut user = UserData::default();
        user.settings.anilist_user = "someone".into();
        user.links.insert(
            "/a/b".into(),
            FolderLink { media_id: Some(7), manual: true, offset: Some(-24), ..Default::default() },
        );
        user.progress.insert("anilist:7".into(), LocalProgress { episode: 3, at: 99 });
        save_json(&path, &user).unwrap();
        assert!(!with_suffix(&path, ".tmp").exists());
        assert_eq!(load_json::<UserData>(&path), user);
    }

    #[test]
    fn cache_round_trip_and_overwrite() {
        let dir = TempDir::new();
        let path = dir.0.join("cache.json");
        let mut cache = Cache::default();
        cache.list.push(ListEntry { media_id: 1, status: ListStatus::Current, progress: 2, updated_at: 5 });
        save_json(&path, &cache).unwrap();
        cache.list_user = "x".into();
        save_json(&path, &cache).unwrap();
        let back = load_json::<Cache>(&path);
        assert_eq!(back.list, cache.list);
        assert_eq!(back.list_user, "x");
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load_json::<UserData>(&path), UserData::default());
        assert!(!path.exists());
        assert_eq!(std::fs::read_to_string(dir.0.join("user.json.corrupt")).unwrap(), "{ not json");
    }

    #[test]
    fn a_second_bad_read_keeps_the_first_recovery_copy() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        for suffix in [".corrupt", ".unreadable"] {
            for bytes in [r#"{"progress":{"anilist:1":{"episode":7,"at":4}}"#, "{"] {
                std::fs::write(&path, bytes).unwrap();
                if suffix == ".corrupt" {
                    try_load_json::<UserData>(&path).unwrap();
                } else {
                    move_unread_aside(&path).unwrap();
                }
            }
            assert!(std::fs::read_to_string(with_suffix(&path, suffix)).unwrap().contains("anilist:1"));
            assert_eq!(std::fs::read_to_string(with_suffix(&path, &format!("{suffix}.1"))).unwrap(), "{");
        }
    }

    #[test]
    fn a_file_that_cannot_be_read_is_an_error_and_is_kept() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        assert_eq!(try_load_json::<UserData>(&path).unwrap(), UserData::default(), "missing is no error");
        move_unread_aside(&path).unwrap();
        // A folder in its place: reading fails with something other than "not found".
        std::fs::create_dir(&path).unwrap();
        assert!(try_load_json::<UserData>(&path).is_err());
        assert!(path.exists());
        move_unread_aside(&path).unwrap();
        assert!(!path.exists() && dir.0.join("user.json.unreadable").exists());
    }

    #[test]
    fn old_settings_without_search_roots_load() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        std::fs::write(
            &path,
            r#"{"settings":{"library_dirs":["/tmp/Seasonal"],"anilist_user":"me"}}"#,
        )
        .unwrap();
        let loaded = load_json::<UserData>(&path);
        assert_eq!(loaded.settings.library_dirs, vec![PathBuf::from("/tmp/Seasonal")]);
        assert!(loaded.settings.search_roots.is_empty());
        assert_eq!(loaded.settings.anilist_user, "me");
    }
}
