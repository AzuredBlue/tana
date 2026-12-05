//! What screens ask for. Screens never touch the engine or the window: they push an `Action`,
//! and `apply` (the one place) turns it into engine commands, route changes or window calls.

use std::path::PathBuf;

use tana_core::engine::Command;
use tana_core::library::ShowKey;
use tana_core::players;
use tana_kit::Cx;

use crate::engine_link::Msg;
use crate::state::{AppState, CardMenu, Route, Sheet, ToastKind};

pub enum Action {
    /// Switch top-level page (a tab): clears Back.
    Nav(Route),
    /// Go deeper (a show page): Back returns here.
    Open(Route),
    Back,
    OpenSheet(Sheet),
    CloseSheet,
    /// Play an episode. Queued until the first real scan when the shelf is still the boot one.
    Play { key: ShowKey, episode: u32 },
    MarkWatched { key: ShowKey, episode: u32 },
    OpenFolder(PathBuf),
    CardMenu(Option<CardMenu>),
    /// Any engine command (for screens that need more than the helpers above).
    Engine(Command),
    Toast(String, ToastKind),
    SyncNow,
    DragWindow,
    Minimize,
    ToggleMaximize,
    Quit,
}

pub fn apply(st: &mut AppState, cx: &mut Cx<Msg>, a: Action) {
    match a {
        Action::Nav(r) => {
            st.back.clear();
            st.route = r;
            st.card_menu = None;
            st.nav_more = false;
        }
        Action::Open(r) => {
            let from = std::mem::replace(&mut st.route, r);
            st.back.push(from);
            st.card_menu = None;
        }
        Action::Back => {
            if let Some(r) = st.back.pop() {
                st.route = r;
            } else if st.route != Route::Home && st.route != Route::Onboarding {
                st.route = Route::Home;
            }
        }
        Action::OpenSheet(s) => {
            st.sheet = Some(s);
            st.card_menu = None;
        }
        Action::CloseSheet => st.sheet = None,
        Action::Play { key, episode } => {
            if st.shelf.provisional {
                st.pending_play = Some((key, episode));
                st.toast("Playing as soon as your folders are scanned", ToastKind::Info);
            } else {
                st.link.send(Command::Play { key, episode });
                st.toast(format!("Playing episode {episode}"), ToastKind::Info);
            }
        }
        Action::MarkWatched { key, episode } => {
            st.link.send(Command::SetProgress { key, episode });
            st.toast(format!("Marked episode {episode} watched"), ToastKind::Info);
        }
        Action::OpenFolder(p) => {
            if players::open_with_default(&p).is_err() {
                st.toast("Couldn't open the folder.", ToastKind::Error);
            }
        }
        Action::CardMenu(m) => st.card_menu = m,
        Action::Engine(c) => st.link.send(c),
        Action::Toast(t, k) => st.toast(t, k),
        Action::SyncNow => st.link.send(Command::SyncNow),
        Action::DragWindow => cx.drag_window(),
        Action::Minimize => cx.minimize(),
        Action::ToggleMaximize => {
            cx.toggle_maximize();
            st.maximized = !st.maximized;
        }
        Action::Quit => {
            st.link.send(Command::Shutdown);
            cx.exit();
        }
    }
}
