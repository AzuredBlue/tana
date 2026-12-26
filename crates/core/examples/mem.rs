//! `cargo run --release -p tana-core --example mem`
//!
//! Starts the engine the way an app would (real config and cache folders, or everything under
//! `TANA_ROOT` when set), waits for the first shelf, then `TANA_MEM_WAIT` seconds (default 5),
//! and prints the time to the first snapshot, memory from /proc and the thread count.
//!
//! `TANA_MEM_BOOT=1` first loads the persisted boot shelf synchronously (what a UI does before
//! its first frame) and reports how long that took.

use std::sync::mpsc;
use std::time::{Duration, Instant};

use tana_core::anilist::AniList;
use tana_core::engine::{Config, Dirs, Event, spawn_with};

fn status_line(file: &str, keys: &[&str]) -> String {
    let text = std::fs::read_to_string(file).unwrap_or_default();
    let mut out = Vec::new();
    for key in keys {
        if let Some(line) = text.lines().find(|l| l.starts_with(&format!("{key}:"))) {
            let value = line[key.len() + 1..].trim();
            out.push(format!("{key} {value}"));
        }
    }
    out.join("  ")
}

fn report(label: &str) {
    println!("[{label}]");
    println!("  {}", status_line("/proc/self/status", &["VmRSS", "RssAnon", "RssFile", "Threads"]));
    println!(
        "  {}",
        status_line("/proc/self/smaps_rollup", &["Private_Clean", "Private_Dirty", "Pss", "Pss_Anon"])
    );
}

fn main() {
    let t0 = Instant::now();
    let dirs = match std::env::var_os("TANA_ROOT") {
        Some(root) => Dirs::under(std::path::Path::new(&root)),
        None => Dirs::system(),
    };
    let _ = std::fs::create_dir_all(&dirs.posters_dir);
    let _ = std::fs::create_dir_all(&dirs.banners_dir);
    report("process start");

    if std::env::var_os("TANA_MEM_BOOT").is_some() {
        let t = Instant::now();
        let boot = tana_core::engine::load_boot(&dirs);
        println!(
            "boot shelf: {} shows in {:.2} ms",
            boot.as_ref().map_or(0, |b| b.shelf.shows.len()),
            t.elapsed().as_secs_f64() * 1000.0
        );
        report("after boot shelf");
    }

    if std::env::var_os("TANA_MEM_SYNC").is_some() {
        // One real AniList request (media 1, no account involved), through the governor: shows
        // what the TLS stack and a JSON answer leave behind once the request is done.
        let t = Instant::now();
        let found = AniList::new().fetch_media(&[1]).map(|m| m.len());
        println!("one AniList request: {found:?} in {:.0} ms", t.elapsed().as_secs_f64() * 1000.0);
        tana_core::memory::release_unused();
        report("after one AniList request");
    }

    let mut config = Config::new(dirs, Box::new(AniList::new()));
    config.watch = std::env::var_os("TANA_MEM_NOWATCH").is_none();
    let (tx, rx) = mpsc::channel();
    let _handle = spawn_with(config, move |e| {
        let _ = tx.send(e);
    });

    let mut first = None;
    let mut shelves = 0;
    let wait: u64 = std::env::var("TANA_MEM_WAIT").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    let mut deadline = None;
    loop {
        let left = deadline.map_or(Duration::from_secs(30), |d: Instant| d.saturating_duration_since(Instant::now()));
        if left.is_zero() {
            break;
        }
        match rx.recv_timeout(left) {
            Ok(Event::Shelf(s)) => {
                shelves += 1;
                if first.is_none() {
                    first = Some(t0.elapsed());
                    println!("first snapshot: {} shows, {:.1} ms", s.shows.len(), t0.elapsed().as_secs_f64() * 1000.0);
                    deadline = Some(Instant::now() + Duration::from_secs(wait));
                }
            }
            Ok(_) => {}
            Err(_) => break,
        }
    }
    println!("snapshots received: {shelves}");
    report(&format!("{wait} s after the first snapshot"));
}
