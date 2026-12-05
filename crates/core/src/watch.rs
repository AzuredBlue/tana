//! Watches the library folders and says when something changed.

use std::path::PathBuf;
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
        let (tx, rx) = mpsc::channel::<notify::Result<Event>>();
        let mut watcher = notify::recommended_watcher(tx).context("starting the file watcher")?;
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
            .spawn(move || debounce(rx, on_change))
            .context("starting the watch thread")?;
        Ok(Self { _watcher: watcher })
    }
}

fn relevant(event: &notify::Result<Event>) -> bool {
    match event {
        Ok(e) => !matches!(e.kind, EventKind::Access(_)),
        // A watcher error (overflow, a folder vanished) may mean missed changes: rescan.
        Err(_) => true,
    }
}

fn debounce(rx: mpsc::Receiver<notify::Result<Event>>, on_change: impl Fn()) {
    loop {
        // Wait for the first relevant event; a closed channel ends the thread.
        loop {
            match rx.recv() {
                Ok(e) if relevant(&e) => break,
                Ok(_) => {}
                Err(_) => return,
            }
        }
        let first = Instant::now();
        // Events in the next 1.5 s fold into this one callback. A burst that never goes quiet
        // (a long copy) therefore fires once per 1.5 s; a single change fires once, 1.5 s later.
        loop {
            let wait = (first + DEBOUNCE).saturating_duration_since(Instant::now());
            match rx.recv_timeout(wait) {
                Ok(_) => {}
                Err(RecvTimeoutError::Timeout) => break,
                Err(RecvTimeoutError::Disconnected) => return,
            }
        }
        on_change();
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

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
