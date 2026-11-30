#![cfg_attr(all(not(debug_assertions), target_os = "windows"), windows_subsystem = "windows")]

#[allow(dead_code)]
mod assets;
mod theme;
mod ui;

use std::collections::HashMap;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::Arc;
use std::time::Duration;

use futures::StreamExt as _;
use gpui::{
    App, Application, Bounds, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement, IntoElement, KeyBinding, ListState, ParentElement, PathPromptOptions,
    Render, ScrollHandle, SharedString, StatefulInteractiveElement, Styled, TitlebarOptions,
    Window, WindowBounds, WindowOptions, div, prelude::*, px, relative, size,
};
use tana_core::engine::{self, Command, Event, ImageKind, SyncStatus};
use tana_core::library::{Shelf, Show, ShowKey};
use tana_core::model::{self, ListStatus, Media, Settings};
use tana_core::players::DetectedPlayer;

use crate::assets::{Assets, ICON_GEAR, ICON_REFRESH};
use crate::ui::card::{CardAction, CardHandlers};
use crate::ui::image_cache::LruImageCache;
use crate::ui::input::{InputEvent, TextInput};
use crate::ui::shelf::{
    build_items, empty_state, grid_layout, new_list_state, poster_cache_capacity, shelf_list,
};
use crate::ui::widgets::{
    Dismiss, FocusFilter, TabItem, button_primary, icon_button, sheet, tabs, toast_area,
};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tab {
    Watching,
    Library,
}

impl Tab {
    pub(crate) fn label(self) -> &'static str {
        match self {
            Tab::Watching => "Watching",
            Tab::Library => "Library",
        }
    }
}

pub(crate) enum Route {
    Shelf,
    Show(ShowKey),
}

/// What the open sheet is about.
pub(crate) enum Sheet {
    App,
    Show(ShowKey),
}

const TOAST_SECS: u64 = 4;
/// The show page decodes its banner and its poster; nothing else.
const SHOW_CACHE_CAPACITY: usize = 3;

pub(crate) struct TanaApp {
    pub(crate) engine: engine::EngineHandle,
    pub(crate) shelf: Arc<Shelf>,
    pub(crate) settings: Settings,
    settings_loaded: bool,
    status: SyncStatus,
    pub(crate) tab: Tab,
    pub(crate) route: Route,
    pub(crate) sheet: Option<Sheet>,
    filter: Entity<TextInput>,
    filter_text: String,
    list_state: ListState,
    list_sig: Option<(Tab, String, usize, usize)>,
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

    // Sheets.
    pub(crate) sheet_scroll: ScrollHandle,
    pub(crate) scroll_to_folder: bool,
    pub(crate) search_input: Entity<TextInput>,
    pub(crate) search_results: Option<Vec<Media>>,
    search_gen: u64,
    pub(crate) user_input: Entity<TextInput>,
    pub(crate) first_input: Entity<TextInput>,
    pub(crate) players: Vec<DetectedPlayer>,

    #[cfg(debug_assertions)]
    boot: Option<String>,
}

impl TanaApp {
    fn new(window: &mut Window, cx: &mut Context<Self>) -> Self {
        // Engine events arrive on the engine thread; a channel carries them to a foreground task.
        let (tx, mut rx) = futures::channel::mpsc::unbounded::<Event>();
        let on_event = move |event: Event| {
            let _ = tx.unbounded_send(event);
        };
        let poster_width = tana_core::images::poster_width_for_scale(window.scale_factor());
        let engine = spawn_engine(on_event, poster_width);
        cx.spawn(async move |this, cx| {
            while let Some(event) = rx.next().await {
                if this.update(cx, |app, cx| app.on_event(event, cx)).is_err() {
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

        // Flush saves before the process ends (window close quits the app, see `main`).
        let background = cx.background_executor().clone();
        cx.on_app_quit(move |app, _| {
            app.engine.send(Command::Shutdown);
            let background = background.clone();
            async move {
                background.timer(Duration::from_millis(400)).await;
            }
        })
        .detach();

        let filter = TextInput::new(cx, "Filter shows");
        cx.subscribe_in(&filter, window, |this, _, event: &InputEvent, _window, cx| match event {
            InputEvent::Changed(text) => {
                this.filter_text = text.clone();
                cx.notify();
            }
            InputEvent::Submitted(_) => {}
        })
        .detach();

        let search_input = TextInput::new(cx, "Search AniList");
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
            tab: Tab::Watching,
            route: Route::Shelf,
            sheet: None,
            filter,
            filter_text: String::new(),
            list_state: new_list_state(0),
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
            sheet_scroll: ScrollHandle::new(),
            scroll_to_folder: false,
            search_input,
            search_results: None,
            search_gen: 0,
            user_input,
            first_input,
            players: Vec::new(),
            #[cfg(debug_assertions)]
            boot: std::env::var("TANA_BOOT").ok(),
        }
    }

    pub(crate) fn status_last_synced(&self) -> Option<i64> {
        self.status.last_synced
    }

    // ---- engine events ----

    fn on_event(&mut self, event: Event, cx: &mut Context<Self>) {
        match event {
            Event::Shelf(shelf) => {
                let first = self.shelf.shows.is_empty();
                if first {
                    trace::mark("first shelf event");
                }
                self.shelf = shelf;
                if first && !self.shelf.shows.is_empty() {
                    self.tab = if self.shelf.watching().is_empty() && !self.shelf.library().is_empty()
                    {
                        Tab::Library
                    } else {
                        Tab::Watching
                    };
                }
                // A show that disappeared (folder removed) closes its page and sheet.
                if let Route::Show(key) = &self.route
                    && self.show(key).is_none()
                {
                    self.route = Route::Shelf;
                    self.show_images = None;
                    self.sheet = None;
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
                self.settings_loaded = true;
                for input in [&self.user_input, &self.first_input] {
                    if input.read(cx).text() != settings.anilist_user {
                        input.update(cx, |i, cx| i.set_text(&settings.anilist_user, cx));
                    }
                }
                self.settings = settings;
            }
        }
        cx.notify();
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
            // Forces the first card of the current tab into its hover state.
            "hover" => {
                let first = match self.tab {
                    Tab::Watching => self.shelf.watching(),
                    Tab::Library => self.shelf.library(),
                }
                .first()
                .map(|s| s.key.clone());
                self.hovered = first;
            }
            // The same, with the card's gear menu open.
            "menu" => {
                let first = match self.tab {
                    Tab::Watching => self.shelf.watching(),
                    Tab::Library => self.shelf.library(),
                }
                .first()
                .map(|s| s.key.clone());
                self.menu = first;
            }
            "show" => self.open_show(&show, cx),
            "show-settings" => self.open_show_settings(&show, cx),
            "show-folder" => self.open_folder_settings(&show, cx),
            "show-page-settings" => {
                self.open_show(&show, cx);
                self.open_show_settings(&show, cx);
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
        self.route = Route::Show(key.clone());
        cx.notify();
    }

    pub(crate) fn back_to_shelf(&mut self, cx: &mut Context<Self>) {
        self.route = Route::Shelf;
        self.show_images = None;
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

    pub(crate) fn open_show_settings(&mut self, key: &ShowKey, cx: &mut Context<Self>) {
        self.search_input.update(cx, |i, cx| i.set_text("", cx));
        self.search_results = None;
        self.scroll_to_folder = false;
        self.sheet = Some(Sheet::Show(key.clone()));
        cx.notify();
    }

    pub(crate) fn open_folder_settings(&mut self, key: &ShowKey, cx: &mut Context<Self>) {
        self.open_show_settings(key, cx);
        self.scroll_to_folder = true;
    }

    pub(crate) fn open_app_settings(&mut self, cx: &mut Context<Self>) {
        self.engine.send(Command::DetectPlayers);
        self.sheet = Some(Sheet::App);
        cx.notify();
    }

    pub(crate) fn close_sheet(&mut self, cx: &mut Context<Self>) {
        self.commit_username(self.user_input.read(cx).text().to_string(), cx);
        if self.sheet.take().is_some() {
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

    fn commit_username(&mut self, text: String, cx: &mut Context<Self>) {
        let text = text.trim().to_string();
        if self.settings_loaded && text != self.settings.anilist_user {
            self.change_settings(cx, |s| s.anilist_user = text);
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
            cx.background_executor().timer(Duration::from_millis(400)).await;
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
        } else if self.sheet.is_some() {
            self.close_sheet(cx);
            window.focus(&self.focus);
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

    /// "Syncing…", "Synced 2 min ago", or the error with a retry link.
    fn status_view(&self, cx: &mut Context<Self>) -> gpui::AnyElement {
        let quiet = div().text_size(theme::TEXT_SECONDARY).text_color(theme::nezumi());
        if self.status.syncing {
            return quiet.child("Syncing\u{2026}").into_any_element();
        }
        if let Some(error) = &self.status.error {
            return div()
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
                )
                .into_any_element();
        }
        match self.status.last_synced {
            Some(at) => quiet.child(format!("Synced {}", relative_time(at))).into_any_element(),
            None if !self.settings.anilist_user.is_empty() => {
                quiet.child("Not synced yet").into_any_element()
            }
            None => quiet.into_any_element(),
        }
    }

    fn top_bar(&self, cx: &mut Context<Self>) -> gpui::Div {
        let this = cx.entity().downgrade();
        let tab_index = if self.tab == Tab::Watching { 0 } else { 1 };
        div()
            .h(px(64.))
            .flex_none()
            .px(theme::GUTTER)
            .flex()
            .items_center()
            .gap(px(32.))
            .child(
                div()
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_size(px(20.))
                    .line_height(relative(1.1))
                    .child("tana"),
            )
            .child(tabs(
                vec![
                    TabItem { label: "Watching".into(), count: self.shelf.watching().len() },
                    TabItem { label: "Library".into(), count: self.shelf.library().len() },
                ],
                tab_index,
                move |ix, _window, cx| {
                    this.update(cx, |app, cx| {
                        app.tab = if ix == 0 { Tab::Watching } else { Tab::Library };
                        cx.notify();
                    })
                    .ok();
                },
            ))
            .child(div().flex_1())
            .children((!self.settings.library_dirs.is_empty()).then(|| {
                div().w(px(240.)).flex_none().child(self.filter.clone())
            }))
            .child(self.status_view(cx))
            .child(
                div()
                    .flex()
                    .gap(px(4.))
                    .child(icon_button("refresh", ICON_REFRESH).on_click(cx.listener(
                        |app, _, _, _| app.engine.send(Command::SyncNow),
                    )))
                    .child(icon_button("app-settings", ICON_GEAR).on_click(cx.listener(
                        |app, _, _, cx| app.open_app_settings(cx),
                    ))),
            )
    }

    fn content(&mut self, window: &Window, cx: &mut Context<Self>) -> gpui::AnyElement {
        if !self.settings_loaded {
            return div().size_full().into_any_element();
        }
        if self.settings.library_dirs.is_empty() {
            return self.first_run(cx);
        }
        let all = match self.tab {
            Tab::Watching => self.shelf.watching(),
            Tab::Library => self.shelf.library(),
        };
        if all.is_empty() {
            return match self.tab {
                Tab::Watching if self.settings.anilist_user.is_empty() => empty_state(
                    "Add your AniList username in Settings to see what you're watching.",
                    Some(
                        button_primary("open-settings", "Open settings", None)
                            .on_click(cx.listener(|app, _, _, cx| app.open_app_settings(cx)))
                            .into_any_element(),
                    ),
                )
                .into_any_element(),
                Tab::Watching => {
                    empty_state("Nothing on your Watching list yet.", None).into_any_element()
                }
                Tab::Library => {
                    empty_state("No anime found in your library folders yet.", None)
                        .into_any_element()
                }
            };
        }

        let query = self.filter_text.trim().to_lowercase();
        let layout = grid_layout(window.viewport_size().width);
        let capacity = poster_cache_capacity(window.viewport_size());
        self.posters.update(cx, |cache, _| cache.set_capacity(capacity));
        let sections = self.sections(&all, &query);
        let items = build_items(sections, layout.columns);

        // Re-measure when the list changes shape. A new snapshot with the same shape keeps the
        // scroll position; a new tab, filter or column count starts at the top.
        let shelf_ptr = Arc::as_ptr(&self.shelf) as usize;
        let sig = (self.tab, query, items.len(), layout.columns);
        if self.list_sig.as_ref() != Some(&sig) || self.list_shelf_ptr != shelf_ptr {
            let same_view = self.list_sig.as_ref().is_some_and(|s| {
                s.0 == sig.0 && s.1 == sig.1 && s.3 == sig.3
            });
            let top = self.list_state.logical_scroll_top();
            self.list_state.reset(items.len());
            if same_view {
                self.list_state.scroll_to(top);
            }
            self.list_sig = Some(sig);
            self.list_shelf_ptr = shelf_ptr;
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
            )
            .into_any_element()
        };

        div().size_full().pt(px(8.)).child(body).into_any_element()
    }

    /// Splits the tab's shows (already ordered) into named sections of indices into
    /// `shelf.shows`, applying the title filter.
    fn sections(&self, all: &[&Show], query: &str) -> Vec<(&'static str, Vec<usize>)> {
        let names: &[&'static str] = match self.tab {
            Tab::Watching => &["Up next", "Up to date", "Not downloaded"],
            Tab::Library => &["Watching", "Completed", "Other", "Not matched"],
        };
        let mut sections: Vec<(&'static str, Vec<usize>)> =
            names.iter().map(|n| (*n, Vec::new())).collect();
        for show in all {
            if !query.is_empty() && !show.title.to_lowercase().contains(query) {
                continue;
            }
            let Some(index) = self.shelf.shows.iter().position(|o| o.key == show.key) else {
                continue;
            };
            let section = match self.tab {
                Tab::Watching => match (&show.folder, show.next_episode) {
                    (Some(_), Some(_)) => 0,
                    (Some(_), None) => 1,
                    (None, _) => 2,
                },
                Tab::Library => match (&show.media, show.list_status) {
                    (None, _) => 3,
                    (_, Some(s)) if s.is_watching() => 0,
                    (_, Some(ListStatus::Completed)) => 1,
                    _ => 2,
                },
            };
            sections[section].1.push(index);
        }
        sections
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
                let top_bar = self.top_bar(cx);
                let content = self.content(window, cx);
                div()
                    .size_full()
                    .flex()
                    .flex_col()
                    .child(top_bar)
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
                div().size_full().child(self.render_show(&key, &images, cx)).into_any_element()
            }
        };

        let sheet_view = self.sheet_title().map(|title| {
            let this = cx.entity().downgrade();
            let body = self.sheet_body(cx);
            sheet(title, body, self.sheet_scroll.clone(), move |_window, cx| {
                this.update(cx, |app, cx| app.close_sheet(cx)).ok();
            })
        });

        let toasts: Vec<SharedString> = self.toasts.iter().map(|(_, m)| m.clone()).collect();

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
            if cx.windows().is_empty() {
                cx.quit();
            }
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
