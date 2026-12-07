//! Reading and writing `user.json` and `cache.json`.
//!
//! Writes go to `<file>.tmp` and are renamed over the real file, so a crash never leaves half a
//! file. A file that does not parse is moved to `<file>.corrupt` (never deleted) and the default
//! is used, so a bad file cannot stop the app from starting.

use std::ffi::OsString;
use std::io::Write;
use std::path::{Path, PathBuf};

use serde::Serialize;
use serde::de::DeserializeOwned;

use crate::model::{Cache, UserData};
use crate::paths;

fn with_suffix(path: &Path, suffix: &str) -> PathBuf {
    let mut name: OsString = path.file_name().map(OsString::from).unwrap_or_default();
    name.push(suffix);
    path.with_file_name(name)
}

/// Reads a JSON file. Missing: the default. Unreadable or corrupt: a warning, the file moved
/// aside to `<file>.corrupt`, and the default.
pub fn load_json<T: DeserializeOwned + Default>(path: &Path) -> T {
    let bytes = match std::fs::read(path) {
        Ok(b) => b,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return T::default(),
        Err(e) => {
            log::warn!("cannot read {}: {e}", path.display());
            return T::default();
        }
    };
    match serde_json::from_slice(&bytes) {
        Ok(v) => v,
        Err(e) => {
            let aside = with_suffix(path, ".corrupt");
            log::warn!("{} is corrupt ({e}); moving it to {}", path.display(), aside.display());
            if let Err(e) = std::fs::rename(path, &aside) {
                log::warn!("cannot move {} aside: {e}", path.display());
            }
            T::default()
        }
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

/// `rename` that replaces an existing target. On Windows (MoveFileEx with replace) it fails with
/// "access denied" or "sharing violation" while an antivirus scanner, the search indexer or a
/// backup tool has the target open for a moment, so it is retried a few times.
pub fn replace_file(from: &Path, to: &Path) -> std::io::Result<()> {
    let mut tries = 0;
    loop {
        match std::fs::rename(from, to) {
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

pub fn load_user_from(path: &Path) -> UserData {
    load_json(path)
}

pub fn save_user_to(path: &Path, user: &UserData) -> anyhow::Result<()> {
    save_json(path, user)
}

pub fn load_cache_from(path: &Path) -> Cache {
    load_json(path)
}

pub fn save_cache_to(path: &Path, cache: &Cache) -> anyhow::Result<()> {
    save_json(path, cache)
}

pub fn load_user() -> UserData {
    load_user_from(&paths::user_file())
}

pub fn save_user(user: &UserData) -> anyhow::Result<()> {
    save_user_to(&paths::user_file(), user)
}

pub fn load_cache() -> Cache {
    load_cache_from(&paths::cache_file())
}

pub fn save_cache(cache: &Cache) -> anyhow::Result<()> {
    save_cache_to(&paths::cache_file(), cache)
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
    use crate::model::{FolderLink, LocalProgress, ListEntry, ListStatus};

    #[test]
    fn missing_file_gives_default() {
        let dir = TempDir::new();
        assert_eq!(load_user_from(&dir.0.join("user.json")), UserData::default());
    }

    #[test]
    fn settings_saved_before_after_play_still_load() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        std::fs::write(&path, r#"{"settings":{"anilist_user":"me"}}"#).unwrap();
        let settings = load_user_from(&path).settings;
        assert_eq!(settings.anilist_user, "me");
        assert_eq!(settings.after_play, crate::model::AfterPlay::Stay);
    }

    #[test]
    fn the_old_minimise_setting_loads_as_stay() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        std::fs::write(&path, r#"{"settings":{"anilist_user":"me","after_play":"Minimize"}}"#).unwrap();
        let settings = load_user_from(&path).settings;
        assert_eq!(settings.anilist_user, "me");
        assert_eq!(settings.after_play, crate::model::AfterPlay::Stay);
    }

    #[test]
    fn a_link_with_the_old_remembered_offset_still_loads() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        std::fs::write(&path, r#"{"links":{"/a/b":{"media_id":7,"manual":false,"offset":null,"auto_offset":-3}}}"#)
            .unwrap();
        let link = &load_user_from(&path).links["/a/b"];
        assert_eq!((link.media_id, link.seen), (Some(7), None));
        assert!(!dir.0.join("user.json.bad").exists());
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
        save_user_to(&path, &user).unwrap();
        assert!(!with_suffix(&path, ".tmp").exists());
        assert_eq!(load_user_from(&path), user);
    }

    #[test]
    fn cache_round_trip_and_overwrite() {
        let dir = TempDir::new();
        let path = dir.0.join("cache.json");
        let mut cache = Cache::default();
        cache.list.push(ListEntry { media_id: 1, status: ListStatus::Current, progress: 2, updated_at: 5 });
        save_cache_to(&path, &cache).unwrap();
        cache.list_user = "x".into();
        save_cache_to(&path, &cache).unwrap();
        let back = load_cache_from(&path);
        assert_eq!(back.list, cache.list);
        assert_eq!(back.list_user, "x");
    }

    #[test]
    fn corrupt_file_is_moved_aside() {
        let dir = TempDir::new();
        let path = dir.0.join("user.json");
        std::fs::write(&path, "{ not json").unwrap();
        assert_eq!(load_user_from(&path), UserData::default());
        assert!(!path.exists());
        assert_eq!(std::fs::read_to_string(dir.0.join("user.json.corrupt")).unwrap(), "{ not json");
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
        let loaded = load_user_from(&path);
        assert_eq!(loaded.settings.library_dirs, vec![PathBuf::from("/tmp/Seasonal")]);
        assert!(loaded.settings.search_roots.is_empty());
        assert_eq!(loaded.settings.anilist_user, "me");
    }
}
