//! The engine thread, started after the first frame. Its events come back to the UI thread as
//! kit user messages; commands sent before it exists are queued and flushed on start.

use std::path::Path;

use tana_core::engine::{self, Command, Dirs, EngineHandle, Event};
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

    pub fn started(&self) -> bool {
        self.handle.is_some()
    }

    pub fn start(&mut self, proxy: Proxy<Msg>, poster_width: u32) {
        if self.handle.is_some() {
            return;
        }
        let forward = move |ev: Event| proxy.send(Msg::Engine(ev));
        let handle = if std::env::var_os("TANA_ROOT").is_some() {
            let mut config = engine::Config::new(dirs(), Box::new(tana_core::anilist::AniList::new()));
            config.poster_width = poster_width;
            engine::spawn_with(config, forward)
        } else {
            engine::spawn(forward, poster_width)
        };
        for c in self.queued.drain(..) {
            handle.send(c);
        }
        self.handle = Some(handle);
    }
}
