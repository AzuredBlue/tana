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
    /// Save these settings (and tell the engine, which rescans or syncs as needed).
    SetSettings(Box<tana_core::model::Settings>),
    /// Open the folder or program dialog for this target.
    Pick(crate::picker::Target),
    /// A dialog answered.
    Picked(crate::picker::Target, crate::picker::Outcome),
    /// A path for this target, from a dialog or typed.
    Chosen(crate::picker::Target, PathBuf),
    /// Play an episode. Queued until the first real scan when the shelf is still the boot one.
    Play { key: ShowKey, episode: u32 },
    MarkWatched { key: ShowKey, episode: u32 },
    OpenFolder(PathBuf),
    /// Open a file with the system handler.
    OpenFile(PathBuf),
    /// Open a web address in the default browser.
    OpenUrl(String),
    CardMenu(Option<CardMenu>),
    /// Any engine command (for screens that need more than the helpers above).
    Engine(Command),
    Toast(String, ToastKind),
    DragWindow,
    Minimize,
    ToggleMaximize,
    Quit,
}

pub fn apply(st: &mut AppState, cx: &mut Cx<Msg>, a: Action) {
    let before = st.route.clone();
    apply_action(st, cx, a);
    if st.route == before {
        return;
    }
    st.route_gen = st.route_gen.wrapping_add(1);
    if before == Route::Settings {
        st.leave_settings();
    }
    // Players are looked for when the settings open, not at startup.
    if st.route == Route::Settings {
        st.link.send(Command::DetectPlayers);
    }
    if st.route_rests() {
        st.link.send(Command::ReadResting);
    }
    // Leaving Home drops the hero's decoded banner.
    if before == Route::Home {
        st.home.drop_banner(st.images.as_mut());
    }
    // A poster flight belongs to this route change: one picked up from a card for the show
    // being opened, or, leaving a show page for a page of cards, its poster going back.
    match &before {
        Route::Show(key) if !matches!(st.route, Route::Show(_) | Route::Onboarding | Route::Settings) => {
            st.flight = st.show.poster_rect.map(|r| crate::state::Flight::new(key.clone(), r, crate::screens::show::COVER_RADIUS, true));
        }
        _ => st.flight = st.flight.take().filter(|f| f.at_route.is_none() && st.route == Route::Show(f.key.clone())),
    }
    if let Some(f) = &mut st.flight {
        f.at_route = Some(st.route_gen);
    }
    // Leaving a show page drops what only it holds (the decoded banner).
    if matches!(before, Route::Show(_)) && !matches!(st.route, Route::Show(_)) {
        st.show.leave(st.images.as_mut());
    }
}

fn apply_action(st: &mut AppState, cx: &mut Cx<Msg>, a: Action) {
    match a {
        Action::Nav(r) => {
            st.close_sheet();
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
            st.close_sheet();
            st.finish_sheet_exit();
            st.sheet = Some(s);
            st.card_menu = None;
        }
        Action::CloseSheet => st.close_sheet(),
        Action::SetSettings(s) => st.set_settings(*s),
        Action::Pick(t) => {
            st.picker.busy = Some(t.clone());
            st.picker.manual = None;
            crate::picker::spawn(t, cx.proxy(), cx.scripted());
        }
        Action::Picked(t, outcome) => {
            st.picker.busy = None;
            match outcome {
                crate::picker::Outcome::Chosen(p) => st.chosen(t, p),
                crate::picker::Outcome::Cancelled => {}
                crate::picker::Outcome::Unavailable => {
                    st.picker.manual = Some(t);
                    st.picker.field = None;
                }
            }
        }
        Action::Chosen(t, p) => st.chosen(t, p),
        Action::Play { key, episode } => {
            if st.shelf.provisional {
                st.pending_play = Some((key, episode));
                st.toast("Playing as soon as your folders are scanned", ToastKind::Info);
            } else {
                // The engine toasts the outcome ("Playing episode N", or why it failed).
                st.link.send(Command::Play { key, episode });
            }
        }
        Action::MarkWatched { key, episode } => {
            st.link.send(Command::SetProgress { key, episode });
            st.toast(format!("Marked episode {episode} watched"), ToastKind::Info);
        }
        // Scripted runs never start the system opener (a file manager would appear on the
        // desktop); they only record the path (script key `opened`).
        Action::OpenFolder(p) | Action::OpenFile(p) if cx.scripted() => st.opened.push(p),
        Action::OpenUrl(u) if cx.scripted() => st.opened.push(PathBuf::from(u)),
        Action::OpenUrl(u) => {
            if players::open_url(&u).is_err() {
                st.toast("Couldn't open the browser.", ToastKind::Error);
            }
        }
        Action::OpenFolder(p) => {
            if players::open_with_default(&p).is_err() {
                st.toast("Couldn't open the folder.", ToastKind::Error);
            }
        }
        Action::OpenFile(p) => {
            if players::open_with_default(&p).is_err() {
                st.toast("Couldn't open the file. Check the folder.", ToastKind::Error);
            }
        }
        Action::CardMenu(m) => st.card_menu = m,
        Action::Engine(c) => st.link.send(c),
        Action::Toast(t, k) => st.toast(t, k),
        Action::DragWindow => cx.drag_window(),
        Action::Minimize => cx.minimize(),
        Action::ToggleMaximize => {
            cx.toggle_maximize();
            st.maximized = !st.maximized;
        }
        Action::Quit => {
            st.leave_settings();
            st.link.shutdown();
            cx.exit();
        }
    }
}
