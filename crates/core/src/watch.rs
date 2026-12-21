//! Watches the library folders and says when something changed.

use std::path::PathBuf;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, RecvTimeoutError};
use std::time::{Duration, Instant};

use anyhow::{Context, Result};
use notify::{Event, EventKind, RecommendedWatcher, RecursiveMode, Watcher};

/// Quiet time before the callback fires, and the longest it waits during a steady stream.
const DEBOUNCE: Duration = Duration::from_millis(1500);

/// Watches folders recursively and calls `on_change` after changes settle. Dropping it stops
/// the watching and the debounce thread.
pub struct LibraryWatcher {
    // Held for its Drop: dropping the watcher drops the channel sender, which ends the thread.
    _watcher: RecommendedWatcher,
}

impl LibraryWatcher {
    /// Watches each root that exists (others are skipped with a warning). `on_change` runs on
    /// the debounce thread, once after 1.5 s of quiet and at most every 1.5 s during a long copy.
    pub fn new(roots: &[PathBuf], on_change: impl Fn() + Send + 'static) -> Result<Self> {
        let (tx, rx) = mpsc::channel::<Change>();
        // Set while a content change waits for its callback. A download writes hundreds of times a
        // second; only the first write has to wake the debounce thread.
        let written = Arc::new(AtomicBool::new(false));
        let seen = written.clone();
        let mut watcher = notify::recommended_watcher(move |event| {
            let change = classify(&event);
            if change == Change::Ignore || (change == Change::Content && seen.swap(true, Ordering::AcqRel)) {
                return;
            }
            let _ = tx.send(change);
        })
        .context("starting the file watcher")?;
        for root in roots {
            if !root.is_dir() {
                log::warn!("not watching {}: it is not a folder that exists", root.display());
                continue;
            }
            if let Err(e) = watcher.watch(root, RecursiveMode::Recursive) {
                log::warn!("could not watch {}: {e}", root.display());
            }
        }
        std::thread::Builder::new()
            .name("tana-watch".into())
            .stack_size(128 * 1024)
            .spawn(move || debounce(rx, &written, on_change))
            .context("starting the watch thread")?;
        Ok(Self { _watcher: watcher })
    }
}

/// The wait for a change to a file's contents only. A file being downloaded is written for
/// hours; only its size and modified time change, so the folders need no quick rescan.
const CONTENT_DEBOUNCE: Duration = Duration::from_secs(30);

#[derive(Debug, PartialEq)]
enum Change {
    Ignore,
    /// A file's contents or attributes changed; its name and place did not.
    Content,
    /// A file or folder appeared, went away or was renamed.
    Structure,
}

fn classify(event: &notify::Result<Event>) -> Change {
    use notify::event::{AccessKind, AccessMode, ModifyKind};
    match event {
        Ok(e) => match e.kind {
            EventKind::Access(AccessKind::Close(AccessMode::Write)) => Change::Content,
            EventKind::Access(_) => Change::Ignore,
            EventKind::Modify(ModifyKind::Name(_)) => Change::Structure,
            EventKind::Modify(_) => Change::Content,
            _ => Change::Structure,
        },
        // A watcher error (overflow, a folder vanished) may mean missed changes: rescan.
        Err(_) => Change::Structure,
    }
}

fn debounce(rx: mpsc::Receiver<Change>, written: &AtomicBool, on_change: impl Fn()) {
    loop {
        // Wait for the first change; a closed channel ends the thread.
        let Ok(first) = rx.recv() else { return };
        let mut due = Instant::now() + if first == Change::Structure { DEBOUNCE } else { CONTENT_DEBOUNCE };
        // Events until `due` fold into this one callback. A burst that never goes quiet (a long
        // copy) therefore fires once per 1.5 s, and a stream of writes to existing files once
        // per 30 s; a new or removed file brings the callback forward to 1.5 s after it.
        loop {
            match rx.recv_timeout(due.saturating_duration_since(Instant::now())) {
                Ok(Change::Structure) => due = due.min(Instant::now() + DEBOUNCE),
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        // Before the callback, so that a write during the rescan asks for another one.
        written.store(false, Ordering::Release);
        on_change();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicUsize;

    #[test]
    fn writes_to_existing_files_wait_longer_than_new_files() {
        use notify::event::{AccessKind, AccessMode, CreateKind, DataChange, MetadataKind, ModifyKind, RemoveKind, RenameMode};
        let of = |kind| classify(&Ok(Event::new(kind)));
        assert_eq!(of(EventKind::Modify(ModifyKind::Data(DataChange::Any))), Change::Content);
        assert_eq!(of(EventKind::Modify(ModifyKind::Metadata(MetadataKind::Any))), Change::Content);
        assert_eq!(of(EventKind::Modify(ModifyKind::Any)), Change::Content);
        assert_eq!(of(EventKind::Access(AccessKind::Close(AccessMode::Write))), Change::Content);
        assert_eq!(of(EventKind::Access(AccessKind::Open(AccessMode::Any))), Change::Ignore);
        assert_eq!(of(EventKind::Create(CreateKind::File)), Change::Structure);
        assert_eq!(of(EventKind::Remove(RemoveKind::Any)), Change::Structure);
        assert_eq!(of(EventKind::Modify(ModifyKind::Name(RenameMode::Both))), Change::Structure);
        assert_eq!(classify(&Err(notify::Error::generic("overflow"))), Change::Structure);
    }

    #[test]
    fn fires_after_a_file_appears_and_stops_on_drop() {
        let dir = std::env::temp_dir().join(format!("tana-watch-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let count = Arc::new(AtomicUsize::new(0));
        let c = count.clone();
        let missing = dir.join("does-not-exist");
        let watcher = LibraryWatcher::new(&[dir.clone(), missing], move || {
            c.fetch_add(1, Ordering::SeqCst);
        })
        .unwrap();

        std::fs::write(dir.join("Show - 01.mkv"), b"x").unwrap();
        let start = Instant::now();
        while count.load(Ordering::SeqCst) == 0 && start.elapsed() < Duration::from_secs(6) {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(count.load(Ordering::SeqCst) >= 1, "no change reported");
        assert!(start.elapsed() >= Duration::from_millis(1400), "fired before settling");

        drop(watcher);
        std::thread::sleep(Duration::from_millis(300));
        let after = count.load(Ordering::SeqCst);
        std::fs::write(dir.join("Show - 02.mkv"), b"x").unwrap();
        std::thread::sleep(Duration::from_millis(2200));
        assert_eq!(count.load(Ordering::SeqCst), after, "fired after drop");
        std::fs::remove_dir_all(&dir).unwrap();
    }
}
