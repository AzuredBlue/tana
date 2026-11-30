//! `cargo run -p tana-core --example dump -- <library_dir> [anilist_user]`
//!
//! Runs the engine against the real AniList with an isolated temp data folder (never the real
//! `~/.config/tana`), waits until syncing and searching settle (or 60 s), and prints the shelf.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use tana_core::anilist::AniList;
use tana_core::engine::{Command, Config, Dirs, Event, spawn_with};
use tana_core::library::Shelf;
use tana_core::model::Settings;

fn main() {
    let mut args = std::env::args().skip(1);
    let Some(library) = args.next() else {
        eprintln!("usage: dump <library_dir> [anilist_user]");
        std::process::exit(2);
    };
    let user = args.next().unwrap_or_default();

    let root = std::env::temp_dir().join(format!("tana-dump-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&root);
    let mut config = Config::new(Dirs::under(&root), Box::new(AniList::new()));
    config.watch = false;
    config.fetch_image = std::sync::Arc::new(|_, _, _, _| Ok(None));

    let (tx, rx) = mpsc::channel();
    let handle = spawn_with(config, move |e| {
        let _ = tx.send(e);
    });
    handle.send(Command::UpdateSettings(Settings {
        library_dirs: vec![library.into()],
        anilist_user: user.clone(),
        ..Settings::default()
    }));

    let end = Instant::now() + Duration::from_secs(60);
    let mut shelf: Option<std::sync::Arc<Shelf>> = None;
    let mut last_change = Instant::now();
    let mut syncing = false;
    loop {
        let left = end.saturating_duration_since(Instant::now());
        if left.is_zero() {
            eprintln!("(60 s limit reached)");
            break;
        }
        match rx.recv_timeout(left.min(Duration::from_secs(1))) {
            Ok(Event::Shelf(s)) => {
                shelf = Some(s);
                last_change = Instant::now();
            }
            Ok(Event::Status(s)) => {
                syncing = s.syncing;
                if let Some(e) = &s.error {
                    eprintln!("status error: {e} (retry at {:?})", s.retry_at);
                }
                last_change = Instant::now();
            }
            Ok(Event::Toast(t)) => eprintln!("toast: {t}"),
            Ok(_) => {}
            Err(mpsc::RecvTimeoutError::Timeout) => {}
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
        }
        // Settled: something arrived, then 6 quiet seconds with no sync running and no folder
        // left unmatched-and-unsearched.
        let quiet = last_change.elapsed() > Duration::from_secs(6);
        if quiet && !syncing && shelf.is_some() {
            break;
        }
    }
    handle.send(Command::Shutdown);

    let Some(shelf) = shelf else {
        eprintln!("no shelf received");
        return;
    };
    for show in &shelf.shows {
        let numbers: Vec<String> = show
            .episodes
            .iter()
            .filter(|e| !e.files.is_empty())
            .map(|e| e.number.to_string())
            .collect();
        println!("{}", show.title);
        println!("  key: {:?}", show.key);
        println!("  folder: {}", show.folder.as_ref().map_or("-", |f| f.name.as_str()));
        println!(
            "  list: {}  progress: {} ({:?})  next: {:?}  unwatched: {}  offset: {}",
            show.list_status.map_or("-", |s| s.label()),
            show.progress,
            show.progress_source,
            show.next_episode,
            show.unwatched_downloaded,
            show.offset
        );
        println!("  episodes present: {}", numbers.join(" "));
    }
    println!("unlinked folders: {}", shelf.unlinked_folders.len());
    let _ = std::fs::remove_dir_all(&root);
}
