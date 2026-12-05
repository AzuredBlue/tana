#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

#[allow(dead_code)]
mod assets;
mod theme;
mod ui;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, OnceLock};
use std::time::Duration;

use futures::StreamExt as _;
use gpui::{
    App, Application, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyBinding, ListState, ParentElement, PathPromptOptions,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, prelude::*, px, relative, size, svg,
};
use tana_core::engine::{self, Command, Event, ImageKind, SyncStatus};
use tana_core::library::{Shelf, Show, ShowKey};
use tana_core::model::{self, AfterPlay, Media, Settings};
use tana_core::players::DetectedPlayer;

use crate::assets::{Assets, ICON_FOLDER, ICON_GEAR, ICON_REFRESH};
use crate::ui::card::{CardAction, CardHandlers};
use crate::ui::image_cache::LruImageCache;
use crate::ui::input::{InputEvent, TextInput};
use crate::ui::smooth_scroll::SmoothScroll;
use crate::ui::titlebar;
use crate::ui::shelf::{
    build_items, empty_state, grid_layout, new_list_state, poster_cache_capacity, shelf_list,
};
use crate::ui::widgets::{
    Dismiss, FocusFilter, ellipsize_middle, icon_button_tip, icon_button_with, sheet, tip,
    toast_area,
};

pub(crate) enum Route {
    Shelf,
    Show(ShowKey),
}

const TOAST_SECS: u64 = 4;
/// The show page decodes its banner and its poster; nothing else.
const SHOW_CACHE_CAPACITY: usize = 3;
/// How long the engine gets to write its saves before the process ends.
const FLUSH_TIME: Duration = Duration::from_millis(400);

/// The engine, for the flush when the app quits (there may be no window left by then).
static ENGINE: OnceLock<engine::EngineHandle> = OnceLock::new();
/// Timed players that are still open.
static OPEN_PLAYERS: AtomicUsize = AtomicUsize::new(0);
/// "Close tana" removed the window with a player still open. gpui ends its event loop with the
/// last window, so `main` waits for the player after the loop.
static WAITING_FOR_PLAYER: AtomicBool = AtomicBool::new(false);

pub(crate) struct TanaApp {
    pub(crate) engine: engine::EngineHandle,
    pub(crate) shelf: Arc<Shelf>,
    pub(crate) settings: Settings,
    settings_loaded: bool,
    pub(crate) status: SyncStatus,
    pub(crate) route: Route,
    /// The app settings sheet is open.
    pub(crate) sheet_open: bool,
    filter: Entity<TextInput>,
    filter_text: String,
    list_state: ListState,
    shelf_smooth: SmoothScroll,
    list_sig: Option<(String, usize, usize)>,
    list_shelf_ptr: usize,
    hovered: Option<ShowKey>,
    /// The card whose gear menu is open.
    menu: Option<ShowKey>,
    toasts: Vec<(u64, SharedString)>,
    next_toast: u64,
    focus: FocusHandle,
    traced_shelf: bool,

    /// Decoded shelf posters (and the sheet's thumbnails), bounded by the viewport.
    pub(crate) posters: Entity<LruImageCache>,

    // Show page.
    /// The show page's banner and poster; exists only while the page is open.
    show_images: Option<Entity<LruImageCache>>,
    pub(crate) banners: HashMap<i32, PathBuf>,
    pub(crate) synopsis_open: bool,

    /// The show settings panel docked on the show page is open.
    pub(crate) show_panel: bool,
    /// Its "Episode numbers" row shows the stepper.
    pub(crate) numbers_open: bool,
    pub(crate) panel_scroll: ScrollHandle,
    pub(crate) panel_smooth: SmoothScroll,
    /// The show page's own scroll (one handle; opening a show scrolls it back to the top).
    pub(crate) page_scroll: ScrollHandle,
    pub(crate) page_smooth: SmoothScroll,
    pub(crate) scroll_to_folder: bool,
    /// The "more" menu in the episode list's header is open.
    pub(crate) episodes_menu: bool,
    pub(crate) episodes_menu_closed_at: Option<std::time::Instant>,

    // The app settings sheet.
    pub(crate) sheet_scroll: ScrollHandle,
    pub(crate) sheet_smooth: SmoothScroll,
    pub(crate) search_input: Entity<TextInput>,
    pub(crate) search_results: Option<Vec<Media>>,
    search_gen: u64,
    pub(crate) user_input: Entity<TextInput>,
    pub(crate) first_input: Entity<TextInput>,
    pub(crate) players: Vec<DetectedPlayer>,

    #[cfg(debug_assertions)]
    boot: Option<String>,
    #[cfg(debug_assertions)]
    debug: DebugState,
}

/// What `TANA_BOOT` modes leave behind for the next render (debug builds only).
#[cfg(debug_assertions)]
#[derive(Default)]
struct DebugState {
    /// Scroll the shelf to its last row (`shelf-end`).
    scroll_end: bool,
    /// Draw a tooltip in the top bar, since a screenshot has no pointer to rest on a button
    /// (`tip`).
    tip_wanted: bool,
    tip: Option<gpui::AnyView>,
    /// When the `wheel` script started, and how many of its notches went out.
    wheel: Option<std::time::Instant>,
    wheel_sent: usize,
}

impl TanaApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Engine events arrive on the engine thread; a channel carries them to a foreground task.
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Event>();
        let on_event = move |event: Event| {
            // Counted here, on the engine thread: it goes on after the window is gone.
            match event {
                Event::Playing { timed: true } => {
                    OPEN_PLAYERS.fetch_add(1, Ordering::SeqCst);
                }
                Event::PlayerClosed => {
                    OPEN_PLAYERS.fetch_sub(1, Ordering::SeqCst);
                }
                _ => {}
            }
            let _ = tx.unbounded_send(event);
        };
        let poster_width = tana_core::images::poster_width_for_scale(window.scale_factor());
        let engine = spawn_engine(on_event, poster_width);
        let _ = ENGINE.set(engine.clone());
        cx.spawn_in(window, async move |this, cx| {
            while let Some(event) = rx.next().await {
                if this.update_in(cx, |app, window, cx| app.on_event(event, window, cx)).is_err() {
                    break;
                }
            }
        })
        .detach();

        // The sync text ("Synced 2 min ago") is refreshed once a minute.
        cx.spawn(async move |this, cx| {
            loop {
                cx.background_executor().timer(Duration::from_secs(60)).await;
                if this.update(cx, |_, cx| cx.notify()).is_err() {
                    break;
                }
            }
        })
        .detach();

        cx.observe_window_activation(window, |app, window, _| {
            app.engine.send(Command::SetFocused(window.is_window_active()));
        })
        .detach();

        let filter = TextInput::with_icon(cx, "Filter shows", assets::ICON_SEARCH);
        cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, _window, cx| match event {
            InputEvent::Changed(text) => {
                this.filter_text = text.clone();
                cx.notify();
            }
            InputEvent::Submitted(_) => {}
        })
        .detach();

        let search_input = TextInput::with_icon(cx, "Search AniList", assets::ICON_SEARCH);
        cx.subscribe_in(&search_input, window, |this, _, event: &InputEvent, _window, cx| {
            match event {
                InputEvent::Changed(text) => this.search_changed(text.clone(), cx),
                InputEvent::Submitted(text) => this.search_now(text.clone(), cx),
            }
        })
        .detach();

        let user_input = TextInput::new(cx, "AniList username");
        let first_input = TextInput::new(cx, "AniList username");
        for input in [&user_input, &first_input] {
            let this_input = input.clone();
            cx.subscribe_in(input, window, move |this, _, event: &InputEvent, _window, cx| {
                match event {
                    InputEvent::Submitted(text) => this.commit_username(text.clone(), cx),
                    InputEvent::Changed(_) => {}
                }
            })
            .detach();
            // Saved on blur as well as on Enter.
            let handle = this_input.focus_handle(cx);
            cx.on_blur(&handle, window, move |this, _, cx| {
                let text = this_input.read(cx).text().to_string();
                this.commit_username(text, cx);
            })
            .detach();
        }

        let focus = cx.focus_handle();
        window.focus(&focus);

        Self {
            engine,
            shelf: Arc::new(Shelf::default()),
            settings: Settings::default(),
            settings_loaded: false,
            status: SyncStatus::default(),
            route: Route::Shelf,
            sheet_open: false,
            filter,
            filter_text: String::new(),
            list_state: new_list_state(0),
            shelf_smooth: SmoothScroll::default(),
            list_sig: None,
            list_shelf_ptr: 0,
            hovered: None,
            menu: None,
            toasts: Vec::new(),
            next_toast: 0,
            focus,
            traced_shelf: false,
            posters: cx.new(|cx| LruImageCache::new(poster_cache_capacity(window.viewport_size()), cx)),
            show_images: None,
            banners: HashMap::new(),
            synopsis_open: false,
            show_panel: false,
            numbers_open: false,
            panel_scroll: ScrollHandle::new(),
            panel_smooth: SmoothScroll::default(),
            page_scroll: ScrollHandle::new(),
            page_smooth: SmoothScroll::default(),
            scroll_to_folder: false,
            episodes_menu: false,
            episodes_menu_closed_at: None,
            sheet_scroll: ScrollHandle::new(),
            sheet_smooth: SmoothScroll::default(),
            search_input,
            search_results: None,
            search_gen: 0,
            user_input,
            first_input,
            players: Vec::new(),
            #[cfg(debug_assertions)]
            boot: std::env::var("TANA_BOOT").ok(),
            #[cfg(debug_assertions)]
            debug: DebugState::default(),
        }
    }

    pub(crate) fn status_last_synced(&self) -> Option<i64> {
        self.status.last_synced
    }

    // ---- engine events ----

    fn on_event(&mut self, event: Event, window: &mut Window, cx: &mut Context<Self>) {
        match event {
            Event::Shelf(shelf) => {
                if self.shelf.shows.is_empty() {
                    trace::mark("first shelf event");
                }
                self.shelf = shelf;
                // A show that disappeared (folder removed) closes its page and panel.
                if let Route::Show(key) = &self.route
                    && self.show(key).is_none()
                {
                    self.route = Route::Shelf;
                    self.show_images = None;
                    self.show_panel = false;
                }
                #[cfg(debug_assertions)]
                self.debug_boot(cx);
            }
            Event::Status(status) => self.status = status,
            Event::Toast(message) => self.toast(message, cx),
            Event::SearchResults { query, results } => {
                if query.trim() == self.search_input.read(cx).text().trim() {
                    self.search_results = Some(results);
                }
            }
            Event::Players(players) => self.players = players,
            Event::ImageReady { media_id, kind, path } => {
                if kind == ImageKind::Banner {
                    self.banners.insert(media_id, path);
                }
            }
            Event::Settings(settings) => {
                // Only a new username replaces the fields: a name being typed survives the
                // echo of another change (a folder added or removed).
                if !self.settings_loaded || settings.anilist_user != self.settings.anilist_user {
                    self.show_username(&settings.anilist_user, cx);
                }
                self.settings_loaded = true;
                self.settings = settings;
            }
            Event::Playing { timed } => self.after_play(timed, window, cx),
            Event::PlayerClosed => {}
        }
        if self.settings_loaded {
            if self.needs_onboarding() {
                if !matches!(self.route, Route::Shelf) {
                    self.back_to_shelf(cx);
                }
            } else if self.first_input.focus_handle(cx).is_focused(window) {
                // The field is gone with the onboarding; keys go to the shelf again.
                window.focus(&self.focus);
            }
        }
        cx.notify();
    }

    /// The shelf waits for a library folder and an AniList username: until the first list sync
    /// has answered, and for as long as AniList has no user with that name. A sync that fails
    /// for another reason (offline, say) does not hold the shelf back.
    pub(crate) fn needs_onboarding(&self) -> bool {
        self.settings.library_dirs.is_empty()
            || self.settings.anilist_user.is_empty()
            || self.status.unknown_user
            || (self.status.last_synced.is_none() && self.status.error.is_none())
    }

    /// An episode launched: the "After playing" setting.
    fn after_play(&mut self, timed: bool, window: &mut Window, cx: &mut Context<Self>) {
        match self.settings.after_play {
            AfterPlay::Stay => {}
            AfterPlay::Minimize => window.minimize_window(),
            AfterPlay::Close if timed => {
                // No window, so no periodic syncs while the player is open.
                self.engine.send(Command::SetFocused(false));
                WAITING_FOR_PLAYER.store(true, Ordering::SeqCst);
                window.remove_window();
            }
            AfterPlay::Close => cx.quit(),
        }
    }

    #[cfg(debug_assertions)]
    fn debug_boot(&mut self, cx: &mut Context<Self>) {
        let Some(mode) = self.boot.clone() else { return };
        let Some(show) = self
            .shelf
            .shows
            .iter()
            .find(|s| s.folder.is_some() && s.media.is_some() && s.episodes.len() > 1)
            .map(|s| s.key.clone())
        else {
            return;
        };
        self.boot = None;
        match mode.as_str() {
            // Forces the first card of the shelf into its hover state.
            // The shelf scrolled to its last section.
            "shelf-end" => self.debug.scroll_end = true,
            // The refresh tooltip, drawn in place.
            "tip" => self.debug.tip_wanted = true,
            "wheel" => self.debug.wheel = Some(std::time::Instant::now()),
            "hover" => self.hovered = self.first_card(),
            // The same, with the card's gear menu open.
            "menu" => self.menu = self.first_card(),
            "show" => self.open_show(&show, cx),
            // The show page with its settings panel docked.
            "show-panel" => self.open_show_settings(&show, cx),
            // The same, scrolled to the folder row (what "Link folder" does).
            "show-folder" => {
                // A greyed show if the list has one, as "Link folder" does.
                let key = self
                    .shelf
                    .shows
                    .iter()
                    .find(|s| s.is_greyed())
                    .map_or(show.clone(), |s| s.key.clone());
                self.open_folder_settings(&key, cx);
            }
            // The same, with the episode numbers expanded.
            "show-numbers" => {
                self.open_show_settings(&show, cx);
                self.numbers_open = true;
            }
            "episodes-menu" => {
                self.open_show(&show, cx);
                self.episodes_menu = true;
            }
            "show-search" => {
                self.open_show_settings(&show, cx);
                self.search_input.update(cx, |i, cx| i.set_text("blue box", cx));
                self.engine.send(Command::Search { query: "blue box".into() });
            }
            "app" => self.open_app_settings(cx),
            _ => {}
        }
    }

    /// `TANA_BOOT=wheel`: feeds the shelf's smooth scroller the distance of wheel notches (the
    /// same `add` the wheel handler calls) and logs the scroll position every frame. Three
    /// notches apart, then one more two frames after the third (a retarget), then quits.
    #[cfg(debug_assertions)]
    fn debug_wheel(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(start) = self.debug.wheel else { return };
        window.request_animation_frame();
        let ms = start.elapsed().as_millis();
        let notches = [500, 1500, 2500, 2540];
        while self.debug.wheel_sent < notches.len() && ms >= notches[self.debug.wheel_sent] {
            self.shelf_smooth.add(crate::ui::smooth_scroll::notch_distance(
                &gpui::ScrollDelta::Lines(gpui::point(0.0, -3.0)),
            )
            .unwrap_or(0.0));
            eprintln!("[wheel] {ms:>5} ms: notch {}", self.debug.wheel_sent + 1);
            self.debug.wheel_sent += 1;
        }
        let y = -f32::from(self.list_state.scroll_px_offset_for_scrollbar().y);
        eprintln!("[wheel] {ms:>5} ms: offset {y:.1}");
        if ms > 4000 {
            cx.quit();
        }
    }

    /// The first card on the shelf.
    #[cfg(debug_assertions)]
    fn first_card(&self) -> Option<ShowKey> {
        let (_, indices) = self.shelf.sections().into_iter().next()?;
        indices.first().map(|&i| self.shelf.shows[i].key.clone())
    }

    // ---- state helpers ----

    pub(crate) fn show(&self, key: &ShowKey) -> Option<&Show> {
        self.shelf.shows.iter().find(|s| &s.key == key)
    }

    pub(crate) fn toast(&mut self, message: impl Into<SharedString>, cx: &mut Context<Self>) {
        let id = self.next_toast;
        self.next_toast += 1;
        self.toasts.push((id, message.into()));
        cx.notify();
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_secs(TOAST_SECS)).await;
            this.update(cx, |app, cx| {
                app.toasts.retain(|(i, _)| *i != id);
                cx.notify();
            })
            .ok();
        })
        .detach();
    }

    pub(crate) fn open_show(&mut self, key: &ShowKey, cx: &mut Context<Self>) {
        let media_id = self.show(key).and_then(|s| s.media.as_ref()).map(|m| m.id);
        if let Some(media_id) = media_id {
            self.engine.send(Command::WantBanner { media_id });
        }
        self.synopsis_open = false;
        self.show_panel = false;
        self.episodes_menu = false;
        self.page_scroll.set_offset(gpui::point(px(0.), px(0.)));
        self.route = Route::Show(key.clone());
        cx.notify();
    }

    pub(crate) fn back_to_shelf(&mut self, cx: &mut Context<Self>) {
        self.route = Route::Shelf;
        self.show_images = None;
        self.show_panel = false;
        self.episodes_menu = false;
        cx.notify();
    }

    pub(crate) fn play_show(&mut self, key: &ShowKey, _cx: &mut Context<Self>) {
        if let Some(episode) = self.show(key).and_then(|s| s.next_episode) {
            self.engine.send(Command::Play { key: key.clone(), episode });
        }
    }

    fn open_card_menu(&mut self, key: &ShowKey, cx: &mut Context<Self>) {
        self.menu = Some(key.clone());
        cx.notify();
    }

    fn close_card_menu(&mut self, _key: &ShowKey, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        }
    }

    /// "Open folder" in the card menu: the show's folder in the file manager.
    fn open_show_folder(&mut self, key: &ShowKey, cx: &mut Context<Self>) {
        if let Some(path) = self.show(key).and_then(|s| s.folder.as_ref()).map(|f| f.containing_dir().to_path_buf()) {
            cx.open_with_system(&path);
        }
    }

    /// "Mark episode N watched" in the card menu: the same command as the show page's check.
    fn mark_next_watched(&mut self, key: &ShowKey, _cx: &mut Context<Self>) {
        if let Some(episode) = self.show(key).and_then(|s| s.next_episode) {
            self.engine.send(Command::SetProgress { key: key.clone(), episode });
        }
    }

    /// "Show settings" (the card menu, the show page's gear): the show page with the settings
    /// panel docked beside the episodes.
    pub(crate) fn open_show_settings(&mut self, key: &ShowKey, cx: &mut Context<Self>) {
        self.open_show(key, cx);
        self.show_panel = true;
        self.search_input.update(cx, |i, cx| i.set_text("", cx));
        self.search_results = None;
        self.scroll_to_folder = false;
        // The episode numbers show up front only when something is set or detected.
        self.numbers_open = self.show(key).is_some_and(|s| s.offset != 0 || s.offset_manual);
        cx.notify();
    }

    /// "Link folder" on a greyed card: the same, scrolled to the folder row.
    pub(crate) fn open_folder_settings(&mut self, key: &ShowKey, cx: &mut Context<Self>) {
        self.open_show_settings(key, cx);
        self.scroll_to_folder = true;
    }

    /// The show page's gear: opens or closes the panel.
    pub(crate) fn toggle_show_panel(&mut self, key: &ShowKey, cx: &mut Context<Self>) {
        if self.show_panel {
            self.show_panel = false;
            cx.notify();
        } else {
            self.open_show_settings(key, cx);
        }
    }

    pub(crate) fn open_app_settings(&mut self, cx: &mut Context<Self>) {
        // Players are looked for when the sheet opens, not at startup.
        self.engine.send(Command::DetectPlayers);
        self.sheet_open = true;
        cx.notify();
    }

    pub(crate) fn close_sheet(&mut self, cx: &mut Context<Self>) {
        self.commit_username(self.user_input.read(cx).text().to_string(), cx);
        if std::mem::take(&mut self.sheet_open) {
            cx.notify();
        }
    }

    /// Sends the settings with one change applied.
    pub(crate) fn change_settings(&mut self, cx: &mut Context<Self>, f: impl FnOnce(&mut Settings)) {
        let mut settings = self.settings.clone();
        f(&mut settings);
        if settings != self.settings {
            self.settings = settings.clone();
            self.engine.send(Command::UpdateSettings(settings));
            cx.notify();
        }
    }

    /// Saves a username typed in either field. It is required: an emptied field gets the saved
    /// name back.
    pub(crate) fn commit_username(&mut self, text: String, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if !self.settings_loaded {
            return;
        }
        if text.is_empty() {
            let saved = self.settings.anilist_user.clone();
            self.show_username(&saved, cx);
        } else if text != self.settings.anilist_user {
            self.show_username(&text, cx);
            self.change_settings(cx, |s| s.anilist_user = text);
        }
    }

    /// Puts `name` in both username fields.
    fn show_username(&self, name: &str, cx: &mut Context<Self>) {
        for input in [&self.user_input, &self.first_input] {
            input.update(cx, |i, cx| i.set_text(name, cx));
        }
    }

    /// Opens the system picker and calls `then` with the chosen path.
    pub(crate) fn pick_path(
        &mut self,
        directories: bool,
        cx: &mut Context<Self>,
        then: impl FnOnce(&mut Self, PathBuf, &mut Context<Self>) + 'static,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: !directories,
            directories,
            multiple: false,
            prompt: None,
        });
        cx.spawn(async move |this, cx| {
            match receiver.await {
                Ok(Ok(Some(paths))) => {
                    if let Some(path) = paths.into_iter().next() {
                        this.update(cx, |app, cx| then(app, path, cx)).ok();
                    }
                }
                Ok(Err(err)) => {
                    this.update(cx, |app, cx| {
                        app.toast(format!("Could not open the picker: {err}"), cx)
                    })
                    .ok();
                }
                _ => {}
            }
        })
        .detach();
    }

    pub(crate) fn add_library_folder(&mut self, cx: &mut Context<Self>) {
        self.pick_path(true, cx, |app, path, cx| {
            app.change_settings(cx, |s| {
                if !s.library_dirs.contains(&path) {
                    s.library_dirs.push(path);
                }
            });
        });
    }

    pub(crate) fn add_search_root(&mut self, cx: &mut Context<Self>) {
        self.pick_path(true, cx, |app, path, cx| {
            app.change_settings(cx, |s| {
                if !s.search_roots.contains(&path) {
                    s.search_roots.push(path);
                }
            });
        });
    }

    // ---- AniList search (show settings) ----

    fn search_changed(&mut self, text: String, cx: &mut Context<Self>) {
        self.search_gen += 1;
        let generation = self.search_gen;
        if text.trim().chars().count() < 2 {
            self.search_results = None;
            cx.notify();
            return;
        }
        cx.spawn(async move |this, cx| {
            cx.background_executor().timer(Duration::from_millis(600)).await;
            this.update(cx, |app, _| {
                if app.search_gen == generation {
                    app.engine.send(Command::Search { query: text });
                }
            })
            .ok();
        })
        .detach();
    }

    fn search_now(&mut self, text: String, cx: &mut Context<Self>) {
        self.search_gen += 1;
        if text.trim().chars().count() >= 2 {
            self.engine.send(Command::Search { query: text });
        }
        cx.notify();
    }

    // ---- actions ----

    /// Esc. The text fields do not bind it, so it reaches here even while typing: one press closes
    /// the sheet, or goes back from the show page, or (shelf, filter focused) clears the filter
    /// and returns focus to the shelf.
    fn dismiss(&mut self, _: &Dismiss, window: &mut Window, cx: &mut Context<Self>) {
        if self.menu.take().is_some() {
            cx.notify();
        } else if std::mem::take(&mut self.episodes_menu) {
            cx.notify();
        } else if self.sheet_open {
            self.close_sheet(cx);
            window.focus(&self.focus);
        } else if std::mem::take(&mut self.show_panel) {
            window.focus(&self.focus);
            cx.notify();
        } else if matches!(self.route, Route::Show(_)) {
            self.back_to_shelf(cx);
            window.focus(&self.focus);
        } else if self.filter.focus_handle(cx).is_focused(window) {
            self.filter.update(cx, |input, cx| input.set_text("", cx));
            self.filter_text.clear();
            window.focus(&self.focus);
            cx.notify();
        }
    }

    fn focus_filter(&mut self, _: &FocusFilter, window: &mut Window, cx: &mut Context<Self>) {
        if matches!(self.route, Route::Shelf) {
            window.focus(&self.filter.focus_handle(cx));
        }
    }

    fn handlers(&self, cx: &mut Context<Self>) -> CardHandlers {
        let this = cx.entity().downgrade();
        let action = |f: fn(&mut Self, &ShowKey, &mut Context<Self>)| -> CardAction {
            let this = this.clone();
            Rc::new(move |key, _window, cx| {
                this.update(cx, |app, cx| f(app, key, cx)).ok();
            })
        };
        let hover_this = this.clone();
        CardHandlers {
            on_open: action(Self::open_show),
            on_play: action(Self::play_show),
            on_settings: action(Self::open_show_settings),
            on_menu: action(Self::open_card_menu),
            on_menu_close: action(Self::close_card_menu),
            on_open_folder: action(Self::open_show_folder),
            on_mark_next: action(Self::mark_next_watched),
            on_link_folder: action(Self::open_folder_settings),
            on_hover: Rc::new(move |key, hovered, _window, cx| {
                hover_this
                    .update(cx, |app, cx| {
                        if hovered && app.hovered.as_ref() != Some(key) {
                            app.hovered = Some(key.clone());
                            cx.notify();
                        } else if !hovered && app.hovered.as_ref() == Some(key) {
                            app.hovered = None;
                            cx.notify();
                        }
                    })
                    .ok();
            }),
        }
    }

    // ---- views ----

    /// The refresh tooltip: "Syncing…", "Synced 2 min ago", or what is missing.
    pub(crate) fn sync_text(&self) -> String {
        if self.status.syncing {
            return "Syncing\u{2026}".into();
        }
        if self.status.error.is_some() {
            return "Sync again".into();
        }
        match self.status.last_synced {
            Some(at) => format!("Synced {}", relative_time(at)),
            None => "Not synced yet".into(),
        }
    }

    /// The last sync's error with a retry link, only while there is one.
    fn sync_error_view(&self, cx: &mut Context<Self>) -> Option<gpui::Div> {
        let error = self.status.error.as_ref()?;
        Some(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(theme::TEXT_SECONDARY)
                .child(
                    div()
                        .max_w(px(360.))
                        .truncate()
                        .text_color(theme::beni())
                        .child(error.clone()),
                )
                .child(
                    div()
                        .id("retry")
                        .cursor_pointer()
                        .text_color(theme::washi())
                        .font_weight(FontWeight::MEDIUM)
                        .hover(|s| s.text_color(theme::fuji()))
                        .child("Retry")
                        .on_click(cx.listener(|app, _, _, _| app.engine.send(Command::SyncNow))),
                ),
        )
    }

    /// Filter, refresh and settings. During onboarding only the window's own parts show: there
    /// is nothing to filter, sync or set up yet.
    fn top_bar(&self, window: &Window, cx: &mut Context<Self>) -> gpui::Div {
        let mut bar = div()
            .h(px(64.))
            .flex_none()
            .pl(theme::GUTTER)
            .pr(titlebar::bar_right_padding(window))
            .flex()
            .items_center()
            .gap(px(32.));
        if !self.needs_onboarding() {
            let refresh_color =
                if self.status.syncing { theme::fuji() } else { theme::nezumi_light() };
            bar = bar.child(div().w(px(280.)).flex_none().child(self.filter.clone()));
            bar = bar.child(titlebar::drag_area(window)).children(self.sync_error_view(cx)).child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(
                        icon_button_with("refresh", ICON_REFRESH, refresh_color)
                            .tooltip(tip(self.sync_text()))
                            .on_click(cx.listener(|app, _, _, _| app.engine.send(Command::SyncNow))),
                    )
                    .child(
                        icon_button_tip("app-settings", ICON_GEAR, "Settings")
                            .on_click(cx.listener(|app, _, _, cx| app.open_app_settings(cx))),
                    ),
            );
        } else {
            bar = bar.child(titlebar::drag_area(window));
        }
        bar.children(titlebar::controls(window, false))
    }

    /// A quiet line when a library folder is not there (an unmounted drive).
    fn missing_notice(&self) -> Option<gpui::Div> {
        let first = self.shelf.missing_dirs.first()?;
        let path = ellipsize_middle(&first.to_string_lossy(), 56);
        let text = match self.shelf.missing_dirs.len() {
            1 => format!("Library folder {path} is not available"),
            n => format!("Library folder {path} and {} more are not available", n - 1),
        };
        Some(
            div()
                .flex_none()
                .px(theme::GUTTER)
                .h(px(24.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(theme::TEXT_SECONDARY)
                .text_color(theme::nezumi())
                .child(svg().path(ICON_FOLDER).size(px(14.)).flex_none().text_color(theme::nezumi()))
                .child(div().min_w_0().truncate().child(text)),
        )
    }

    fn content(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        if !self.settings_loaded {
            return div().size_full().into_any_element();
        }
        if self.needs_onboarding() {
            return self.first_run(cx);
        }
        let mut sections = self.shelf.sections();
        if sections.is_empty() {
            return empty_state("No anime found in your library folders yet.", None)
                .into_any_element();
        }

        let query = self.filter_text.trim().to_lowercase();
        if !query.is_empty() {
            for (_, indices) in &mut sections {
                indices.retain(|&i| self.shelf.shows[i].title.to_lowercase().contains(&query));
            }
        }
        let layout = grid_layout(window.viewport_size().width);
        let capacity = poster_cache_capacity(window.viewport_size());
        self.posters.update(cx, |cache, _| cache.set_capacity(capacity));
        let items = build_items(sections, layout.columns);

        // Re-measure when the list changes shape. A new snapshot with the same shape keeps the
        // scroll position; a new filter or column count starts at the top.
        let shelf_ptr = Arc::as_ptr(&self.shelf) as usize;
        let sig = (query, items.len(), layout.columns);
        if self.list_sig.as_ref() != Some(&sig) || self.list_shelf_ptr != shelf_ptr {
            let same_view = self.list_sig.as_ref().is_some_and(|s| s.0 == sig.0 && s.2 == sig.2);
            let top = self.list_state.logical_scroll_top();
            self.list_state.reset(items.len());
            if same_view {
                self.list_state.scroll_to(top);
            }
            self.list_sig = Some(sig);
            self.list_shelf_ptr = shelf_ptr;
        }
        #[cfg(debug_assertions)]
        if std::mem::take(&mut self.debug.scroll_end) {
            self.list_state.scroll_to(gpui::ListOffset {
                item_ix: items.len().saturating_sub(4),
                offset_in_item: px(0.),
            });
        }

        let body = if items.is_empty() {
            empty_state(format!("No shows match \u{201c}{}\u{201d}.", self.filter_text.trim()), None)
                .into_any_element()
        } else {
            shelf_list(
                self.list_state.clone(),
                Rc::new(items),
                self.shelf.clone(),
                layout,
                self.hovered.clone(),
                self.menu.clone(),
                self.handlers(cx),
                self.posters.clone(),
                &self.shelf_smooth,
            )
            .into_any_element()
        };

        div().size_full().pt(px(8.)).child(body).into_any_element()
    }
}

/// "just now", "2 min ago", "3 h ago", "4 days ago".
pub(crate) fn relative_time(at: i64) -> String {
    let secs = (model::now() - at).max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86400),
    }
}

/// The real engine, or (debug builds) one rooted at `$TANA_ROOT` for trying a fresh install.
fn spawn_engine(on_event: impl Fn(Event) + Send + 'static, poster_width: u32) -> engine::EngineHandle {
    #[cfg(debug_assertions)]
    if let Some(root) = std::env::var_os("TANA_ROOT") {
        let dirs = engine::Dirs::under(std::path::Path::new(&root));
        let api = Box::new(tana_core::anilist::AniList::new());
        let mut config = engine::Config::new(dirs, api);
        config.poster_width = poster_width;
        return engine::spawn_with(config, on_event);
    }
    engine::spawn(on_event, poster_width)
}

impl Render for TanaApp {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        if !self.traced_shelf && !self.shelf.shows.is_empty() {
            self.traced_shelf = true;
            trace::mark("render with shelf");
            window.on_next_frame(|_, _| trace::mark("next frame after shelf render"));
        }
        let page = match &self.route {
            Route::Shelf => {
                let top_bar = self.top_bar(window, cx);
                let notice = self.missing_notice();
                let content = self.content(window, cx);
                #[cfg(debug_assertions)]
                self.debug_wheel(window, cx);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(top_bar)
                    .children(notice)
                    .child(div().flex_1().min_h_0().child(content))
                    .into_any_element()
            }
            Route::Show(key) => {
                let key = key.clone();
                // Its own small cache: the banner (and the page's poster) are released when the
                // page closes, instead of waiting for the shelf's cache to evict them.
                let images = self
                    .show_images
                    .get_or_insert_with(|| cx.new(|cx| LruImageCache::new(SHOW_CACHE_CAPACITY, cx)))
                    .clone();
                div().size_full().child(self.render_show(window, &key, &images, cx)).into_any_element()
            }
        };

        let sheet_view = self.sheet_open.then(|| {
            let this = cx.entity().downgrade();
            let body = self.app_sheet_body(cx);
            let scroll = (self.sheet_scroll.clone(), self.sheet_smooth.clone());
            sheet("Settings", body, scroll, move |_window, cx| {
                this.update(cx, |app, cx| app.close_sheet(cx)).ok();
            })
        });

        let toasts: Vec<SharedString> = self.toasts.iter().map(|(_, m)| m.clone()).collect();

        #[cfg(debug_assertions)]
        let debug_tip = {
            if self.debug.tip_wanted && self.debug.tip.is_none() {
                self.debug.tip = Some(tip(self.sync_text())(window, cx));
            }
            self.debug.tip.clone().map(|view| div().absolute().top(px(58.)).right(px(70.)).child(view))
        };
        #[cfg(not(debug_assertions))]
        let debug_tip: Option<gpui::Div> = None;

        div()
            .key_context("Shelf")
            .track_focus(&self.focus)
            .on_action(cx.listener(Self::dismiss))
            .on_action(cx.listener(Self::focus_filter))
            .relative()
            .size_full()
            .flex()
            .flex_col()
            .bg(theme::ai())
            .font_family(theme::FONT_SANS)
            .text_size(theme::TEXT_BODY)
            .line_height(relative(1.4))
            .text_color(theme::washi())
            .child(
                div().flex_1().min_h_0().child(div().size_full().child(page)),
            )
            .children(sheet_view)
            .child(toast_area(&toasts))
            .children(debug_tip)
            .children(titlebar::frame(window))
    }
}

fn main() {
    trace::init();
    tune_malloc();
    env_logger::init();
    trace::mark("main entered");

    Application::new().with_assets(Assets).run(|cx: &mut App| {
        trace::mark("gpui app running");
        assets::register_fonts(cx);
        trace::mark("fonts registered");
        ui::input::bind_keys(cx);
        cx.bind_keys([
            KeyBinding::new("escape", Dismiss, Some("Shelf")),
            KeyBinding::new("/", FocusFilter, Some("Shelf && !TextInput")),
        ]);

        // Closing the window quits (which also asks the engine to flush its saves).
        cx.on_window_closed(|cx| {
            // While waiting for the player, gpui itself ends the loop once the window is
            // destroyed; quitting here would be queued ahead of that.
            if cx.windows().is_empty() && !WAITING_FOR_PLAYER.load(Ordering::SeqCst) {
                cx.quit();
            }
        })
        .detach();

        // Flush saves before the process ends. Not while waiting for the player: the engine has
        // to stay up to record the viewing (see `finish_waiting`).
        cx.on_app_quit(|_| {
            if !WAITING_FOR_PLAYER.load(Ordering::SeqCst) {
                flush();
            }
            std::future::ready(())
        })
        .detach();

        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        cx.open_window(
            WindowOptions {
                window_bounds: Some(WindowBounds::Windowed(bounds)),
                window_min_size: Some(size(px(720.), px(520.))),
                titlebar: Some(TitlebarOptions {
                    title: Some("tana".into()),
                    ..Default::default()
                }),
                // Linux: ask for no compositor title bar; the top bar is the title bar. The
                // compositor may still refuse, see `ui::titlebar`.
                #[cfg(target_os = "linux")]
                window_decorations: Some(gpui::WindowDecorations::Client),
                app_id: Some("tana".into()),
                ..Default::default()
            },
            |window, cx| cx.new(|cx| TanaApp::new(window, cx)),
        )
        .expect("could not open the window");
        trace::mark("window opened");
        #[cfg(all(target_os = "linux", target_env = "gnu"))]
        cx.spawn(async move |cx| {
            cx.background_executor().timer(Duration::from_secs(4)).await;
            trace::heap("at 4 s");
        })
        .detach();
        cx.activate(true);
    });

    finish_waiting();
}

/// After "Close tana" with a timed player: the process stays, windowless, until the player
/// closes and the engine has recorded the viewing, then flushes the saves.
fn finish_waiting() {
    if !WAITING_FOR_PLAYER.load(Ordering::SeqCst) {
        return;
    }
    while OPEN_PLAYERS.load(Ordering::SeqCst) > 0 {
        std::thread::sleep(Duration::from_millis(500));
    }
    flush();
}

/// Has the engine write its saves, and blocks while it does. Blocking, because gpui gives quit
/// futures only 100 ms.
fn flush() {
    if let Some(engine) = ENGINE.get() {
        engine.send(Command::Shutdown);
        std::thread::sleep(FLUSH_TIME);
    }
}

/// glibc's defaults suit servers, not a desktop app with a dozen idle threads: every thread that
/// allocates gets its own arena, and after one big free the mmap threshold grows, so decoded
/// images land in the heap and leave holes. Two arenas and a fixed threshold keep the images in
/// their own mappings, which go back to the OS when freed.
#[cfg(all(target_os = "linux", target_env = "gnu"))]
fn tune_malloc() {
    // SAFETY: mallopt only sets allocator parameters; it runs before other threads exist.
    unsafe {
        libc::mallopt(libc::M_ARENA_MAX, 2);
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
        libc::mallopt(libc::M_TRIM_THRESHOLD, 128 * 1024);
    }
}

#[cfg(not(all(target_os = "linux", target_env = "gnu")))]
fn tune_malloc() {}

/// `TANA_TRACE_STARTUP=1`: prints how long after `main` each startup step happened.
pub(crate) mod trace {
    use std::sync::OnceLock;
    use std::time::Instant;

    static START: OnceLock<(Instant, bool)> = OnceLock::new();

    pub fn init() {
        let on = std::env::var_os("TANA_TRACE_STARTUP").is_some_and(|v| v != "0");
        let _ = START.set((Instant::now(), on));
    }

    /// glibc's view of the heap: bytes in use vs bytes the arenas hold from the OS.
    #[cfg(all(target_os = "linux", target_env = "gnu"))]
    pub fn heap(what: &str) {
        if let Some((_, true)) = START.get() {
            // SAFETY: mallinfo2 only reads allocator statistics.
            let m = unsafe { libc::mallinfo2() };
            eprintln!(
                "[startup heap {what}] in use {} KB, free in arenas {} KB, arenas {} KB, mmapped {} KB",
                m.uordblks / 1024,
                m.fordblks / 1024,
                m.arena / 1024,
                m.hblkhd / 1024
            );
        }
    }

    pub fn mark(what: &str) {
        if let Some((start, true)) = START.get() {
            eprintln!("[startup {:>7.1} ms] {what}", start.elapsed().as_secs_f64() * 1000.0);
        }
    }
}
