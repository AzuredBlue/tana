//! The engine: one thread that owns the user's data, the AniList cache, the last scan and the
//! watcher. The UI sends [`Command`]s through an [`EngineHandle`] and receives [`Event`]s through
//! the callback given to [`spawn`]; it never touches the state itself.
//!
//! Everything periodic runs from the loop with `recv_timeout`, so there are no timer threads.
//! Network work is done in small steps (one search batch per turn) and commands are always read
//! first, so a slow or rate-limited AniList never blocks the UI's requests.

use std::collections::{HashMap, HashSet};
use std::path::{Path, PathBuf};
use std::sync::mpsc::{self, Receiver, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use crate::anilist::{AniList, AniListError};
use crate::images;
use crate::library::{self, Shelf, ShowKey};
use crate::model::{Cache, ListEntry, Media, PlayerChoice, Settings, UserData, now};
use crate::players::{self, DetectedPlayer};
use crate::scan::{self, FolderScan};
use crate::store;
use crate::watch::LibraryWatcher;
use crate::paths;

/// Folders searched per AniList request.
const SEARCH_BATCH: usize = 6;
/// Least time between two `Shelf` events.
const EMIT_GAP: Duration = Duration::from_millis(250);
/// Wait after a change before saving.
const SAVE_DELAY: Duration = Duration::from_secs(1);
const FULL_SYNC_EVERY: i64 = 24 * 3600;
const FOCUS_STALE_SECS: i64 = 120;
const MEDIA_REFRESH_EVERY: i64 = 3600;
/// How long a walk of the search roots is reused: a download makes the watcher rescan every
/// couple of seconds, and the walk can cover thousands of folders.
const SEARCH_WALK_TTL: Duration = Duration::from_secs(600);

// ---------------------------------------------------------------------------------------------
// Public API
// ---------------------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ImageKind {
    Poster,
    Banner,
}

#[derive(Debug, Clone)]
pub enum Command {
    SetFocused(bool),
    /// Light sync now (full if never synced or the user changed). Also looks again for folders
    /// still unmatched.
    SyncNow,
    Rescan,
    UpdateSettings(Settings),
    /// Manual: tie this folder to the show's media (`key` must be `ShowKey::Media`).
    LinkFolder { key: ShowKey, folder: PathBuf },
    /// Manual: tie a folder to a media chosen from search results.
    LinkMedia { folder: PathBuf, media_id: i32 },
    /// Manual link with no media: stays unmatched, never auto-matched.
    Unlink { folder: PathBuf },
    /// Forget the link entirely: automatic matching again.
    ResetLink { folder: PathBuf },
    SetOffset { folder: PathBuf, offset: Option<i32> },
    SetProgress { key: ShowKey, episode: u32 },
    /// Opens the best file of the episode. Progress moves only if the player stays open long
    /// enough (see [`counts_as_watched`]).
    Play { key: ShowKey, episode: u32 },
    PlayFile { key: ShowKey, path: PathBuf, episode: Option<u32> },
    /// Sent by the thread that waits on the player: it closed after `elapsed`.
    PlayerClosed { key: ShowKey, episode: u32, elapsed: Duration },
    Search { query: String },
    DetectPlayers,
    /// The show page opened: download the banner if missing.
    WantBanner { media_id: i32 },
    /// Flush saves and stop.
    Shutdown,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub struct SyncStatus {
    pub syncing: bool,
    /// Epoch seconds of the last good list sync.
    pub last_synced: Option<i64>,
    /// A message for the user when the last attempt failed.
    pub error: Option<String>,
    /// Epoch seconds of the next automatic retry, when one is planned.
    pub retry_at: Option<i64>,
}

#[derive(Debug, Clone)]
pub enum Event {
    Shelf(Arc<Shelf>),
    Status(SyncStatus),
    Toast(String),
    SearchResults { query: String, results: Vec<Media> },
    Players(Vec<DetectedPlayer>),
    ImageReady { media_id: i32, kind: ImageKind, path: PathBuf },
    Settings(Settings),
    /// The player was launched. `timed`: its closing will be reported with `PlayerClosed`.
    Playing { timed: bool },
    /// A timed player closed and the engine has decided whether the episode counted.
    PlayerClosed,
}

#[derive(Clone)]
pub struct EngineHandle {
    tx: Sender<Msg>,
}

impl EngineHandle {
    /// Queues a command. Never blocks; after the engine stopped it does nothing.
    pub fn send(&self, command: Command) {
        let _ = self.tx.send(Msg::Cmd(command));
    }
}

/// What the engine needs from AniList. Implemented by [`AniList`]; tests use a fake.
pub trait AniListApi: Send {
    fn fetch_list_full(&self, user: &str) -> crate::anilist::Result<(Vec<ListEntry>, Vec<Media>)>;
    fn fetch_list_light(&self, user: &str) -> crate::anilist::Result<Vec<ListEntry>>;
    fn fetch_media(&self, ids: &[i32]) -> crate::anilist::Result<Vec<Media>>;
    fn search_many(&self, queries: &[String]) -> crate::anilist::Result<Vec<Vec<Media>>>;
    /// One search the user typed.
    fn search_by_hand(&self, query: &str) -> crate::anilist::Result<Vec<Media>> {
        Ok(self.search_many(&[query.to_string()])?.pop().unwrap_or_default())
    }
}

impl AniListApi for AniList {
    fn fetch_list_full(&self, user: &str) -> crate::anilist::Result<(Vec<ListEntry>, Vec<Media>)> {
        AniList::fetch_list_full(self, user)
    }
    fn fetch_list_light(&self, user: &str) -> crate::anilist::Result<Vec<ListEntry>> {
        AniList::fetch_list_light(self, user)
    }
    fn fetch_media(&self, ids: &[i32]) -> crate::anilist::Result<Vec<Media>> {
        AniList::fetch_media(self, ids)
    }
    fn search_many(&self, queries: &[String]) -> crate::anilist::Result<Vec<Vec<Media>>> {
        AniList::search_many(self, queries)
    }
    fn search_by_hand(&self, query: &str) -> crate::anilist::Result<Vec<Media>> {
        AniList::search_by_hand(self, query)
    }
}

/// Where the engine keeps its files.
#[derive(Debug, Clone)]
pub struct Dirs {
    pub user_file: PathBuf,
    pub cache_file: PathBuf,
    pub posters_dir: PathBuf,
    pub banners_dir: PathBuf,
}

impl Dirs {
    /// The real config and cache folders for this OS.
    pub fn system() -> Self {
        Self {
            user_file: paths::user_file(),
            cache_file: paths::cache_file(),
            posters_dir: paths::posters_dir(),
            banners_dir: paths::banners_dir(),
        }
    }

    /// Everything under one folder (tests, the dump example).
    pub fn under(root: &Path) -> Self {
        Self {
            user_file: root.join("config").join("user.json"),
            cache_file: root.join("cache").join("cache.json"),
            posters_dir: root.join("cache").join("posters"),
            banners_dir: root.join("cache").join("banners"),
        }
    }
}

/// Starts the player. `Some` is a waiter that blocks until the player closes (it runs on its own
/// thread); `None` means this launch cannot be timed.
pub type Launcher = Arc<dyn Fn(&PlayerChoice, &Path) -> anyhow::Result<Option<players::Waiter>> + Send + Sync>;
pub type ImageFetcher = Arc<dyn Fn(&Media, ImageKind, &Path, u32) -> anyhow::Result<Option<PathBuf>> + Send + Sync>;

/// Everything [`spawn_with`] needs; [`Config::new`] fills in the real player and image download.
pub struct Config {
    pub dirs: Dirs,
    pub api: Box<dyn AniListApi>,
    pub launcher: Launcher,
    pub fetch_image: ImageFetcher,
    /// Width in device pixels the posters are kept at (see `images::poster_width_for_scale`).
    pub poster_width: u32,
    /// Watch the library folders for changes.
    pub watch: bool,
}

impl Config {
    pub fn new(dirs: Dirs, api: Box<dyn AniListApi>) -> Self {
        let agent = images::image_agent();
        Self {
            dirs,
            api,
            launcher: Arc::new(|choice, file| players::launch(choice, file)),
            fetch_image: Arc::new(move |media, kind, dir, width| match kind {
                ImageKind::Poster => images::ensure_poster(Some(&agent), media, dir, width),
                ImageKind::Banner => images::ensure_banner(Some(&agent), media, dir),
            }),
            poster_width: images::POSTER_WIDTH,
            watch: true,
        }
    }
}

/// Starts the engine on the real folders and the real AniList. The first `Shelf` (from the cache
/// and a scan, before any network) arrives right after.
pub fn spawn(on_event: impl Fn(Event) + Send + 'static, poster_width: u32) -> EngineHandle {
    if let Err(e) = paths::ensure_dirs() {
        log::warn!("cannot create tana's folders: {e}");
    }
    let mut config = Config::new(Dirs::system(), Box::new(AniList::new()));
    config.poster_width = poster_width;
    spawn_with(config, on_event)
}

/// Same with injected folders, AniList backend, player launcher and image download.
pub fn spawn_with(config: Config, on_event: impl Fn(Event) + Send + 'static) -> EngineHandle {
    let (tx, rx) = mpsc::channel();
    let handle = EngineHandle { tx: tx.clone() };
    let result = std::thread::Builder::new().name("tana-engine".into()).spawn(move || {
        let mut engine = Engine::new(config, Box::new(on_event), tx);
        engine.run(rx);
    });
    if let Err(e) = result {
        log::error!("cannot start the engine thread: {e}");
    }
    handle
}

// ---------------------------------------------------------------------------------------------
// Internals
// ---------------------------------------------------------------------------------------------

enum Msg {
    Cmd(Command),
    ImageDone { media_id: i32, kind: ImageKind, path: Option<PathBuf> },
}

struct ImageJob {
    media: Media,
    kind: ImageKind,
    width: u32,
}

/// Query text AniList searches are cached under.
fn simplify_query(q: &str) -> String {
    let spaced: String = q
        .to_lowercase()
        .chars()
        .map(|c| if c.is_alphanumeric() { c } else { ' ' })
        .collect();
    spaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// The title in a folder's files, when it differs from the folder's own name: a second thing to
/// search for.
fn second_query(folder: &FolderScan) -> Option<String> {
    let title = folder
        .files
        .iter()
        .find(|f| !f.in_subfolder && !f.parsed.extra && !f.parsed.title.is_empty())
        .map(|f| f.parsed.title.clone())?;
    let first = simplify_query(&library::search_query_for(folder));
    (simplify_query(&title) != first && !simplify_query(&title).is_empty()).then_some(title)
}

fn retry_delay(fails: u32) -> i64 {
    (60i64 << fails.min(4)).min(900)
}

/// Episode length assumed when AniList has none.
const DEFAULT_EPISODE_MINUTES: u32 = 24;
/// A player that exits sooner than this was a launcher handing the file to a running instance
/// (single-instance VLC, say), not a viewing: it is not timed.
const NOT_TIMED_BELOW: Duration = Duration::from_secs(10);

/// Whether a player open for `elapsed` means the episode was watched: at least 2/3 of the
/// episode's length (`episode_minutes` from AniList, 24 when unknown), and not a near-instant exit.
pub fn counts_as_watched(elapsed: Duration, episode_minutes: Option<u32>) -> bool {
    if elapsed < NOT_TIMED_BELOW {
        return false;
    }
    let minutes = episode_minutes.filter(|&m| m > 0).unwrap_or(DEFAULT_EPISODE_MINUTES);
    elapsed.as_secs() * 3 >= u64::from(minutes) * 60 * 2
}

/// When the next automatic list sync is due (epoch seconds). AniList is only polled while the
/// window is focused: unfocused, nothing is scheduled (focusing again syncs if the last one is
/// stale). A pending retry counts as a sync.
fn next_sync_due(has_user: bool, focused: bool, retry: Option<i64>, last: i64, sync_minutes: u32) -> Option<i64> {
    if !has_user || !focused {
        return None;
    }
    retry.or(Some(last + i64::from(sync_minutes.max(1)) * 60))
}

fn secs_until(t: i64, now_s: i64) -> Duration {
    Duration::from_secs((t - now_s).max(0) as u64)
}

fn min_opt(a: Option<Duration>, b: Duration) -> Option<Duration> {
    Some(a.map_or(b, |a| a.min(b)))
}

fn display_path(path: &Path) -> PathBuf {
    let Ok(canon) = std::fs::canonicalize(path) else {
        return path.to_path_buf();
    };
    #[cfg(windows)]
    if let Some(s) = canon.to_str()
        && let Some(rest) = s.strip_prefix(r"\\?\")
        && rest.as_bytes().get(1) == Some(&b':')
    {
        return PathBuf::from(rest);
    }
    canon
}

struct Engine {
    on_event: Box<dyn Fn(Event) + Send>,
    tx: Sender<Msg>,
    dirs: Dirs,
    api: Box<dyn AniListApi>,
    launcher: Launcher,
    watch_enabled: bool,

    user: UserData,
    cache: Cache,
    library_scans: Vec<FolderScan>,
    scans: Vec<FolderScan>,
    /// The last walk of the search roots, and when it was made.
    search_dirs_cache: Option<(Instant, Vec<scan::CandidateDir>)>,
    extra_scan_cache: HashMap<String, Vec<FolderScan>>,
    watcher: Option<LibraryWatcher>,
    shelf: Arc<Shelf>,
    focused: bool,
    status: SyncStatus,
    status_from_sync: bool,
    fails: u32,

    // Scheduling (epoch seconds unless Instant).
    sync_due: Option<i64>,
    sync_retry: Option<i64>,
    last_attempt: Option<i64>,
    search_retry_at: i64,
    save_at: Option<Instant>,
    last_emit: Option<Instant>,

    // Work flags.
    shelf_dirty: bool,
    user_dirty: bool,
    cache_dirty: bool,
    /// The last scan found a library folder missing (an unmounted drive).
    scan_missed_dirs: bool,
    missing_check: bool,
    missing_tried: HashSet<i32>,
    search_queue: Vec<PathBuf>,
    second_queue: Vec<PathBuf>,

    // Images.
    image_tx: Sender<ImageJob>,
    image_tried: HashSet<(i32, ImageKind)>,
    poster_width: u32,
    /// Posters whose file was checked against `poster_width` (the check reads the JPEG header).
    poster_ok: HashSet<i32>,
}

impl Engine {
    fn new(config: Config, on_event: Box<dyn Fn(Event) + Send>, tx: Sender<Msg>) -> Self {
        let Config { dirs, api, launcher, fetch_image, poster_width, watch } = config;
        for dir in [&dirs.posters_dir, &dirs.banners_dir] {
            let _ = std::fs::create_dir_all(dir);
        }
        let user = store::load_user_from(&dirs.user_file);
        let mut cache = store::load_cache_from(&dirs.cache_file);
        if cache.list_user != user.settings.anilist_user.trim() {
            cache.list.clear();
            cache.list_user.clear();
            cache.list_synced_at = 0;
            cache.list_full_at = 0;
        }

        // Image pool: two threads share one job queue and report back through the main channel.
        let (image_tx, image_rx) = mpsc::channel::<ImageJob>();
        let image_rx = Arc::new(Mutex::new(image_rx));
        for n in 0..2 {
            let rx = Arc::clone(&image_rx);
            let tx = tx.clone();
            let fetch = Arc::clone(&fetch_image);
            let posters = dirs.posters_dir.clone();
            let banners = dirs.banners_dir.clone();
            let _ = std::thread::Builder::new().name(format!("tana-images-{n}")).spawn(move || {
                loop {
                    let job = match rx.lock() {
                        Ok(rx) => rx.recv(),
                        Err(_) => return,
                    };
                    let Ok(job) = job else { return };
                    let dir = match job.kind {
                        ImageKind::Poster => &posters,
                        ImageKind::Banner => &banners,
                    };
                    let path = match fetch(&job.media, job.kind, dir, job.width) {
                        Ok(p) => p,
                        Err(e) => {
                            log::warn!("image for {} failed: {e:#}", job.media.id);
                            None
                        }
                    };
                    if tx.send(Msg::ImageDone { media_id: job.media.id, kind: job.kind, path }).is_err() {
                        return;
                    }
                }
            });
        }

        let status = SyncStatus {
            last_synced: Some(cache.list_synced_at).filter(|&t| t > 0),
            ..Default::default()
        };
        Self {
            on_event,
            tx,
            dirs,
            api,
            launcher,
            watch_enabled: watch,
            user,
            cache,
            library_scans: Vec::new(),
            scans: Vec::new(),
            search_dirs_cache: None,
            extra_scan_cache: HashMap::new(),
            watcher: None,
            shelf: Arc::new(Shelf::default()),
            focused: true,
            status,
            status_from_sync: false,
            fails: 0,
            sync_due: None,
            sync_retry: None,
            last_attempt: None,
            search_retry_at: 0,
            save_at: None,
            last_emit: None,
            shelf_dirty: false,
            user_dirty: false,
            cache_dirty: false,
            scan_missed_dirs: false,
            missing_check: false,
            missing_tried: HashSet::new(),
            search_queue: Vec::new(),
            second_queue: Vec::new(),
            image_tx,
            image_tried: HashSet::new(),
            poster_width,
            poster_ok: HashSet::new(),
        }
    }

    fn emit(&self, event: Event) {
        (self.on_event)(event);
    }

    fn toast(&self, text: impl Into<String>) {
        self.emit(Event::Toast(text.into()));
    }

    fn emit_status(&self) {
        self.emit(Event::Status(self.status.clone()));
    }

    // ---- loop ----

    fn run(&mut self, rx: Receiver<Msg>) {
        // The first shelf comes from the cache and the folders only: no network yet.
        self.start_watcher();
        self.rescan_folders();
        self.emit(Event::Settings(self.user.settings.clone()));
        self.emit_status();
        self.emit_shelf();
        self.reschedule_sync();

        loop {
            let message = match self.next_due() {
                Some(wait) => rx.recv_timeout(wait),
                None => rx.recv().map_err(|_| RecvTimeoutError::Disconnected),
            };
            match message {
                Ok(msg) => {
                    if self.handle(msg) {
                        break;
                    }
                    // Commands before background work.
                    let mut stop = false;
                    while let Ok(msg) = rx.try_recv() {
                        if self.handle(msg) {
                            stop = true;
                            break;
                        }
                    }
                    if stop {
                        break;
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => break,
            }
            self.tick();
        }
        self.save(true);
    }

    fn next_due(&self) -> Option<Duration> {
        let now_s = now();
        let mut best = None;
        if let Some(t) = self.sync_due {
            best = min_opt(best, secs_until(t, now_s));
        }
        if let Some(t) = self.refresh_due() {
            best = min_opt(best, secs_until(t, now_s));
        }
        if self.wants_search() {
            best = min_opt(best, secs_until(self.search_retry_at, now_s));
        }
        if self.shelf_dirty {
            let at = self.last_emit.map_or(Instant::now(), |t| t + EMIT_GAP);
            best = min_opt(best, at.saturating_duration_since(Instant::now()));
        }
        if let Some(at) = self.save_at {
            best = min_opt(best, at.saturating_duration_since(Instant::now()));
        }
        best
    }

    fn tick(&mut self) {
        let now_s = now();
        if self.sync_due.is_some_and(|t| t <= now_s) {
            self.do_sync();
        }
        if self.refresh_due().is_some_and(|t| t <= now_s) {
            self.do_refresh();
        }
        if self.wants_search() && now() >= self.search_retry_at {
            self.step_search();
        }
        if self.shelf_dirty && self.last_emit.is_none_or(|t| t.elapsed() >= EMIT_GAP) {
            self.emit_shelf();
        }
        if self.save_at.is_some_and(|at| Instant::now() >= at) {
            self.save(false);
        }
    }

    fn wants_search(&self) -> bool {
        self.missing_check || !self.search_queue.is_empty() || !self.second_queue.is_empty()
    }

    // ---- commands ----

    /// Returns true to stop the loop.
    fn handle(&mut self, msg: Msg) -> bool {
        match msg {
            Msg::ImageDone { media_id, kind, path } => {
                if let Some(path) = path {
                    if kind == ImageKind::Poster {
                        self.poster_ok.insert(media_id);
                    }
                    self.emit(Event::ImageReady { media_id, kind, path });
                    self.shelf_dirty = true;
                }
            }
            Msg::Cmd(cmd) => return self.command(cmd),
        }
        false
    }

    fn command(&mut self, cmd: Command) -> bool {
        match cmd {
            Command::Shutdown => return true,
            Command::SetFocused(focused) => {
                self.focused = focused;
                self.reschedule_sync();
                if focused && self.scan_missed_dirs {
                    // A drive that was not mounted may be now: scan again and watch it.
                    self.search_dirs_cache = None;
                    self.start_watcher();
                    self.rescan_folders();
                }
                if focused
                    && self.sync_retry.is_none()
                    && !self.user.settings.anilist_user.trim().is_empty()
                    && now() - self.cache.list_synced_at > FOCUS_STALE_SECS
                {
                    self.sync_due = Some(now());
                }
            }
            Command::SyncNow => {
                self.sync_retry = None;
                if !self.user.settings.anilist_user.trim().is_empty() {
                    self.sync_due = Some(now());
                }
                self.search_retry_at = 0;
                self.rematch();
            }
            Command::Rescan => {
                self.rescan_folders();
            }
            Command::UpdateSettings(settings) => self.update_settings(settings),
            Command::LinkFolder { key, folder } => match key {
                ShowKey::Media(id) => self.link_manual(folder, Some(id)),
                ShowKey::Folder(_) => self.toast("That show has no AniList entry to link."),
            },
            Command::LinkMedia { folder, media_id } => {
                if !self.cache.media.contains_key(&media_id) {
                    match self.api.fetch_media(&[media_id]) {
                        Ok(found) => self.store_media(found),
                        Err(e) => {
                            self.toast(e.to_string());
                            return false;
                        }
                    }
                }
                self.link_manual(folder, Some(media_id));
            }
            Command::Unlink { folder } => self.link_manual(folder, None),
            Command::ResetLink { folder } => {
                if let Some(scan) = self.scans.iter().find(|s| s.path == folder) {
                    // The user asks to look again: forget the cached answer for this name too.
                    let query = simplify_query(&library::search_query_for(scan));
                    self.cache.searches.remove(&query);
                    self.cache_dirty = true;
                }
                self.user.links.remove(&library::link_key(&folder));
                self.mark_user();
                self.rematch();
            }
            Command::SetOffset { folder, offset } => {
                self.user.links.entry(library::link_key(&folder)).or_default().offset = offset;
                self.mark_user();
                self.shelf_dirty = true;
            }
            Command::SetProgress { key, episode } => {
                library::set_progress(&mut self.user, &key, episode, now());
                self.mark_user();
                self.shelf_dirty = true;
            }
            Command::Play { key, episode } => {
                let file = self
                    .shelf
                    .shows
                    .iter()
                    .find(|s| s.key == key)
                    .and_then(|s| s.best_file(episode))
                    .map(|f| f.path.clone());
                match file {
                    Some(path) => self.play(&key, &path, Some(episode)),
                    None => self.toast(format!("Episode {episode} is not downloaded.")),
                }
            }
            Command::PlayFile { key, path, episode } => self.play(&key, &path, episode),
            Command::PlayerClosed { key, episode, elapsed } => self.player_closed(&key, episode, elapsed),
            Command::Search { query } => self.search(query),
            Command::DetectPlayers => {
                let found = players::detect_players();
                self.emit(Event::Players(found));
            }
            Command::WantBanner { media_id } => self.want_banner(media_id),
        }
        false
    }

    fn mark_user(&mut self) {
        self.user_dirty = true;
        self.save_at.get_or_insert(Instant::now() + SAVE_DELAY);
    }

    fn mark_cache(&mut self) {
        self.cache_dirty = true;
        self.save_at.get_or_insert(Instant::now() + SAVE_DELAY);
    }

    fn play(&mut self, key: &ShowKey, path: &Path, episode: Option<u32>) {
        match (self.launcher)(&self.user.settings.player, path) {
            Ok(waiter) => {
                let Some(ep) = episode else {
                    self.toast("Playing");
                    self.emit(Event::Playing { timed: false });
                    return;
                };
                self.toast(format!("Playing episode {ep}"));
                let mut timed = false;
                if let Some(waiter) = waiter {
                    // If tana quits first the send fails and nothing is recorded.
                    let (tx, key) = (self.tx.clone(), key.clone());
                    let spawned = std::thread::Builder::new().name("tana-player".into()).spawn(move || {
                        let elapsed = waiter();
                        let _ = tx.send(Msg::Cmd(Command::PlayerClosed { key, episode: ep, elapsed }));
                    });
                    match spawned {
                        Ok(_) => timed = true,
                        Err(e) => log::warn!("cannot time the player: {e}"),
                    }
                }
                self.emit(Event::Playing { timed });
            }
            Err(e) => self.toast(format!("{e:#}")),
        }
    }

    /// The player closed after `elapsed`: episode `episode` becomes the progress when it was
    /// open for long enough and that is further than the user already is.
    fn player_closed(&mut self, key: &ShowKey, episode: u32, elapsed: Duration) {
        let minutes = match key {
            ShowKey::Media(id) => self.cache.media.get(id).and_then(|m| m.duration),
            ShowKey::Folder(_) => None,
        };
        let current = self.shelf.shows.iter().find(|s| &s.key == key).map_or(0, |s| s.progress);
        if counts_as_watched(elapsed, minutes) && episode > current {
            library::set_progress(&mut self.user, key, episode, now());
            self.mark_user();
            self.shelf_dirty = true;
            self.toast(format!("Marked episode {episode} watched"));
        }
        self.emit(Event::PlayerClosed);
    }

    fn link_manual(&mut self, folder: PathBuf, media_id: Option<i32>) {
        let key = library::link_key(&folder);
        if media_id.is_some()
            && !self.library_scans.iter().any(|s| library::link_key(&s.path) == key)
            && folder.is_dir()
        {
            let display = library::display_name_for_path(&folder);
            let scanned = scan::scan_folder(&folder, display.as_deref());
            self.extra_scan_cache.insert(key.clone(), scanned);
        }
        let link = self.user.links.entry(key).or_default();
        link.media_id = media_id;
        link.manual = true;
        link.searched = true;
        self.mark_user();
        self.rematch();
    }

    fn update_settings(&mut self, mut settings: Settings) {
        settings.anilist_user = settings.anilist_user.trim().to_string();
        settings.sync_minutes = settings.sync_minutes.max(1);
        let old = std::mem::replace(&mut self.user.settings, settings);
        let new = self.user.settings.clone();
        self.mark_user();
        if old.library_dirs != new.library_dirs {
            self.search_dirs_cache = None;
            self.start_watcher();
            self.rescan_folders();
        } else if old.search_roots != new.search_roots {
            self.search_dirs_cache = None;
            self.extra_scan_cache.clear();
            self.rematch();
        }
        if old.anilist_user != new.anilist_user {
            self.cache.list.clear();
            self.cache.list_user.clear();
            self.cache.list_synced_at = 0;
            self.cache.list_full_at = 0;
            self.mark_cache();
            self.last_attempt = None;
            self.sync_retry = None;
            self.status.last_synced = None;
            self.status.error = None;
            self.status.retry_at = None;
            self.emit_status();
            self.sync_due = (!new.anilist_user.is_empty()).then(now);
            self.rematch();
        } else {
            self.reschedule_sync();
        }
        self.shelf_dirty = true;
        self.emit(Event::Settings(new));
    }

    // ---- scan, watcher, matching ----

    /// Library folders that are not there right now.
    fn missing_dirs(&self) -> Vec<PathBuf> {
        self.user.settings.library_dirs.iter().filter(|d| !d.is_dir()).cloned().collect()
    }

    fn start_watcher(&mut self) {
        self.watcher = None;
        if !self.watch_enabled || self.user.settings.library_dirs.is_empty() {
            return;
        }
        let tx = self.tx.clone();
        let made = LibraryWatcher::new(&self.user.settings.library_dirs, move || {
            let _ = tx.send(Msg::Cmd(Command::Rescan));
        });
        match made {
            Ok(w) => self.watcher = Some(w),
            Err(e) => {
                log::warn!("watcher: {e:#}");
                self.toast("tana cannot watch your library folders; use Rescan to refresh.");
            }
        }
    }

    fn rescan_folders(&mut self) {
        self.scan_missed_dirs = !self.missing_dirs().is_empty();
        self.library_scans = scan::scan_library(&self.user.settings.library_dirs);
        self.extra_scan_cache.clear();
        self.rematch();
    }

    /// After a scan or a list change: link what the list explains. Without a username there is no
    /// list, and the folders it leaves are queued for search (the first-run fallback); with one,
    /// they stay "Not matched" and the user searches by hand.
    fn rematch(&mut self) {
        self.relink();
        self.missing_check = true;
        self.shelf_dirty = true;
    }

    fn relink(&mut self) {
        let before = self.user.links.clone();
        let mut scans = self.library_scans.clone();
        let mut seen_paths: HashSet<String> =
            scans.iter().map(|s| library::link_key(&s.path)).collect();

        // Keep manually linked folders outside `library_dirs` scanned and eligible to claim media.
        let manual_external: Vec<String> = self
            .user
            .links
            .iter()
            .filter(|(k, l)| {
                l.manual
                    && l.media_id.is_some_and(|id| self.cache.media.contains_key(&id))
                    && !seen_paths.contains(*k)
            })
            .map(|(k, _)| k.clone())
            .collect();
        for key in manual_external {
            let scanned = self.extra_scan_cache.entry(key.clone()).or_insert_with(|| {
                let path = display_path(Path::new(&key));
                scan::scan_folder(&path, library::display_name_for_path(&path).as_deref())
            });
            for scan in scanned.iter() {
                if library::link_key(&scan.path) == key && seen_paths.insert(key.clone()) {
                    scans.push(scan.clone());
                }
            }
        }

        let unmatched = library::match_locally(&scans, &self.cache, &mut self.user);

        // For watching list entries still missing a folder, walk the wider search roots by name.
        let missing = library::missing_watching_media(&scans, &self.cache, &self.user);
        if !missing.is_empty() {
            let roots = library::effective_search_roots(&self.user.settings);
            if !roots.is_empty() {
                if self.search_dirs_cache.as_ref().is_some_and(|(at, _)| at.elapsed() > SEARCH_WALK_TTL) {
                    self.search_dirs_cache = None;
                }
                let (_, candidates) = self.search_dirs_cache.get_or_insert_with(|| {
                    (Instant::now(), scan::list_candidate_dirs(&roots, &self.user.settings.library_dirs))
                });
                let proposals = library::rank_search_candidates(candidates, &missing, &self.user);
                let mut taken = HashSet::new();
                for p in proposals {
                    if taken.contains(&p.media_id) {
                        continue;
                    }
                    let key = library::link_key(&p.path);
                    let scanned = self
                        .extra_scan_cache
                        .entry(key)
                        .or_insert_with(|| scan::scan_folder(&p.path, p.display_name.as_deref()));
                    for (scan, id) in library::accept_scanned_search_match(
                        scanned,
                        &missing,
                        &taken,
                        &mut self.user,
                    ) {
                        if seen_paths.insert(library::link_key(&scan.path)) {
                            taken.insert(id);
                            scans.push(scan);
                        }
                    }
                }
            }
        }

        self.scans = scans;
        let list_mode = !self.user.settings.anilist_user.trim().is_empty();
        self.search_queue = if list_mode { Vec::new() } else { unmatched };
        if self.user.links != before {
            self.mark_user();
            self.shelf_dirty = true;
        }
        let scans = &self.scans;
        let user = &self.user;
        self.second_queue.retain(|p| {
            !list_mode
                && scans.iter().any(|s| &s.path == p)
                && user.links.get(&library::link_key(p)).is_none_or(|l| l.media_id.is_none() && !l.manual)
        });
    }

    // ---- AniList: list sync ----

    fn reschedule_sync(&mut self) {
        self.sync_due = next_sync_due(
            !self.user.settings.anilist_user.trim().is_empty(),
            self.focused,
            self.sync_retry,
            self.last_attempt.unwrap_or(self.cache.list_synced_at),
            self.user.settings.sync_minutes,
        );
    }

    /// Records a failed call and returns when to try again (none for errors only the user can fix).
    fn on_error(&mut self, e: &AniListError, from_sync: bool) -> Option<i64> {
        let now_s = now();
        let retry = match e {
            // tana held the request back: wait and try again, with nothing to report.
            AniListError::Paced { retry_in } | AniListError::QuotaLow { retry_in } => {
                self.status.syncing = false;
                self.emit_status();
                return Some(now_s + retry_in.as_secs_f64().ceil() as i64);
            }
            AniListError::UserNotFound | AniListError::PrivateList => None,
            AniListError::RateLimited { retry_in } => Some(now_s + retry_in.as_secs().max(1) as i64),
            AniListError::Network(_) | AniListError::Api(_) => {
                let at = now_s + retry_delay(self.fails);
                self.fails += 1;
                Some(at)
            }
        };
        self.status.syncing = false;
        self.status.error = Some(e.to_string());
        self.status.retry_at = retry;
        self.status_from_sync = from_sync;
        self.emit_status();
        retry
    }

    fn on_ok(&mut self, from_sync: bool) {
        self.fails = 0;
        if self.status.error.is_some() && (from_sync || !self.status_from_sync) {
            self.status.error = None;
            self.status.retry_at = None;
            self.emit_status();
        }
    }

    fn do_sync(&mut self) {
        let user = self.user.settings.anilist_user.trim().to_string();
        if user.is_empty() {
            self.sync_due = None;
            return;
        }
        let now_s = now();
        self.status.syncing = true;
        self.emit_status();
        let full = self.cache.list_user != user
            || self.cache.list_full_at == 0
            || now_s - self.cache.list_full_at > FULL_SYNC_EVERY;
        let result = if full {
            self.api.fetch_list_full(&user)
        } else {
            self.api.fetch_list_light(&user).map(|e| (e, Vec::new()))
        };
        self.last_attempt = Some(now_s);
        match result {
            Ok((entries, media)) => {
                let changed = self.cache.list != entries || self.cache.list_user != user;
                self.cache.list = entries;
                self.cache.list_user = user;
                self.cache.list_synced_at = now_s;
                if full {
                    self.cache.list_full_at = now_s;
                }
                self.store_media(media);
                self.mark_cache();
                self.sync_retry = None;
                self.status.syncing = false;
                self.status.last_synced = Some(now_s);
                self.on_ok(true);
                self.emit_status();
                if changed || full {
                    self.search_dirs_cache = None;
                    self.fetch_missing();
                    self.rematch();
                }
                self.reschedule_sync();
            }
            Err(e) => {
                let retry = self.on_error(&e, true);
                self.sync_retry = retry;
                self.sync_due = retry;
            }
        }
    }

    /// Fetches media the list or a link names that the cache lacks.
    fn fetch_missing(&mut self) {
        let mut ids: Vec<i32> = self
            .cache
            .list
            .iter()
            .map(|e| e.media_id)
            .chain(self.scans.iter().filter_map(|s| {
                self.user.links.get(&library::link_key(&s.path)).and_then(|l| l.media_id)
            }))
            .filter(|id| !self.cache.media.contains_key(id) && !self.missing_tried.contains(id))
            .collect();
        ids.sort_unstable();
        ids.dedup();
        if ids.is_empty() {
            return;
        }
        match self.api.fetch_media(&ids) {
            Ok(found) => {
                self.missing_tried.extend(ids);
                self.store_media(found);
                self.on_ok(false);
            }
            Err(e) => {
                let retry = self.on_error(&e, false);
                self.search_retry_at = retry.unwrap_or(now() + 900);
                self.missing_check = true;
            }
        }
    }

    // ---- AniList: aired counts ----

    /// Media on the shelf whose next episode has aired since they were fetched.
    fn stale_media(&self) -> Vec<i32> {
        let now_s = now();
        self.shelf
            .shows
            .iter()
            .filter_map(|s| s.media.as_ref())
            .filter(|m| m.next_airing.is_some_and(|(_, at)| at <= now_s))
            .map(|m| m.id)
            .collect()
    }

    fn refresh_due(&self) -> Option<i64> {
        let first = self
            .shelf
            .shows
            .iter()
            .filter_map(|s| s.media.as_ref())
            .filter_map(|m| m.next_airing.map(|(_, at)| at))
            .min()?;
        Some(first.max(self.cache.media_refreshed_at + MEDIA_REFRESH_EVERY))
    }

    fn do_refresh(&mut self) {
        let ids = self.stale_media();
        self.cache.media_refreshed_at = now();
        self.mark_cache();
        if ids.is_empty() {
            return;
        }
        match self.api.fetch_media(&ids) {
            Ok(found) => {
                self.store_media(found);
                self.on_ok(false);
            }
            Err(e) => {
                self.on_error(&e, false);
            }
        }
    }

    fn store_media(&mut self, media: Vec<Media>) {
        if media.is_empty() {
            return;
        }
        let now_s = now();
        for mut m in media {
            if m.fetched_at == 0 {
                m.fetched_at = now_s;
            }
            self.cache.media.insert(m.id, m);
        }
        self.mark_cache();
        self.shelf_dirty = true;
    }

    // ---- AniList: searches ----

    fn cached_search(&self, key: &str) -> Option<Vec<Media>> {
        let ids = self.cache.searches.get(key)?;
        ids.iter().map(|id| self.cache.media.get(id).cloned()).collect()
    }

    fn store_search(&mut self, key: String, found: &[Media]) {
        self.cache.searches.insert(key, found.iter().map(|m| m.id).collect());
        self.store_media(found.to_vec());
        self.mark_cache();
    }

    /// One step of background searching: missing media first, then one batch of folders.
    fn step_search(&mut self) {
        if self.missing_check {
            self.missing_check = false;
            self.fetch_missing();
            if self.missing_check {
                return; // failed; retry later
            }
            // The list is complete now: judge the links against it.
            self.relink();
        }
        // Folders to deal with now, with their query and whether it is their second. Cached
        // queries cost nothing; the rest go out in one request. First searches go first, and
        // second ones fill what is left of the request.
        let mut work: Vec<(FolderScan, String, bool)> = Vec::new();
        let mut to_ask: Vec<String> = Vec::new();
        for second in [false, true] {
            let mut pending =
                std::mem::take(if second { &mut self.second_queue } else { &mut self.search_queue });
            pending.reverse(); // pop() takes from the front of the original order
            while let Some(path) = pending.pop() {
                let Some(scan) = self.scans.iter().find(|s| s.path == path) else { continue };
                let link = self.user.links.get(&library::link_key(&path));
                if link.is_some_and(|l| l.manual || l.media_id.is_some() || (!second && l.searched)) {
                    continue;
                }
                let query = if second { second_query(scan) } else { Some(library::search_query_for(scan)) };
                let Some(q) = query.filter(|q| !simplify_query(q).is_empty()) else {
                    if !second {
                        self.user.links.entry(library::link_key(&path)).or_default().searched = true;
                        self.mark_user();
                    }
                    continue;
                };
                let key = simplify_query(&q);
                if self.cached_search(&key).is_none() && !to_ask.iter().any(|a| simplify_query(a) == key) {
                    if to_ask.len() == SEARCH_BATCH {
                        pending.push(path);
                        break;
                    }
                    to_ask.push(q.clone());
                }
                work.push((scan.clone(), q, second));
            }
            // What was not taken stays queued (in order).
            pending.reverse();
            *(if second { &mut self.second_queue } else { &mut self.search_queue }) = pending;
        }
        if work.is_empty() {
            return;
        }

        if !to_ask.is_empty() {
            match self.api.search_many(&to_ask) {
                Ok(results) => {
                    for (q, found) in to_ask.iter().zip(results) {
                        self.store_search(simplify_query(q), &found);
                    }
                    self.on_ok(false);
                }
                Err(e) => {
                    let retry = self.on_error(&e, false);
                    self.search_retry_at = retry.unwrap_or(now() + 900);
                    // Put the folders back for the retry.
                    let (second, first): (Vec<_>, Vec<_>) = work.into_iter().partition(|w| w.2);
                    self.search_queue.splice(0..0, first.into_iter().map(|w| w.0.path));
                    self.second_queue.splice(0..0, second.into_iter().map(|w| w.0.path));
                    return;
                }
            }
        }
        for (scan, q, second) in work {
            let candidates = self.cached_search(&simplify_query(&q)).unwrap_or_default();
            library::apply_search_results(&scan, &self.scans, &candidates, &mut self.user);
            let linked = self
                .user
                .links
                .get(&library::link_key(&scan.path))
                .is_some_and(|l| l.media_id.is_some());
            if !second && !linked && second_query(&scan).is_some() {
                self.second_queue.push(scan.path.clone());
            }
        }
        self.mark_user();
        self.shelf_dirty = true;
    }

    /// The `Search` command.
    fn search(&mut self, query: String) {
        let trimmed = query.trim().to_string();
        let key = simplify_query(&trimmed);
        if key.is_empty() {
            self.emit(Event::SearchResults { query, results: Vec::new() });
            return;
        }
        let results = match self.cached_search(&key) {
            Some(found) => found,
            None => match self.api.search_by_hand(&trimmed) {
                Ok(found) => {
                    self.store_search(key, &found);
                    found
                }
                Err(e) => {
                    self.toast(e.to_string());
                    Vec::new()
                }
            },
        };
        for m in &results {
            self.queue_image(m, ImageKind::Poster);
        }
        self.emit(Event::SearchResults { query, results });
    }

    // ---- images ----

    fn image_path(&self, id: i32, kind: ImageKind) -> Option<PathBuf> {
        let dir = match kind {
            ImageKind::Poster => &self.dirs.posters_dir,
            ImageKind::Banner => &self.dirs.banners_dir,
        };
        Some(dir.join(format!("{id}.jpg"))).filter(|p| p.exists())
    }

    fn queue_image(&mut self, media: &Media, kind: ImageKind) {
        let url = match kind {
            ImageKind::Poster => images::poster_source(media, self.poster_width),
            ImageKind::Banner => media.banner_url.as_deref(),
        };
        if url.is_none() {
            return;
        }
        let done = match kind {
            ImageKind::Poster => self.poster_fit(media.id) == Some(images::PosterFit::Fine),
            ImageKind::Banner => self.image_path(media.id, kind).is_some(),
        };
        if !done && self.image_tried.insert((media.id, kind)) {
            let _ = self.image_tx.send(ImageJob { media: media.clone(), kind, width: self.poster_width });
        }
    }

    /// How the cached poster file compares with the wanted width; `None` when there is no file.
    fn poster_fit(&mut self, id: i32) -> Option<images::PosterFit> {
        let path = self.image_path(id, ImageKind::Poster)?;
        if self.poster_ok.contains(&id) {
            return Some(images::PosterFit::Fine);
        }
        let fit = images::poster_fit(&path, self.poster_width);
        if fit == images::PosterFit::Fine {
            self.poster_ok.insert(id);
        }
        Some(fit)
    }

    fn want_banner(&mut self, media_id: i32) {
        if let Some(path) = self.image_path(media_id, ImageKind::Banner) {
            self.emit(Event::ImageReady { media_id, kind: ImageKind::Banner, path });
        } else if let Some(media) = self.cache.media.get(&media_id).cloned() {
            self.queue_image(&media, ImageKind::Banner);
        }
    }

    // ---- shelf and saves ----

    fn emit_shelf(&mut self) {
        let mut shelf = library::build_shelf(&self.scans, &self.cache, &self.user, now());
        shelf.missing_dirs = self.missing_dirs();
        for show in &mut shelf.shows {
            if let Some(media) = &show.media {
                // A poster wider than wanted stays hidden until it is shrunk (never decoded big).
                show.poster = match self.poster_fit(media.id) {
                    Some(images::PosterFit::TooBig | images::PosterFit::Reshape) | None => None,
                    Some(_) => self.image_path(media.id, ImageKind::Poster),
                };
                show.banner = self.image_path(media.id, ImageKind::Banner);
            }
        }
        let wanted: Vec<Media> = shelf.shows.iter().filter_map(|s| s.media.clone()).collect();
        self.shelf = Arc::new(shelf);
        self.shelf_dirty = false;
        self.last_emit = Some(Instant::now());
        self.emit(Event::Shelf(Arc::clone(&self.shelf)));
        for media in &wanted {
            self.queue_image(media, ImageKind::Poster);
        }
    }

    fn save(&mut self, _final: bool) {
        self.save_at = None;
        if self.user_dirty {
            match store::save_user_to(&self.dirs.user_file, &self.user) {
                Ok(()) => self.user_dirty = false,
                Err(e) => {
                    log::error!("saving user.json: {e:#}");
                    self.toast("tana could not save your settings.");
                    self.user_dirty = false;
                }
            }
        }
        if self.cache_dirty {
            if let Err(e) = store::save_cache_to(&self.dirs.cache_file, &self.cache) {
                log::error!("saving cache.json: {e:#}");
            }
            self.cache_dirty = false;
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{FolderLink, ListStatus};
    use crate::store::testutil::TempDir;
    use std::collections::HashMap;
    use std::sync::atomic::{AtomicBool, Ordering};

    #[derive(Default)]
    struct FakeState {
        list: Vec<ListEntry>,
        media: HashMap<i32, Media>,
        searches: HashMap<String, Vec<Media>>,
        search_log: Vec<Vec<String>>,
        full_calls: u32,
        light_calls: u32,
        /// The ids of each `fetch_media` call.
        media_log: Vec<usize>,
        rate_limited: bool,
        /// The client holds searches back (its own pacing).
        paced: bool,
        /// Every search finds a show named exactly like the query.
        echo: bool,
    }

    #[derive(Clone, Default)]
    struct Fake {
        state: Arc<Mutex<FakeState>>,
        hold: Arc<AtomicBool>,
    }

    impl AniListApi for Fake {
        fn fetch_list_full(&self, _: &str) -> crate::anilist::Result<(Vec<ListEntry>, Vec<Media>)> {
            let mut s = self.state.lock().unwrap();
            s.full_calls += 1;
            let media = s.list.iter().filter_map(|e| s.media.get(&e.media_id).cloned()).collect();
            Ok((s.list.clone(), media))
        }
        fn fetch_list_light(&self, _: &str) -> crate::anilist::Result<Vec<ListEntry>> {
            let mut s = self.state.lock().unwrap();
            s.light_calls += 1;
            Ok(s.list.clone())
        }
        fn fetch_media(&self, ids: &[i32]) -> crate::anilist::Result<Vec<Media>> {
            let mut s = self.state.lock().unwrap();
            s.media_log.push(ids.len());
            Ok(ids.iter().filter_map(|id| s.media.get(id).cloned()).collect())
        }
        fn search_many(&self, queries: &[String]) -> crate::anilist::Result<Vec<Vec<Media>>> {
            while self.hold.load(Ordering::SeqCst) {
                std::thread::sleep(Duration::from_millis(10));
            }
            let mut s = self.state.lock().unwrap();
            s.search_log.push(queries.to_vec());
            if s.rate_limited {
                return Err(AniListError::RateLimited { retry_in: Duration::from_secs(3600) });
            }
            if s.paced {
                return Err(AniListError::Paced { retry_in: Duration::from_secs(3600) });
            }
            if s.echo {
                let next = s.search_log.iter().map(Vec::len).sum::<usize>() as i32 * 100;
                return Ok(queries.iter().enumerate().map(|(i, q)| vec![media(next + i as i32, q)]).collect());
            }
            Ok(queries.iter().map(|q| s.searches.get(&q.to_lowercase()).cloned().unwrap_or_default()).collect())
        }
    }

    fn media(id: i32, romaji: &str) -> Media {
        Media { id, title_romaji: romaji.into(), title_english: Some(romaji.into()), episodes: Some(12), ..Default::default() }
    }

    struct Harness {
        handle: EngineHandle,
        rx: Receiver<Event>,
        fake: Fake,
        lib: PathBuf,
        _tmp: TempDir,
    }

    impl Harness {
        fn start(user: &str, folders: &[(&str, &str)], fake: Fake) -> Self {
            Self::start_with(user, folders, fake, Arc::new(|_, _| Ok(None)))
        }

        fn start_with(user: &str, folders: &[(&str, &str)], fake: Fake, launcher: Launcher) -> Self {
            let tmp = TempDir::new();
            let lib = tmp.0.join("lib");
            for (folder, file) in folders {
                let dir = lib.join(folder);
                std::fs::create_dir_all(&dir).unwrap();
                std::fs::write(dir.join(file), b"abc").unwrap();
            }
            let dirs = Dirs::under(&tmp.0);
            let mut data = UserData::default();
            data.settings.library_dirs = vec![lib.clone()];
            data.settings.anilist_user = user.into();
            store::save_user_to(&dirs.user_file, &data).unwrap();
            let (tx, rx) = mpsc::channel();
            let mut config = Config::new(dirs, Box::new(fake.clone()));
            config.watch = false;
            config.launcher = launcher;
            config.fetch_image = Arc::new(|_, _, _, _| Ok(None));
            let handle = spawn_with(config, move |e| {
                let _ = tx.send(e);
            });
            Self { handle, rx, fake, lib, _tmp: tmp }
        }

        fn wait<T>(&self, mut pick: impl FnMut(&Event) -> Option<T>) -> T {
            let end = Instant::now() + Duration::from_secs(10);
            loop {
                let left = end.saturating_duration_since(Instant::now());
                let event = self.rx.recv_timeout(left).expect("timed out waiting for an event");
                if let Some(v) = pick(&event) {
                    return v;
                }
            }
        }

        fn wait_shelf(&self, mut ok: impl FnMut(&Shelf) -> bool) -> Arc<Shelf> {
            self.wait(|e| match e {
                Event::Shelf(s) if ok(s) => Some(Arc::clone(s)),
                _ => None,
            })
        }

        fn searches(&self) -> usize {
            self.fake.state.lock().unwrap().search_log.len()
        }
    }

    impl Drop for Harness {
        fn drop(&mut self) {
            self.fake.hold.store(false, Ordering::SeqCst);
            self.handle.send(Command::Shutdown);
        }
    }

    fn frieren_fake() -> Fake {
        let fake = Fake::default();
        {
            let mut s = fake.state.lock().unwrap();
            s.media.insert(10, media(10, "Frieren"));
            s.list.push(ListEntry { media_id: 10, status: ListStatus::Current, progress: 1, updated_at: 1000 });
        }
        fake
    }

    const FRIEREN: (&str, &str) = ("Frieren", "[SubsPlease] Frieren - 01 (1080p) [AB12CD34].mkv");
    const UNKNOWN: (&str, &str) = ("Unknown Thing", "[G] Unknown Thing - 01 [1080p].mkv");

    #[test]
    fn first_shelf_arrives_before_any_network() {
        let fake = Fake::default();
        fake.hold.store(true, Ordering::SeqCst);
        let h = Harness::start("", &[UNKNOWN], fake);
        let shelf = h.wait_shelf(|_| true);
        assert_eq!(shelf.shows.len(), 1);
        assert_eq!(shelf.unlinked_folders.len(), 1);
        assert_eq!(h.searches(), 0);
    }

    #[test]
    fn folder_matching_the_list_links_with_no_search() {
        let h = Harness::start("me", &[FRIEREN], frieren_fake());
        let shelf = h.wait_shelf(|s| s.shows.iter().any(|s| s.key == ShowKey::Media(10) && s.folder.is_some()));
        assert_eq!(shelf.shows.len(), 1);
        h.handle.send(Command::Rescan);
        h.handle.send(Command::SetProgress { key: ShowKey::Media(10), episode: 1 });
        h.wait_shelf(|s| s.shows[0].progress == 1);
        assert_eq!(h.searches(), 0);
    }

    #[test]
    fn unmatched_folder_is_searched_once() {
        let h = Harness::start("", &[UNKNOWN], Fake::default());
        let deadline = Instant::now() + Duration::from_secs(10);
        while h.searches() == 0 {
            assert!(Instant::now() < deadline, "no search happened");
            std::thread::sleep(Duration::from_millis(20));
        }
        let key = ShowKey::Folder(h.lib.join("Unknown Thing"));
        h.handle.send(Command::Rescan);
        h.handle.send(Command::SyncNow);
        h.handle.send(Command::SetProgress { key, episode: 1 });
        h.wait_shelf(|s| s.shows[0].progress == 1);
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(h.searches(), 1);
        let log = h.fake.state.lock().unwrap().search_log.clone();
        assert_eq!(log[0], vec!["Unknown Thing".to_string()]);
    }

    #[test]
    fn with_a_username_unmatched_folders_are_not_searched_but_manual_search_works() {
        let h = Harness::start("me", &[FRIEREN, UNKNOWN], frieren_fake());
        // The list is in (Frieren linked); the other folder stays unmatched.
        let shelf = h.wait_shelf(|s| s.shows.iter().any(|s| s.key == ShowKey::Media(10) && s.folder.is_some()));
        assert_eq!(shelf.unlinked_folders.len(), 1);
        h.handle.send(Command::SyncNow);
        h.handle.send(Command::Rescan);
        std::thread::sleep(Duration::from_millis(500));
        assert_eq!(h.searches(), 0, "no automatic global search with a list");

        // The user's own search still goes out (once, then cached).
        h.handle.send(Command::Search { query: "Unknown Thing".into() });
        h.wait(|e| matches!(e, Event::SearchResults { .. }).then_some(()));
        assert_eq!(h.searches(), 1);
    }

    #[test]
    fn an_unmounted_library_folder_is_reported_and_read_again_on_focus() {
        let h = Harness::start("me", &[], frieren_fake());
        let shelf = h.wait_shelf(|_| true);
        assert_eq!(shelf.missing_dirs, [h.lib.clone()]);
        // The drive comes back while tana is open; coming back to the window finds it.
        let dir = h.lib.join(FRIEREN.0);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::write(dir.join(FRIEREN.1), b"abc").unwrap();
        h.handle.send(Command::SetFocused(true));
        let shelf = h.wait_shelf(|s| s.missing_dirs.is_empty() && s.shows.iter().any(|s| s.folder.is_some()));
        assert!(shelf.missing_dirs.is_empty());
    }

    #[test]
    fn progress_newest_wins_between_local_and_anilist() {
        let h = Harness::start("me", &[FRIEREN], frieren_fake());
        let key = ShowKey::Media(10);
        h.wait_shelf(|s| s.shows[0].folder.is_some() && s.shows[0].progress == 1);
        h.handle.send(Command::SetProgress { key: key.clone(), episode: 3 });
        h.wait_shelf(|s| s.shows[0].progress == 3);

        // A light sync that still holds the OLD AniList value keeps the local progress.
        h.handle.send(Command::SyncNow);
        let deadline = Instant::now() + Duration::from_secs(10);
        while h.fake.state.lock().unwrap().light_calls == 0 {
            assert!(Instant::now() < deadline);
            std::thread::sleep(Duration::from_millis(20));
        }
        h.handle.send(Command::SetOffset { folder: h.lib.join("Frieren"), offset: None });
        let shelf = h.wait_shelf(|_| true);
        assert_eq!(shelf.shows[0].progress, 3);

        // A newer AniList entry wins.
        {
            let mut s = h.fake.state.lock().unwrap();
            s.list[0].progress = 5;
            s.list[0].updated_at = now() + 10_000;
        }
        h.handle.send(Command::SyncNow);
        let shelf = h.wait_shelf(|s| s.shows[0].progress == 5);
        assert_eq!(shelf.shows[0].progress_source, library::ProgressSource::AniList);
    }

    #[test]
    fn rate_limited_search_schedules_a_retry_and_does_not_block() {
        let fake = Fake::default();
        fake.state.lock().unwrap().rate_limited = true;
        let h = Harness::start("", &[UNKNOWN], fake);
        let status = h.wait(|e| match e {
            Event::Status(s) if s.retry_at.is_some() => Some(s.clone()),
            _ => None,
        });
        assert!(status.error.is_some());
        assert!(status.retry_at.unwrap() > now() + 3000);

        let t = Instant::now();
        h.handle.send(Command::SetProgress { key: ShowKey::Folder(h.lib.join("Unknown Thing")), episode: 2 });
        h.wait_shelf(|s| s.shows[0].progress == 2);
        assert!(t.elapsed() < Duration::from_secs(2));
        std::thread::sleep(Duration::from_millis(300));
        assert_eq!(h.searches(), 1, "must not hammer while limited");
    }

    #[test]
    fn manual_links_and_play() {
        let fake = frieren_fake();
        fake.state.lock().unwrap().media.insert(20, media(20, "Other Show"));
        let h = Harness::start("", &[UNKNOWN], fake);
        let folder = h.lib.join("Unknown Thing");
        h.handle.send(Command::LinkMedia { folder: folder.clone(), media_id: 20 });
        let shelf = h.wait_shelf(|s| s.shows.iter().any(|s| s.key == ShowKey::Media(20)));
        assert!(shelf.unlinked_folders.is_empty());

        h.handle.send(Command::Play { key: ShowKey::Media(20), episode: 1 });
        h.wait(|e| matches!(e, Event::Toast(t) if t == "Playing episode 1").then_some(()));
        h.wait(|e| matches!(e, Event::Playing { timed: false }).then_some(()));
        // A file with no episode number is announced too.
        let path = folder.join(UNKNOWN.1);
        h.handle.send(Command::PlayFile { key: ShowKey::Media(20), path, episode: None });
        h.wait(|e| matches!(e, Event::Playing { timed: false }).then_some(()));
        // Not timed (the launcher gave no waiter): Play alone moves nothing.
        std::thread::sleep(Duration::from_millis(300));
        h.handle.send(Command::SetOffset { folder: folder.clone(), offset: None });
        let shelf = h.wait_shelf(|_| true);
        assert_eq!(shelf.shows[0].progress, 0);

        h.handle.send(Command::Unlink { folder: folder.clone() });
        h.wait_shelf(|s| s.unlinked_folders.len() == 1);
        let link: FolderLink = {
            h.handle.send(Command::Shutdown);
            std::thread::sleep(Duration::from_millis(300));
            let user = store::load_user_from(&Dirs::under(&h._tmp.0).user_file);
            user.links[&library::link_key(&folder)].clone()
        };
        assert!(link.manual && link.media_id.is_none());
    }

    #[test]
    fn two_thirds_of_the_episode_counts() {
        let mins = |m: u64| Duration::from_secs(m * 60);
        // A 24 minute episode: 16 minutes is the line.
        assert!(!counts_as_watched(mins(15), Some(24)));
        assert!(counts_as_watched(mins(16), Some(24)));
        assert!(counts_as_watched(mins(40), Some(24)));
        // A 12 minute episode (short anime) needs 8.
        assert!(counts_as_watched(mins(8), Some(12)));
        assert!(!counts_as_watched(mins(7), Some(12)));
        // Unknown length counts as 24; a zero is unknown too.
        assert!(!counts_as_watched(mins(15), None));
        assert!(counts_as_watched(mins(16), None));
        assert!(counts_as_watched(mins(16), Some(0)));
        // A launcher that hands the file to a running player and exits is not a viewing.
        assert!(!counts_as_watched(Duration::from_secs(2), Some(1)));
        assert!(!counts_as_watched(Duration::ZERO, None));
    }

    /// A launcher whose player "closes" at once having been open for `open`.
    fn timed_launcher(open: Duration) -> Launcher {
        Arc::new(move |_, _| Ok(Some(Box::new(move || open) as players::Waiter)))
    }

    const FRIEREN_EP3: (&str, &str) = ("Frieren", "[SubsPlease] Frieren - 03 (1080p) [AB12CD34].mkv");

    fn play_and_close(open: Duration, start_progress: u32) -> (Option<String>, u32) {
        let fake = frieren_fake();
        {
            let mut s = fake.state.lock().unwrap();
            s.list[0].progress = start_progress;
            s.media.get_mut(&10).unwrap().duration = Some(24);
        }
        let h = Harness::start_with("me", &[FRIEREN_EP3], fake, timed_launcher(open));
        h.wait_shelf(|s| s.shows.iter().any(|s| s.key == ShowKey::Media(10) && s.folder.is_some()));
        h.handle.send(Command::Play { key: ShowKey::Media(10), episode: 3 });
        h.wait(|e| matches!(e, Event::Toast(t) if t == "Playing episode 3").then_some(()));
        h.wait(|e| matches!(e, Event::Playing { timed: true }).then_some(()));
        // Give the player thread time to report back, then read what the engine decided.
        let deadline = Instant::now() + Duration::from_millis(600);
        let mut marked = None;
        let mut closed = 0;
        while let Ok(e) = h.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            match e {
                Event::Toast(t) => marked = Some(t),
                Event::PlayerClosed => closed += 1,
                _ => {}
            }
        }
        assert_eq!(closed, 1, "the close is reported whether or not it counted");
        h.handle.send(Command::SetOffset { folder: h.lib.join("Frieren"), offset: None });
        let shelf = h.wait_shelf(|_| true);
        let progress = shelf.shows.iter().find(|s| s.key == ShowKey::Media(10)).unwrap().progress;
        (marked, progress)
    }

    #[test]
    fn long_enough_playback_marks_the_episode_watched() {
        let (toast, progress) = play_and_close(Duration::from_secs(17 * 60), 2);
        assert_eq!(toast.as_deref(), Some("Marked episode 3 watched"));
        assert_eq!(progress, 3);
    }

    #[test]
    fn short_playback_changes_nothing() {
        let (toast, progress) = play_and_close(Duration::from_secs(5 * 60), 2);
        assert_eq!(toast, None);
        assert_eq!(progress, 2);
        let (_, progress) = play_and_close(Duration::from_secs(1), 2);
        assert_eq!(progress, 2);
    }

    #[test]
    fn replaying_an_older_episode_never_lowers_progress() {
        // Already at episode 5 on AniList; episode 3 played to the end.
        let (toast, progress) = play_and_close(Duration::from_secs(24 * 60), 5);
        assert_eq!(toast, None);
        assert_eq!(progress, 5);
    }

    #[test]
    fn sync_is_scheduled_only_while_focused() {
        // Focused: last sync + interval, or the retry when one is pending.
        assert_eq!(next_sync_due(true, true, None, 1000, 5), Some(1300));
        assert_eq!(next_sync_due(true, true, Some(1100), 1000, 5), Some(1100));
        assert_eq!(next_sync_due(true, true, None, 1000, 0), Some(1060));
        // Unfocused or no username: nothing, not even a retry.
        assert_eq!(next_sync_due(true, false, None, 1000, 5), None);
        assert_eq!(next_sync_due(true, false, Some(1100), 1000, 5), None);
        assert_eq!(next_sync_due(false, true, None, 1000, 5), None);
    }

    #[test]
    fn query_simplifying() {
        assert_eq!(simplify_query("  Re:Zero – Season 2! "), "re zero season 2");
    }

    #[test]
    fn search_roots_find_missing_list_show_and_never_add_unrelated_or_search_anilist() {
        let tmp = TempDir::new();
        let seasonal = tmp.0.join("Seasonal");
        let series = tmp.0.join("Series");
        std::fs::create_dir_all(seasonal.join("Frieren")).unwrap();
        std::fs::write(
            seasonal.join("Frieren").join("[SubsPlease] Frieren - 01 (1080p).mkv"),
            b"abc",
        )
        .unwrap();

        let nichijou_dir = series.join("Nichijou (2011) [BD 1080p]");
        std::fs::create_dir_all(&nichijou_dir).unwrap();
        std::fs::write(nichijou_dir.join("[Commie] Nichijou - 01 [BD 1080p].mkv"), b"abc").unwrap();

        let unrelated_dir = series.join("Unrelated Old Show (2015) [1080p]");
        std::fs::create_dir_all(&unrelated_dir).unwrap();
        std::fs::write(unrelated_dir.join("Unrelated Old Show - 01.mkv"), b"abc").unwrap();

        let fake = frieren_fake();
        {
            let mut s = fake.state.lock().unwrap();
            let mut nichijou = media(20, "Nichijou");
            nichijou.season_year = Some(2011);
            s.media.insert(20, nichijou);
            s.list.push(ListEntry {
                media_id: 20,
                status: ListStatus::Current,
                progress: 0,
                updated_at: 2000,
            });
        }

        let dirs = Dirs::under(&tmp.0);
        let mut data = UserData::default();
        data.settings.library_dirs = vec![seasonal];
        data.settings.anilist_user = "me".into();
        store::save_user_to(&dirs.user_file, &data).unwrap();

        let (tx, rx) = mpsc::channel();
        let mut config = Config::new(dirs, Box::new(fake.clone()));
        config.watch = false;
        config.fetch_image = Arc::new(|_, _, _, _| Ok(None));
        let handle = spawn_with(config, move |e| {
            let _ = tx.send(e);
        });
        let h = Harness { handle, rx, fake, lib: tmp.0.clone(), _tmp: tmp };

        let shelf = h.wait_shelf(|s| {
            s.shows.iter().any(|show| show.key == ShowKey::Media(20) && show.folder.is_some())
        });
        assert_eq!(h.searches(), 0, "search roots must not trigger AniList searches");
        assert_eq!(shelf.shows.len(), 2);
        assert!(shelf.unlinked_folders.is_empty());
        assert!(
            shelf
                .sections()
                .iter()
                .all(|(sec, _)| *sec != library::ShelfSection::NotOnYourList && *sec != library::ShelfSection::NotDownloaded)
        );
        let nichijou_show = shelf.shows.iter().find(|s| s.key == ShowKey::Media(20)).unwrap();
        assert_eq!(nichijou_show.episodes.len(), 1);

        // Manual unlink moves Nichijou back to Not downloaded and does NOT put the folder in Not on your list.
        h.handle.send(Command::Unlink { folder: nichijou_dir });
        let shelf = h.wait_shelf(|s| {
            s.shows.iter().any(|show| show.key == ShowKey::Media(20) && show.folder.is_none())
        });
        assert_eq!(shelf.shows.len(), 2);
        assert!(shelf.unlinked_folders.is_empty());
        assert!(
            shelf
                .sections()
                .iter()
                .any(|(sec, _)| *sec == library::ShelfSection::NotDownloaded)
        );
    }

    /// Copies the folder and file names under `from` into `to`; every file is empty.
    fn mirror_names(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for entry in std::fs::read_dir(from).into_iter().flatten().flatten() {
            let target = to.join(entry.file_name());
            if entry.file_type().is_ok_and(|t| t.is_dir()) {
                mirror_names(&entry.path(), &target);
            } else {
                std::fs::File::create(target).unwrap();
            }
        }
    }

    /// AniList requests and search strings so far, as the real client would send them.
    #[derive(Debug, Clone, Copy, Default, PartialEq)]
    struct Requests {
        search: usize,
        queries: usize,
        media: usize,
        list_full: u32,
        list_light: u32,
    }

    fn requests(fake: &Fake) -> Requests {
        let s = fake.state.lock().unwrap();
        Requests {
            search: s.search_log.iter().map(|q| q.len().div_ceil(6)).sum(),
            queries: s.search_log.iter().map(Vec::len).sum(),
            media: s.media_log.iter().map(|n| n.div_ceil(50)).sum(),
            list_full: s.full_calls,
            list_light: s.light_calls,
        }
    }

    /// Waits until the engine has sent no events and made no calls for two seconds.
    fn settle(rx: &Receiver<Event>, fake: &Fake) {
        let mut last = requests(fake);
        loop {
            let event = rx.recv_timeout(Duration::from_secs(2));
            let now = requests(fake);
            if event.is_err() && now == last {
                return;
            }
            last = now;
        }
    }

    fn start_on(dirs: &Dirs, fake: &Fake) -> (EngineHandle, Receiver<Event>) {
        let (tx, rx) = mpsc::channel();
        let mut config = Config::new(dirs.clone(), Box::new(fake.clone()));
        config.watch = false;
        config.fetch_image = Arc::new(|_, _, _, _| Ok(None));
        let handle = spawn_with(config, move |e| {
            let _ = tx.send(e);
        });
        (handle, rx)
    }

    /// Stops the engine and returns once its thread has saved and ended.
    fn stop(handle: EngineHandle, rx: Receiver<Event>) {
        handle.send(Command::Shutdown);
        while rx.recv_timeout(Duration::from_secs(10)).is_ok() {}
    }

    #[test]
    fn rescans_and_a_restart_ask_nothing_more() {
        let tmp = TempDir::new();
        let lib = tmp.0.join("lib");
        for file in [
            "Seasonal/Yomi no Tsugai/[G] Daemons of the Shadow Realm - 01 [1080p].mkv",
            "Series/Nichijou/[Commie] Nichijou - 01 [BD 1080p].mkv",
            "Unknown Thing/[G] Another Name - 01 [1080p].mkv",
            "Perfect Blue.mkv",
        ] {
            let path = lib.join(file);
            std::fs::create_dir_all(path.parent().unwrap()).unwrap();
            std::fs::write(path, b"abc").unwrap();
        }
        let dirs = Dirs::under(&tmp.0);
        let mut data = UserData::default();
        data.settings.library_dirs = vec![lib];
        store::save_user_to(&dirs.user_file, &data).unwrap();
        // Every search comes back empty, so the second pass runs too.
        let fake = Fake::default();

        let (handle, rx) = start_on(&dirs, &fake);
        settle(&rx, &fake);
        let first = requests(&fake);
        assert!(first.queries > 4, "both passes ran: {first:?}");
        for _ in 0..10 {
            handle.send(Command::Rescan);
            std::thread::sleep(Duration::from_millis(20));
        }
        settle(&rx, &fake);
        assert_eq!(requests(&fake), first, "after rescans");
        stop(handle, rx);
        let (handle, rx) = start_on(&dirs, &fake);
        settle(&rx, &fake);
        assert_eq!(requests(&fake), first, "after a restart");
        stop(handle, rx);
    }

    /// How many AniList requests a first launch without a username costs on a real library's
    /// names, then ten rescans, then a restart.
    #[test]
    #[ignore = "set TANA_TEST_LIBRARY to a folder of shows"]
    fn real_request_counts() {
        let Some(real) = std::env::var_os("TANA_TEST_LIBRARY") else { return };
        let mirror = TempDir::new();
        let lib = mirror.0.join("lib");
        mirror_names(Path::new(&real), &lib);

        for (variant, echo) in [("searches find nothing", false), ("searches match", true)] {
            let tmp = TempDir::new();
            let dirs = Dirs::under(&tmp.0);
            let mut data = UserData::default();
            data.settings.library_dirs = vec![lib.clone()];
            // The mirror's parent is a temp folder: keep the walk inside the mirror.
            data.settings.search_roots = vec![lib.clone()];
            store::save_user_to(&dirs.user_file, &data).unwrap();
            let fake = Fake::default();
            fake.state.lock().unwrap().echo = echo;

            let (handle, rx) = start_on(&dirs, &fake);
            settle(&rx, &fake);
            let first = requests(&fake);
            let shows = scan::scan_library(std::slice::from_ref(&lib)).len();
            for _ in 0..10 {
                handle.send(Command::Rescan);
                std::thread::sleep(Duration::from_millis(100));
            }
            settle(&rx, &fake);
            let rescanned = requests(&fake);
            stop(handle, rx);
            let (handle, rx) = start_on(&dirs, &fake);
            settle(&rx, &fake);
            let restarted = requests(&fake);
            stop(handle, rx);

            println!("== {variant} ({shows} shows)");
            println!("first launch:       {first:?}");
            println!("after 10 rescans:   {rescanned:?}");
            println!("after a restart:    {restarted:?}");
            for batch in fake.state.lock().unwrap().search_log.iter().take(3) {
                println!("  e.g. {batch:?}");
            }
            assert_eq!(rescanned, first, "rescans must not ask again");
            assert_eq!(restarted, first, "a restart must not ask again");
        }
    }

    #[test]
    fn a_rescan_reuses_the_search_root_walk() {
        let tmp = TempDir::new();
        let seasonal = tmp.0.join("Torrents").join("Seasonal");
        let series = tmp.0.join("Torrents").join("Series");
        std::fs::create_dir_all(&seasonal).unwrap();
        std::fs::create_dir_all(&series).unwrap();
        let dirs = Dirs::under(&tmp.0);
        let mut data = UserData::default();
        data.settings.library_dirs = vec![seasonal.clone()];
        data.settings.anilist_user = "me".into();
        store::save_user_to(&dirs.user_file, &data).unwrap();
        let fake = frieren_fake();
        let (handle, rx) = start_on(&dirs, &fake);
        settle(&rx, &fake);

        // Frieren turns up under a search root after the walk, then the watcher fires.
        let late = series.join("Frieren");
        std::fs::create_dir_all(&late).unwrap();
        std::fs::write(late.join(FRIEREN.1), b"abc").unwrap();
        std::fs::create_dir_all(seasonal.join("Unknown Thing")).unwrap();
        std::fs::write(seasonal.join("Unknown Thing").join(UNKNOWN.1), b"abc").unwrap();
        handle.send(Command::Rescan);
        let h = Harness { handle, rx, fake, lib: seasonal.clone(), _tmp: tmp };
        let shelf = h.wait_shelf(|s| s.unlinked_folders.len() == 1);
        assert!(shelf.shows.iter().all(|s| s.key != ShowKey::Media(10) || s.folder.is_none()));
        // A change of settings walks again.
        h.handle.send(Command::UpdateSettings(Settings {
            library_dirs: vec![seasonal],
            search_roots: vec![series],
            anilist_user: "me".into(),
            ..Settings::default()
        }));
        h.wait_shelf(|s| s.shows.iter().any(|s| s.key == ShowKey::Media(10) && s.folder.is_some()));
    }

    #[test]
    fn a_held_back_request_is_not_shown_as_an_error() {
        let fake = Fake::default();
        fake.state.lock().unwrap().paced = true;
        let h = Harness::start("", &[UNKNOWN], fake);
        let deadline = Instant::now() + Duration::from_millis(800);
        while let Ok(e) = h.rx.recv_timeout(deadline.saturating_duration_since(Instant::now())) {
            match e {
                Event::Toast(t) => panic!("toast: {t}"),
                Event::Status(s) => assert_eq!((s.error, s.retry_at), (None, None)),
                _ => {}
            }
        }
        assert_eq!(h.searches(), 1, "waits for its retry time");
    }

    /// A batch holds six searches that really go out; the second pass fills the last one up.
    #[test]
    fn searches_are_packed_six_to_a_request() {
        let folders: Vec<(String, String)> = (1..=7)
            .map(|i| {
                let letter = char::from(b'A' + i);
                (format!("Folder {letter}"), format!("[G] Title {letter} - 01 [1080p].mkv"))
            })
            .collect();
        let refs: Vec<(&str, &str)> = folders.iter().map(|(a, b)| (a.as_str(), b.as_str())).collect();
        let h = Harness::start("", &refs, Fake::default());
        settle(&h.rx, &h.fake);
        let log = h.fake.state.lock().unwrap().search_log.clone();
        let sizes: Vec<usize> = log.iter().map(Vec::len).collect();
        assert_eq!(sizes, [6, 6, 2], "{log:?}");
    }

    #[test]
    fn explicit_search_roots_override_parent_dir_default() {
        let tmp = TempDir::new();
        let seasonal = tmp.0.join("Torrents").join("Seasonal");
        let default_series = tmp.0.join("Torrents").join("Series").join("Nichijou (2011) [BD 1080p]");
        let custom_root = tmp.0.join("Archive");
        let custom_nichijou = custom_root.join("Nichijou (2011) [BD 1080p]");

        std::fs::create_dir_all(&seasonal).unwrap();
        std::fs::create_dir_all(&default_series).unwrap();
        std::fs::write(default_series.join("Nichijou - 01.mkv"), b"abc").unwrap();
        std::fs::create_dir_all(&custom_nichijou).unwrap();
        std::fs::write(custom_nichijou.join("Nichijou - 01.mkv"), b"abc").unwrap();
        std::fs::write(custom_nichijou.join("Nichijou - 02.mkv"), b"abc").unwrap();

        let fake = Fake::default();
        {
            let mut s = fake.state.lock().unwrap();
            let mut nichijou = media(20, "Nichijou");
            nichijou.season_year = Some(2011);
            s.media.insert(20, nichijou);
            s.list.push(ListEntry {
                media_id: 20,
                status: ListStatus::Current,
                progress: 0,
                updated_at: 2000,
            });
        }

        let dirs = Dirs::under(&tmp.0);
        let mut data = UserData::default();
        data.settings.library_dirs = vec![seasonal.clone()];
        data.settings.search_roots = vec![custom_root.clone()];
        data.settings.anilist_user = "me".into();
        store::save_user_to(&dirs.user_file, &data).unwrap();

        let (tx, rx) = mpsc::channel();
        let mut config = Config::new(dirs, Box::new(fake.clone()));
        config.watch = false;
        config.fetch_image = Arc::new(|_, _, _, _| Ok(None));
        let handle = spawn_with(config, move |e| {
            let _ = tx.send(e);
        });
        let h = Harness { handle, rx, fake, lib: seasonal.clone(), _tmp: tmp };

        let shelf = h.wait_shelf(|s| {
            s.shows.iter().any(|show| show.key == ShowKey::Media(20) && show.folder.is_some())
        });
        let show = shelf.shows.iter().find(|s| s.key == ShowKey::Media(20)).unwrap();
        assert_eq!(show.folder.as_ref().unwrap().path, custom_nichijou);
        assert_eq!(show.episodes.len(), 2);

        // Clearing search_roots switches back to the parent of `Seasonal` (`Torrents`).
        h.handle.send(Command::UpdateSettings(Settings {
            library_dirs: vec![seasonal],
            search_roots: Vec::new(),
            anilist_user: "me".into(),
            ..Settings::default()
        }));
        let shelf = h.wait_shelf(|s| {
            s.shows
                .iter()
                .find(|show| show.key == ShowKey::Media(20))
                .and_then(|show| show.folder.as_ref())
                .is_some_and(|f| f.path == default_series)
        });
        let show = shelf.shows.iter().find(|s| s.key == ShowKey::Media(20)).unwrap();
        assert_eq!(show.episodes.len(), 1);
    }
}
