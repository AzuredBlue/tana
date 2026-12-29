//! Everything the UI remembers: route, shelf, settings, toasts, image cache, per-screen state.

use std::collections::HashMap;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::{Duration, Instant};

use tana_core::boot::Boot;
use tana_core::engine::{Command, Event, ImageKind, SyncStatus};
use tana_core::images::poster_width_for_card;
use tana_core::library::{Shelf, Show, ShowKey};
use tana_core::model::{Media, Settings};
use tana_core::players::DetectedPlayer;
use tana_kit::{Color, ImageCache, Rect, Source, TextField};

use crate::engine_link::Link;
use crate::libraries::{self, HomeRow, Library};
use crate::screens::{card, home, library, onboarding, settings_app, settings_show, show};
use crate::theme;

#[derive(Debug, Clone, PartialEq)]
pub enum Route {
    Home,
    /// By library name.
    Library(String),
    Show(ShowKey),
    Onboarding,
    /// The app settings.
    Settings,
}

/// Panels over the current page.
#[derive(Debug, Clone, PartialEq)]
pub enum Sheet {
    ShowSettings(ShowKey),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ToastKind {
    Info,
    Error,
}

pub struct Toast {
    pub text: String,
    pub kind: ToastKind,
    pub until: Instant,
}

/// The container transform between a poster card and the show page: the poster moves from
/// where it was to where the new page draws it, over the page fading in.
#[derive(Debug, Clone, PartialEq)]
pub struct Flight {
    pub key: ShowKey,
    pub from: Rect,
    pub from_radius: f32,
    /// Where the page being shown draws this poster, set by it every frame.
    pub to: Option<Rect>,
    pub to_radius: f32,
    /// Towards a card (Back) rather than the show page.
    pub back: bool,
    /// The route change it belongs to (`AppState::route_gen`); none until the route changed.
    pub at_route: Option<u32>,
}

impl Flight {
    pub fn new(key: ShowKey, from: Rect, from_radius: f32, back: bool) -> Flight {
        Flight { key, from, from_radius, to: None, to_radius: from_radius, back, at_route: None }
    }
}

impl AppState {
    /// True when the page drawing `key`'s poster toward `back` should leave it to the flight,
    /// and claims the spot: `r` is where it would draw it. Only the first such poster claims.
    pub fn flight_target(&mut self, key: &ShowKey, back: bool, r: Rect, radius: f32) -> bool {
        match &mut self.flight {
            Some(f) if f.at_route.is_some() && f.back == back && &f.key == key => {
                if f.to.is_some_and(|t| t != r) {
                    return false;
                }
                f.to = Some(r);
                f.to_radius = radius;
                true
            }
            _ => false,
        }
    }
}

/// The open menu of a card.
#[derive(Debug, Clone, PartialEq)]
pub struct CardMenu {
    pub key: ShowKey,
    pub anchor: Rect,
}

pub struct AppState {
    pub route: Route,
    /// Where Back goes (top-level tab switches clear it).
    pub back: Vec<Route>,
    pub sheet: Option<Sheet>,
    /// The sheet that was just closed, drawn sliding out until its exit animation ends.
    pub sheet_exit: Option<Sheet>,
    /// Set by the sheet frame when its exit animation has finished.
    pub sheet_gone: bool,

    pub shelf: Arc<Shelf>,
    /// Bumped whenever `shelf` is replaced: what caches derived from it are keyed by.
    pub shelf_gen: u64,
    pub settings: Settings,
    pub settings_loaded: bool,
    pub status: SyncStatus,
    /// The engine has reported `status` at least once.
    pub status_known: bool,
    pub players: Vec<DetectedPlayer>,
    pub banners: HashMap<i32, PathBuf>,
    /// Banners already asked for (once per run).
    pub banners_asked: std::collections::HashSet<i32>,
    pub search_results: Option<(String, Vec<Media>)>,

    // derived from the shelf
    pub libs: Vec<Library>,
    pub assign: Vec<Option<usize>>,
    pub rows: Vec<HomeRow>,
    pub tints: Vec<Color>,

    pub toasts: Vec<Toast>,
    timer_req: Option<Duration>,

    pub images: Option<ImageCache>,
    pub scale: f32,
    pub size: (f32, f32),
    /// The area under the title bar.
    pub content: Rect,
    pub maximized: bool,

    pub filter: TextField,
    pub nav_more: bool,
    pub card_menu: Option<CardMenu>,
    /// A poster on its way between a card and the show page.
    pub flight: Option<Flight>,
    /// Bumped on every route change: keys the page transitions.
    pub route_gen: u32,
    pub pending_play: Option<(ShowKey, u32)>,
    /// Paths "opened" in a scripted run (the system opener is not started there).
    pub opened: Vec<PathBuf>,
    pub link: Link,
    /// `TANA_HOVER=<shelf index>` draws that show's cards as hovered (screenshots).
    pub force_hover: Option<usize>,

    pub home: home::State,
    pub library: library::State,
    pub show: show::State,
    pub settings_show: settings_show::State,
    pub settings_app: settings_app::State,
    pub onboarding: onboarding::State,
    pub picker: crate::picker::State,
}

impl AppState {
    pub fn new(boot: Option<Boot>) -> AppState {
        let (shelf, settings, loaded) = match boot {
            Some(b) => (b.shelf, b.settings, true),
            None => (Arc::new(Shelf { provisional: true, ..Default::default() }), Settings::default(), false),
        };
        let mut st = AppState {
            route: Route::Home,
            back: Vec::new(),
            sheet: None,
            sheet_exit: None,
            sheet_gone: false,
            shelf,
            shelf_gen: 0,
            settings,
            settings_loaded: loaded,
            status: SyncStatus::default(),
            status_known: false,
            players: Vec::new(),
            banners: HashMap::new(),
            banners_asked: Default::default(),
            search_results: None,
            libs: Vec::new(),
            assign: Vec::new(),
            rows: Vec::new(),
            tints: Vec::new(),
            toasts: Vec::new(),
            timer_req: None,
            images: None,
            scale: 1.0,
            size: (1280.0, 800.0),
            content: Rect::default(),
            maximized: false,
            filter: TextField::new("Filter shows"),
            nav_more: false,
            card_menu: None,
            flight: None,
            route_gen: 0,
            pending_play: None,
            opened: Vec::new(),
            link: Link::default(),
            force_hover: std::env::var("TANA_HOVER").ok().and_then(|v| v.parse().ok()),
            home: Default::default(),
            library: Default::default(),
            show: Default::default(),
            settings_show: Default::default(),
            settings_app: Default::default(),
            onboarding: Default::default(),
            picker: Default::default(),
        };
        st.rebuild();
        st.check_onboarding();
        st
    }

    /// `TANA_BOOT=<route>`: home, library[:name], show, settings, show-settings, onboarding.
    pub fn apply_boot_env(&mut self) {
        let Ok(spec) = std::env::var("TANA_BOOT") else { return };
        let (kind, arg) = spec.split_once(':').unwrap_or((spec.as_str(), ""));
        let first = self.shelf.shows.iter().find(|s| s.folder.is_some()).map(|s| s.key.clone());
        match kind {
            "library" => {
                let name = if arg.is_empty() { self.libs.iter().find(|l| !l.hidden).map(|l| l.name.clone()) } else { Some(arg.to_string()) };
                if let Some(n) = name {
                    self.route = Route::Library(n);
                }
            }
            "show" => {
                if let Some(k) = first {
                    self.route = Route::Show(k);
                }
            }
            // a made-up show with episodes, for screenshots (headless has no engine)
            "show-demo" => {
                self.shelf = Arc::new(show::demo_shelf(&self.shelf));
                self.shelf_gen += 1;
                self.rebuild();
                if let Some(s) = self.shelf.shows.first() {
                    self.route = Route::Show(s.key.clone());
                }
            }
            "settings" => {
                self.route = Route::Settings;
                self.link.send(Command::DetectPlayers);
            }
            "show-settings" => {
                if let Some(k) = first {
                    self.sheet = Some(Sheet::ShowSettings(k));
                }
            }
            "onboarding" => self.route = Route::Onboarding,
            _ => {}
        }
    }

    /// Recomputes what depends on the shelf: libraries, home rows, title tints.
    pub fn rebuild(&mut self) {
        (self.libs, self.assign) = libraries::libraries(&self.shelf, &self.settings);
        self.rows = libraries::home_rows(&self.shelf, &self.libs, &self.assign);
        self.tints = self.shelf.shows.iter().map(card::title_tint).collect();
        if !self.shelf.provisional {
            // a library hidden or gone is no page to be on, or to go back to
            let gone = |r: &Route| matches!(r, Route::Library(n) if !self.libs.iter().any(|l| &l.name == n && !l.hidden));
            self.back.retain(|r| !gone(r));
            if gone(&self.route) {
                self.route = Route::Home;
            }
        }
    }

    /// The open library or show has files in one of `Settings::resting_dirs`.
    pub fn route_rests(&self) -> bool {
        let rests = |show: &Show| {
            let folder = show.folder.as_ref();
            folder.is_some_and(|f| self.settings.resting_dirs.iter().any(|d| f.path.starts_with(d)))
        };
        match &self.route {
            Route::Library(name) => {
                let library = self.libs.iter().position(|l| &l.name == name);
                library.is_some() && self.shelf.shows.iter().zip(&self.assign).any(|(s, a)| *a == library && rests(s))
            }
            Route::Show(key) => self.show(key).is_some_and(rests),
            _ => false,
        }
    }

    /// Opens onboarding when the settings need it. True when it did.
    fn check_onboarding(&mut self) -> bool {
        // Both a library folder and an AniList username are required. The onboarding screen
        // leaves by itself once the name checked out.
        let needed = self.settings_loaded && !crate::screens::onboarding::complete(&self.settings) && self.route != Route::Onboarding;
        if needed {
            self.leave_settings();
            self.route = Route::Onboarding;
            self.onboarding = onboarding::State::default();
            self.close_sheet();
            self.finish_sheet_exit();
        }
        needed
    }

    /// A show that was linked or unlinked changes key (`Folder(path)` <-> `Media(id)`) but keeps
    /// its folder: follow it by that path so the page and the sheet stay where they are.
    fn migrate_keys(&mut self, old: &Shelf) {
        let new = Arc::clone(&self.shelf);
        let fix = |k: &mut ShowKey| {
            if let Some(n) = migrated_key(old, &new, k) {
                *k = n;
            }
        };
        if let Route::Show(k) = &mut self.route {
            fix(k);
        }
        for r in &mut self.back {
            if let Route::Show(k) = r {
                fix(k);
            }
        }
        for s in [&mut self.sheet, &mut self.sheet_exit].into_iter().flatten() {
            let Sheet::ShowSettings(k) = s;
            fix(k);
        }
        if let Some((k, _)) = &mut self.pending_play {
            fix(k);
        }
    }

    pub fn show(&self, key: &ShowKey) -> Option<&Show> {
        self.shelf.shows.iter().find(|s| &s.key == key)
    }

    /// Poster decode size in device pixels: exactly the card, so nothing is scaled at paint.
    pub fn poster_px(&self) -> (u32, u32) {
        let w = poster_width_for_card(theme::CARD_W, self.scale);
        (w, (w as f32 * 1.5).round() as u32)
    }

    /// Starts decoding the posters of the first screen (home, a window of `size` logical px) with
    /// the scale in `self.scale`, before the window exists, so the decode threads overlap the
    /// window setup and the posters are ready for the first frame. Whatever is not done by then
    /// pops in as usual: the first frame never waits. `waker` is called from the decode threads.
    pub fn prefetch_posters(&mut self, waker: Arc<dyn Fn() + Send + Sync>, size: (f64, f64)) {
        if self.route != Route::Home || self.shelf.shows.is_empty() {
            return;
        }
        let (pw, ph) = self.poster_px();
        // Cards across (the last one partly visible) and rows down (below the title bar; a row
        // is the heading plus a card plus the gap).
        let cols = (((size.0 as f32 - theme::GUTTER) / (theme::CARD_W + theme::CARD_GAP)).ceil() as usize).max(1);
        let rows = (((size.1 as f32 - theme::BAR_H) / (theme::CARD_TOTAL_H + 72.0)).ceil() as usize).max(1);
        let mut cache = ImageCache::new(8 << 20, waker);
        for row in self.rows.iter().take(rows) {
            for &i in row.shows.iter().take(cols) {
                let show = &self.shelf.shows[i];
                if let (Some(key), Some(path)) = (card::poster_key(show), &show.poster) {
                    cache.request(key, Source::Thumbed(path.clone()), pw, ph);
                }
                if row.key == libraries::CONTINUE {
                    crate::screens::home::prefetch_banner(&mut self.home, &mut cache, show, size.0 as f32, self.scale);
                }
            }
        }
        self.images = Some(cache);
    }

    pub fn set_scale(&mut self, scale: f32) {
        if (scale - self.scale).abs() < 0.001 {
            return;
        }
        let before = self.poster_px();
        self.scale = scale;
        if self.poster_px() != before {
            self.link.send(Command::SetPosterWidth(self.poster_px().0));
            if let Some(c) = &mut self.images {
                c.clear();
            }
        }
    }

    /// The top-level tab a page belongs to (a show keeps the tab it came from; the settings have
    /// none).
    pub fn current_tab(&self) -> Route {
        match &self.route {
            Route::Home | Route::Library(_) | Route::Settings => self.route.clone(),
            _ => self.back.iter().rev().find(|r| matches!(r, Route::Home | Route::Library(_))).cloned().unwrap_or(Route::Home),
        }
    }

    // ---- toasts ------------------------------------------------------------------------------

    pub fn toast(&mut self, text: impl Into<String>, kind: ToastKind) {
        let life = Duration::from_secs(if kind == ToastKind::Error { 6 } else { 3 });
        self.toasts.push(Toast { text: text.into(), kind, until: tana_kit::app::clock() + life });
        if self.toasts.len() > 3 {
            self.toasts.remove(0);
        }
        self.timer_req = Some(life + Duration::from_millis(20));
    }

    /// Drops expired toasts; true when any went. Asks for a timer for the rest.
    pub fn prune_toasts(&mut self) -> bool {
        let now = tana_kit::app::clock();
        let n = self.toasts.len();
        self.toasts.retain(|t| t.until > now);
        if let Some(next) = self.toasts.iter().map(|t| t.until).min() {
            self.timer_req = Some(next.saturating_duration_since(now) + Duration::from_millis(20));
        }
        self.toasts.len() != n
    }

    /// A timer the app should arm (`Cx::after`) for toast expiry.
    pub fn take_timer(&mut self) -> Option<Duration> {
        self.timer_req.take()
    }

    // ---- engine ------------------------------------------------------------------------------

    /// Applies an engine event (the ones that need the window are handled by the caller first).
    /// Returns whether the screen may have changed: an unchanged status or settings (the engine
    /// repeats them at startup) must not cost a repaint, which is the memory peak.
    pub fn on_engine(&mut self, ev: Event) -> bool {
        match ev {
            Event::Status(s) if self.status_known && self.status == s => return false,
            // Set here before they were sent: only now is it time for onboarding, if they need it.
            Event::Settings(s) if self.settings_loaded && self.settings == s => return self.check_onboarding(),
            _ => {}
        }
        let mut redraw = true;
        match ev {
            Event::Shelf(shelf) => {
                let old = std::mem::replace(&mut self.shelf, shelf);
                let route_before = self.route.clone();
                // Derived state is always rebuilt below; only the repaint can be skipped, and
                // only when a card page cannot look different (see `same_cards`).
                let same = self.overlay_free() && same_cards(&old, &self.shelf);
                self.shelf_gen += 1;
                self.rebuild();
                self.migrate_keys(&old);
                if let Route::Show(k) = &self.route
                    && self.show(k).is_none()
                    && !self.shelf.provisional
                {
                    self.route = Route::Home;
                }
                if !self.shelf.provisional {
                    // nor is a show that left a page to go back to
                    let shows = &self.shelf.shows;
                    self.back.retain(|r| !matches!(r, Route::Show(k) if !shows.iter().any(|s| s.key == *k)));
                }
                if !self.shelf.provisional
                    && let Some((key, episode)) = self.pending_play.take()
                {
                    self.link.send(Command::Play { key, episode });
                }
                if same && self.route == route_before {
                    redraw = false;
                }
            }
            Event::Status(s) => {
                // A card page shows only trouble (the title bar), and "syncing" while it is empty:
                // a sync in the background that goes well draws nothing.
                let quiet = |s: &SyncStatus| s.error.is_none() && !s.unknown_user;
                redraw = !(self.overlay_free() && !self.shelf.shows.is_empty() && quiet(&self.status) && quiet(&s));
                self.status = s;
                self.status_known = true;
            }
            Event::Toast(t) => self.toast(t, ToastKind::Info),
            Event::SearchResults { query, results } => self.search_results = Some((query, results)),
            Event::Players(p) => self.players = p,
            Event::ImageReady { media_id, kind, path } => match kind {
                ImageKind::Poster => {
                    if let Some(c) = &mut self.images {
                        c.remove(media_id as u64);
                    }
                }
                ImageKind::Banner => {
                    self.banners.insert(media_id, path);
                }
            },
            Event::Settings(s) => {
                self.settings = s;
                self.settings_loaded = true;
                self.rebuild();
                self.check_onboarding();
            }
            Event::Playing | Event::AlreadyRunning => {}
        }
        redraw
    }

    /// Nothing is open over a card page that reads more of a show than a card draws: the route is
    /// home or a library, and there is no sheet (also while one slides out), card menu or
    /// filter hit list to keep in sync.
    fn overlay_free(&self) -> bool {
        matches!(self.route, Route::Home | Route::Library(_))
            && self.sheet.is_none()
            && self.sheet_exit.is_none()
            && self.card_menu.is_none()
    }

    /// Whether `show` matches the filter text (case-insensitive substring of either title or
    /// the folder name).
    pub fn title_filter(q: &str) -> impl Fn(&Show) -> bool + use<> {
        let q = q.trim().to_lowercase();
        move |show| {
            let has = |s: &str| s.to_lowercase().contains(&q);
            has(&show.title)
                || show.folder.as_ref().is_some_and(|f| has(&f.name))
                || show.media.as_ref().is_some_and(|m| {
                    has(&m.title_romaji) || m.title_english.as_deref().is_some_and(has) || m.title_native.as_deref().is_some_and(has)
                })
        }
    }
}

/// Whether `new` draws the same cards as `old`: the same shows in the same order with equal
/// card data, i.e. everything the boot file keeps (`Show::for_boot`, so a field added to `Show`
/// is compared too), and the same folder lists. The file lists and long texts differ between the
/// boot shelf and the first scan but only the show page reads them. When in doubt: `false`.
fn same_cards(old: &Shelf, new: &Shelf) -> bool {
    old.shows.len() == new.shows.len()
        && old.unlinked_folders == new.unlinked_folders
        && old.missing_dirs == new.missing_dirs
        // an empty shelf draws a skeleton while provisional
        && (old.provisional == new.provisional || !new.shows.is_empty())
        && old.shows.iter().zip(&new.shows).all(|(a, b)| a.key == b.key && a.title == b.title && a.for_boot() == b.for_boot())
}

/// Where the show `key` of `old` went in `new`: the same folder under another key. `None` when
/// the key still exists, or the show is gone, or it never had a folder.
fn migrated_key(old: &Shelf, new: &Shelf, key: &ShowKey) -> Option<ShowKey> {
    if new.shows.iter().any(|s| &s.key == key) {
        return None;
    }
    let path = &old.shows.iter().find(|s| &s.key == key)?.folder.as_ref()?.path;
    new.shows.iter().find(|s| s.folder.as_ref().is_some_and(|f| &f.path == path)).map(|s| s.key.clone())
}

#[cfg(test)]
pub mod tests {
    use super::*;
    use tana_core::library::ProgressSource;
    use tana_core::scan::FolderScan;

    fn show(key: ShowKey, path: &str) -> Show {
        blank_show(key, path, "")
    }

    /// A show named "T" with an empty folder and nothing else, for tests to fill in.
    pub fn blank_show(key: ShowKey, path: &str, category: &str) -> Show {
        Show {
            key,
            title: "T".into(),
            media: None,
            folder: Some(FolderScan { path: path.into(), name: "T".into(), files: Vec::new(), modified: 0, category: category.into() }),
            list_status: None,
            episodes: Vec::new(),
            extras: Vec::new(),
            offset: 0,
            offset_manual: false,
            progress: 0,
            progress_source: ProgressSource::None,
            next_episode: None,
            unwatched_downloaded: 0,
            total_episodes: None,
            last_file_at: 0,
            last_watched_at: 0,
            poster: None,
            banner: None,
            category: category.into(),
            more_folders: Vec::new(),
            shares_folder: false,
        }
    }

    fn shelf(shows: Vec<Show>) -> Arc<Shelf> {
        Arc::new(Shelf { shows, ..Default::default() })
    }

    #[test]
    fn linking_a_show_keeps_the_page_and_the_sheet() {
        let folder = ShowKey::Folder("/lib/Unknown".into());
        let mut st = AppState::new(None);
        st.on_engine(Event::Shelf(shelf(vec![show(folder.clone(), "/lib/Unknown")])));
        st.route = Route::Show(folder.clone());
        st.sheet = Some(Sheet::ShowSettings(folder.clone()));

        // linked: the same folder, now a media entry
        st.on_engine(Event::Shelf(shelf(vec![show(ShowKey::Media(7), "/lib/Unknown")])));
        assert_eq!(st.route, Route::Show(ShowKey::Media(7)));
        assert_eq!(st.sheet, Some(Sheet::ShowSettings(ShowKey::Media(7))));

        // unlinked again
        st.on_engine(Event::Shelf(shelf(vec![show(folder.clone(), "/lib/Unknown")])));
        assert_eq!(st.route, Route::Show(folder));

        // a show that really left the shelf still sends you home
        st.on_engine(Event::Shelf(shelf(Vec::new())));
        assert_eq!(st.route, Route::Home);
    }

    #[test]
    fn every_shelf_bumps_the_generation() {
        let mut st = AppState::new(None);
        let g = st.shelf_gen;
        st.on_engine(Event::Shelf(shelf(Vec::new())));
        st.on_engine(Event::Shelf(shelf(Vec::new())));
        assert_eq!(st.shelf_gen, g + 2);
    }

    #[test]
    fn a_sync_that_goes_well_repaints_only_where_it_shows() {
        let quiet = |at| SyncStatus { last_synced: Some(at), ..Default::default() };
        let syncing = SyncStatus { syncing: true, ..quiet(1) };
        let failed = SyncStatus { error: Some("offline".into()), ..quiet(1) };
        let mut st = AppState::new(None);

        // an empty page shows a skeleton while it syncs
        assert!(st.on_engine(Event::Status(syncing.clone())));
        assert!(st.on_engine(Event::Status(quiet(1))));

        // over cards only trouble shows, when it comes and when it goes
        st.on_engine(Event::Shelf(shelf(vec![show(ShowKey::Media(7), "/lib/A")])));
        assert!(!st.on_engine(Event::Status(syncing.clone())));
        assert!(!st.on_engine(Event::Status(quiet(2))));
        assert_eq!(st.status, quiet(2), "the status is kept anyway");
        assert!(st.on_engine(Event::Status(failed)));
        assert!(st.on_engine(Event::Status(quiet(3))));
        assert!(st.on_engine(Event::Status(SyncStatus { unknown_user: true, ..quiet(3) })));
        assert!(st.on_engine(Event::Status(quiet(3))));

        // the settings page says when the last sync was
        st.route = Route::Settings;
        assert!(st.on_engine(Event::Status(syncing)));
    }

    #[test]
    fn a_shelf_that_draws_the_same_cards_skips_the_repaint_but_rebuilds() {
        let k = ShowKey::Media(7);
        let mut st = AppState::new(None);
        assert!(st.on_engine(Event::Shelf(shelf(vec![show(k.clone(), "/lib/A")]))));
        let g = st.shelf_gen;

        // the same card data (the file lists and texts are not drawn on a card page)
        let mut same = show(k.clone(), "/lib/A");
        same.episodes = Vec::new();
        assert!(!st.on_engine(Event::Shelf(shelf(vec![same]))));
        assert_eq!(st.shelf_gen, g + 1, "derived state is rebuilt anyway");

        // a visible change repaints
        let mut changed = show(k.clone(), "/lib/A");
        changed.progress = 3;
        assert!(st.on_engine(Event::Shelf(shelf(vec![changed.clone()]))));

        // an open sheet or page reads more of the show: always repaint
        st.sheet = Some(Sheet::ShowSettings(k.clone()));
        assert!(st.on_engine(Event::Shelf(shelf(vec![changed.clone()]))));
        st.sheet = None;
        st.route = Route::Show(k);
        assert!(st.on_engine(Event::Shelf(shelf(vec![changed]))));
    }

    #[test]
    fn a_show_that_left_the_shelf_is_no_page_to_go_back_to() {
        let (gone, kept) = (ShowKey::Folder("/lib/A".into()), ShowKey::Folder("/lib/B".into()));
        let mut st = AppState::new(None);
        st.on_engine(Event::Shelf(shelf(vec![show(gone.clone(), "/lib/A"), show(kept.clone(), "/lib/B")])));
        st.back = vec![Route::Home, Route::Show(gone), Route::Show(kept.clone())];
        st.route = Route::Settings;
        st.on_engine(Event::Shelf(shelf(vec![show(kept.clone(), "/lib/B")])));
        assert_eq!(st.back, [Route::Home, Route::Show(kept)]);
        assert_eq!(st.route, Route::Settings);
    }

    #[test]
    fn only_pages_with_files_in_a_resting_folder_read_it() {
        let (slow, fast) = (ShowKey::Folder("/slow/Series/A".into()), ShowKey::Folder("/fast/B".into()));
        let mut st = AppState::new(None);
        st.on_engine(Event::Settings(Settings {
            library_dirs: vec!["/slow/".into(), "/fast".into()],
            resting_dirs: ["/slow/".into()].into(),
            anilist_user: "me".into(),
            ..Settings::default()
        }));
        let mut a = show(slow.clone(), "/slow/Series/A");
        a.category = "Series".into();
        st.on_engine(Event::Shelf(shelf(vec![a, show(fast.clone(), "/fast/B")])));
        for (route, rests) in [
            (Route::Home, false),
            (Route::Library("Series".into()), true),
            (Route::Library("fast".into()), false),
            (Route::Library("gone".into()), false),
            (Route::Show(slow), true),
            (Route::Show(fast), false),
        ] {
            st.route = route.clone();
            assert_eq!(st.route_rests(), rests, "{route:?}");
        }
    }

    #[test]
    fn removing_the_last_folder_opens_onboarding() {
        let mut st = AppState::new(None);
        let full = Settings { library_dirs: vec!["/lib".into()], anilist_user: "me".into(), ..Settings::default() };
        st.on_engine(Event::Settings(full.clone()));
        st.onboarding.step = 1;
        st.route = Route::Settings;
        let none = Settings { library_dirs: Vec::new(), ..full };
        st.set_settings(none.clone());
        // the engine answers with the settings the app already shows
        assert!(st.on_engine(Event::Settings(none)));
        assert_eq!((st.route, st.onboarding.step), (Route::Onboarding, 0));
    }
}
