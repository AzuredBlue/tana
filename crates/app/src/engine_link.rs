//! The engine thread, started after the first frame. Its events come back to the UI thread as
//! kit user messages; commands sent before it exists are queued and flushed on start.

use std::path::Path;
use std::sync::Arc;

use tana_core::anilist::{AniListError, Result as AniResult};
use tana_core::engine::{self, AniListApi, Command, Dirs, EngineHandle, Event};
use tana_core::model::{ListEntry, Media, PlayerChoice};
use tana_kit::Proxy;

pub enum Msg {
    /// Paint is done once: time to start the engine.
    StartEngine,
    Engine(Event),
    /// A folder or program dialog finished (see `picker`).
    Picked(crate::picker::Target, crate::picker::Outcome),
}

/// `$TANA_ROOT` (a fresh config and cache root, for trying a first run) or the real folders.
pub fn dirs() -> Dirs {
    match std::env::var_os("TANA_ROOT") {
        Some(root) => Dirs::under(Path::new(&root)),
        None => Dirs::system(),
    }
}

/// An AniList that is never reachable: every call fails at once, without touching the network
/// (and so without touching the governor). Used by scripted runs.
struct Offline;

impl AniListApi for Offline {
    fn fetch_list_full(&self, _: &str) -> AniResult<(Vec<ListEntry>, Vec<Media>)> {
        Err(AniListError::Network("offline test run".into()))
    }
    fn fetch_list_light(&self, _: &str) -> AniResult<Vec<ListEntry>> {
        Err(AniListError::Network("offline test run".into()))
    }
    fn fetch_media(&self, _: &[i32]) -> AniResult<Vec<Media>> {
        Err(AniListError::Network("offline test run".into()))
    }
    fn search_by_hand(&self, _: &str) -> AniResult<Vec<Media>> {
        Err(AniListError::Network("offline test run".into()))
    }
    fn search_batch(&self, _: &[String]) -> AniResult<Vec<Vec<Media>>> {
        Err(AniListError::Network("offline test run".into()))
    }
}

/// `TANA_FAKE_PLAYER=<program>`: Play runs `<program> <episode file>` whatever player the
/// settings choose.
fn fake_player(program: String) -> engine::Launcher {
    Arc::new(move |_, file| {
        let choice = PlayerChoice::Command { name: "Fake player".into(), program: program.clone(), args: vec!["{file}".into()] };
        tana_core::players::launch(&choice, file)
    })
}

/// The longest exit waits for the engine to save.
const SHUTDOWN_WAIT: std::time::Duration = std::time::Duration::from_secs(2);

#[derive(Default)]
pub struct Link {
    handle: Option<EngineHandle>,
    queued: Vec<Command>,
}

impl Link {
    pub fn send(&mut self, c: Command) {
        match &self.handle {
            Some(h) => h.send(c),
            None => self.queued.push(c),
        }
    }

    /// Stops the engine and waits (bounded) until it has saved. Call it on every exit path,
    /// before the process ends: the save is otherwise delayed and never runs.
    pub fn shutdown(&mut self) {
        if let Some(h) = self.handle.take()
            && !h.shutdown_and_join(SHUTDOWN_WAIT)
        {
            eprintln!("tana: the engine did not stop in time; leaving without waiting");
        }
    }

    pub fn started(&self) -> bool {
        self.handle.is_some()
    }

    /// `offline`: no AniList and no image downloads at all (scripted tests, or `TANA_OFFLINE=1`). Only honoured with
    /// `TANA_ROOT`, so it can never touch the real folders.
    pub fn start(&mut self, proxy: Proxy<Msg>, poster_width: u32, offline: bool) {
        if self.handle.is_some() {
            return;
        }
        let forward = move |ev: Event| proxy.send(Msg::Engine(ev));
        let handle = if std::env::var_os("TANA_ROOT").is_some() {
            let mut config = if offline {
                let mut c = engine::Config::new(dirs(), Box::new(Offline));
                c.fetch_image = Arc::new(|_, _, _, _| Ok(None));
                c
            } else {
                engine::Config::new(dirs(), Box::new(tana_core::anilist::AniList::new()))
            };
            config.poster_width = poster_width;
            if let Some(program) = std::env::var_os("TANA_FAKE_PLAYER").filter(|p| !p.is_empty()) {
                config.launcher = fake_player(program.to_string_lossy().into_owned());
            } else if offline {
                // a test must never start the user's real player
                config.launcher = Arc::new(|_, _| Err(std::io::Error::other("No player in a scripted run (set TANA_FAKE_PLAYER).").into()));
            }
            engine::spawn_with(config, forward)
        } else {
            // a normal run (this is after the first frame): make tana findable in the app menu
            tana_core::menu::add_in_background();
            engine::spawn(forward, poster_width)
        };
        for c in self.queued.drain(..) {
            handle.send(c);
        }
        self.handle = Some(handle);
    }
}
