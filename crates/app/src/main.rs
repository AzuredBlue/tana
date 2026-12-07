//! tana: the shelf of downloaded anime. Thin entry point: load the boot shelf, run the kit.
//!
//! malloc tuning (mmap threshold, one arena) is done by `tana_kit::run`.

// The state, actions and theme carry what the screens still to be written will use.
#![allow(dead_code)]

mod action;
mod clock;
mod engine_link;
mod libraries;
mod picker;
mod screens;
mod state;
mod theme;

use std::sync::{Arc, OnceLock};

use tana_core::engine::{self, Event as EngineEvent};
use tana_core::images::poster_width_for_card;
use tana_core::model::AfterPlay;
use tana_kit::{App, Cx, Event, ImageCache, Painter, UiState, WindowOpts};

use action::Action;
use engine_link::Msg;
use state::AppState;

/// Timer token: a toast may have expired.
const TOK_TOAST: u64 = 1;
/// Timer token: a text that counts time ("Synced 5 min ago") may read differently now.
const TOK_CLOCK: u64 = 2;

struct Tana {
    st: AppState,
    ui: UiState,
    actions: Vec<Action>,
    start_sent: bool,
    /// The focused widget at the end of the last frame (for `TANA_SCRIPT` checks).
    focus: Option<tana_kit::widgets::Id>,
    /// The first frame polled the image cache.
    polled: bool,
    /// Where the display scale is remembered (None in scripted and headless runs).
    scale_file: Option<std::path::PathBuf>,
    /// When the last painted frame's time texts change next (Unix seconds).
    clock_due: Option<i64>,
    /// The moment the pending clock timer is set for.
    clock_armed: Option<i64>,
}

impl App for Tana {
    type Msg = Msg;

    fn init(&mut self, cx: &mut Cx<Msg>) {
        let guessed = self.st.scale;
        self.st.scale = cx.scale();
        self.st.size = cx.size();
        self.st.maximized = cx.is_maximized();
        let waker = cx.proxy().waker();
        let _ = WAKER.set(waker.clone());
        if (guessed - cx.scale()).abs() > 0.001 {
            // The posters decoding since before the window were sized for another scale: drop
            // them (the old cache's workers stop with it) and remember this scale for next time.
            self.st.images = None;
            if let Some(f) = &self.scale_file {
                let _ = std::fs::write(f, cx.scale().to_string());
            }
        }
        match &mut self.st.images {
            // Posters decoded while the window was being made are in the first frame.
            Some(cache) => {
                cache.poll();
                if std::env::var_os("TANA_TRACE_STARTUP").is_some_and(|v| v == "1") {
                    eprintln!("[startup] posters ready for the first frame: {}", cache.len());
                }
            }
            None => self.st.images = Some(ImageCache::new(8 << 20, waker)),
        }
        self.st.apply_boot_env();
    }

    fn event(&mut self, cx: &mut Cx<Msg>, ev: Event<Msg>) {
        match ev {
            Event::User(Msg::StartEngine) => {
                let width = poster_width_for_card(theme::CARD_W, self.st.scale);
                // TANA_OFFLINE=1: no AniList and no downloads in windowed runs too (measurements).
                let offline = cx.scripted() || std::env::var_os("TANA_OFFLINE").is_some_and(|v| v == "1");
                self.st.link.start(cx.proxy(), width, offline);
            }
            Event::User(Msg::Picked(target, outcome)) => {
                action::apply(&mut self.st, cx, Action::Picked(target, outcome));
                cx.request_redraw();
            }
            Event::User(Msg::Engine(e)) => {
                match &e {
                    EngineEvent::Playing { timed } => match self.st.settings.after_play {
                        AfterPlay::Stay => {}
                        AfterPlay::Minimize => cx.minimize(),
                        // The window stays in the kit, so a timed player minimises it and tana
                        // leaves once the player closed and the engine counted the episode.
                        AfterPlay::Close if *timed => {
                            cx.minimize();
                            self.st.exit_on_player_closed = true;
                        }
                        AfterPlay::Close => {
                            self.st.link.shutdown();
                            cx.exit();
                        }
                    },
                    EngineEvent::PlayerClosed if self.st.exit_on_player_closed => {
                        self.st.link.shutdown();
                        cx.exit();
                    }
                    _ => {}
                }
                if self.st.on_engine(e) {
                    cx.request_redraw();
                }
            }
            Event::Wake => {
                if self.st.images.as_mut().is_some_and(|c| !c.poll().is_empty()) {
                    cx.request_redraw();
                }
            }
            Event::Timer(TOK_TOAST) => {
                if self.st.prune_toasts() {
                    cx.request_redraw();
                }
            }
            Event::Timer(TOK_CLOCK) => {
                self.clock_armed = None;
                if self.clock_due.is_some_and(|t| clock::now() >= t) {
                    cx.request_redraw();
                } else {
                    // an older timer, or the clock is behind the timer thread: wait again
                    self.arm_clock(cx);
                }
            }
            Event::Resized { .. } => {
                self.st.maximized = cx.is_maximized();
                cx.request_redraw();
            }
            Event::ScaleChanged(s) => {
                self.st.set_scale(s);
                cx.request_redraw();
            }
            Event::CloseRequested => self.st.link.shutdown(),
            Event::MouseDown { button: tana_kit::MouseButton::Back, .. } => {
                action::apply(&mut self.st, cx, Action::Back);
                cx.request_redraw();
            }
            other => {
                if let Event::Focus(f) = &other {
                    self.st.link.send(engine::Command::SetFocused(*f));
                }
                self.ui.event(cx, &other);
            }
        }
        self.flush_timer(cx);
    }

    fn paint(&mut self, cx: &mut Cx<Msg>, p: &mut Painter) {
        if !self.polled {
            // Whatever the decode threads finished since `init`; the rest arrives by `Wake`.
            self.polled = true;
            if let Some(c) = &mut self.st.images {
                c.poll();
            }
        }
        p.clear(theme::ground());
        let (st, actions) = (&mut self.st, &mut self.actions);
        let focus = &mut self.focus;
        self.ui.reduce_motion = st.settings.reduce_motion;
        clock::begin_frame();
        self.ui.run(cx, p, |ui| {
            screens::root(ui, st, actions);
            *focus = ui.focus();
        });
        self.clock_due = clock::next_change();
        self.arm_clock(cx);
        if !self.actions.is_empty() {
            for a in std::mem::take(&mut self.actions) {
                action::apply(&mut self.st, cx, a);
            }
            // A click changed the state: draw the result.
            cx.request_redraw();
        }
        // Scripted runs start the engine only on `engine on`, and only on a TANA_ROOT fixture.
        let engine_wanted = if cx.scripted() { cx.engine_on() && std::env::var_os("TANA_ROOT").is_some() } else { !cx.headless() };
        if !self.start_sent && engine_wanted {
            // The engine starts after this frame is presented (the message is handled after it).
            self.start_sent = true;
            cx.proxy().send(Msg::StartEngine);
        }
        self.flush_timer(cx);
    }

    fn script_mode(&mut self) {
        // one animation step per painted frame, as the script clock advances 16 ms per frame
        self.ui.set_dt(0.016);
    }

    fn script_query(&mut self, key: &str) -> Option<String> {
        self.query(key)
    }
}

impl Tana {
    /// `expect <key> <text>` in TANA_SCRIPT runs. Keys: route, sheet, show (the open show's
    /// title), focus, toast, libs, shows, count:<library>, progress:<title>, filter, user,
    /// players, engine, provisional, status, settings, scroll (home), picker.
    fn query(&self, key: &str) -> Option<String> {
        let st = &self.st;
        let title = |k: &tana_core::library::ShowKey| st.show(k).map(|s| s.title.clone()).unwrap_or_else(|| format!("{k:?}"));
        let (name, arg) = key.split_once(':').unwrap_or((key, ""));
        Some(match name {
            "route" => match &st.route {
                state::Route::Home => "home".into(),
                state::Route::Library(n) => format!("library:{n}"),
                state::Route::Show(k) => format!("show:{}", title(k)),
                state::Route::Onboarding => format!("onboarding:{}", st.onboarding.step),
            },
            "sheet" => match &st.sheet {
                None => "none".into(),
                Some(state::Sheet::AppSettings) => "settings".into(),
                Some(state::Sheet::ShowSettings(k)) => format!("show-settings:{}", title(k)),
            },
            "show" => match (&st.route, &st.sheet) {
                (_, Some(state::Sheet::ShowSettings(k))) | (state::Route::Show(k), _) => title(k),
                _ => "none".into(),
            },
            // `focus` alone: the focused id (a hash), or none. `focus:<name>[:<n>]`: whether the
            // widget `id(name, n)` has the focus (names are in the screens, e.g. ob-user, filter).
            "focus" if arg.is_empty() => match self.focus {
                Some(id) => format!("{id}"),
                None => "none".into(),
            },
            "focus" => {
                let (n, i) = arg.split_once(':').unwrap_or((arg, "0"));
                (self.focus == Some(tana_kit::ui::id(n, i.parse().unwrap_or(0)))).to_string()
            }
            "toast" => st.toasts.iter().map(|t| t.text.as_str()).collect::<Vec<_>>().join(" | "),
            "libs" => st.libs.iter().map(|l| l.name.as_str()).collect::<Vec<_>>().join(","),
            "tabs" => st.libs.iter().filter(|l| !l.hidden).map(|l| l.name.as_str()).collect::<Vec<_>>().join(","),
            "reduce_motion" => st.settings.reduce_motion.to_string(),
            "sort" => st.settings.library_sort.get(&arg.replace('_', " ")).cloned().unwrap_or_default(),
            "shows" => st.shelf.shows.iter().map(|s| s.title.as_str()).collect::<Vec<_>>().join(","),
            // keys have no spaces: `_` stands for one in a library name (`count:Non_seasonal`),
            // and a show is found by a part of its title (`progress:Dandadan`)
            "count" if !arg.is_empty() => {
                let want = arg.replace('_', " ");
                st.libs.iter().find(|l| l.name == want)?.count.to_string()
            }
            "count" => st.shelf.shows.len().to_string(),
            "progress" => {
                let s = st.shelf.shows.iter().find(|s| s.title.contains(arg))?;
                format!("{}", s.progress)
            }
            "next" => {
                let s = st.shelf.shows.iter().find(|s| s.title.contains(arg))?;
                s.next_episode.map(|e| e.to_string()).unwrap_or_else(|| "none".into())
            }
            "filter" => st.filter.text().to_string(),
            "user" => st.settings.anilist_user.clone(),
            "players" => st.players.len().to_string(),
            "engine" => if st.link.started() { "on" } else { "off" }.into(),
            "provisional" => st.shelf.provisional.to_string(),
            "status" => format!("{:?}", st.status),
            "settings" => format!("{:?}", st.settings),
            "scroll" => format!("{:.0}", st.home.scroll.offset),
            "opened" => st.opened.iter().map(|p| p.display().to_string()).collect::<Vec<_>>().join(","),
            "picker" => format!("busy={:?} manual={:?}", st.picker.busy, st.picker.manual),
            _ => return None,
        })
    }
}

impl Tana {
    /// One coarse timer for the moment the drawn time texts change; none while nothing counts.
    fn arm_clock(&mut self, cx: &mut Cx<Msg>) {
        let Some(due) = self.clock_due else { return };
        if self.clock_armed.is_some_and(|a| a <= due) {
            return;
        }
        // a little past the second, so the texts have changed when it fires
        let wait = std::time::Duration::from_secs((due - clock::now()).max(0) as u64) + std::time::Duration::from_millis(500);
        cx.after_tick(wait, TOK_CLOCK);
        self.clock_armed = Some(due);
    }

    fn flush_timer(&mut self, cx: &mut Cx<Msg>) {
        if let Some(d) = self.st.take_timer() {
            cx.after(d, TOK_TOAST);
        }
    }
}

/// The kit's waker, known once the window exists. The poster decode threads started in `main`
/// call it; before it is set `init` collects their results itself.
static WAKER: OnceLock<Arc<dyn Fn() + Send + Sync>> = OnceLock::new();

fn main() {
    let dirs = engine_link::dirs();
    let boot = engine::load_boot(&dirs);
    let mut st = AppState::new(boot);
    // The display scale is only known with the window; the last one seen is the best guess for
    // sizing the first posters (a wrong guess costs one discarded decode, see `init`).
    let scale_file = dirs.boot_file.with_file_name("last-scale");
    // Scripted and headless runs stay deterministic: their posters load on demand as before.
    let plain = std::env::var_os("TANA_SCRIPT").is_none() && std::env::var_os("TANA_SCREENSHOT").is_none();
    if plain {
        if let Some(s) = std::fs::read_to_string(&scale_file).ok().and_then(|t| t.trim().parse::<f32>().ok()) {
            st.scale = s.clamp(0.5, 4.0);
        }
        let waker: Arc<dyn Fn() + Send + Sync> = Arc::new(|| {
            if let Some(w) = WAKER.get() {
                w();
            }
        });
        st.prefetch_posters(waker, WindowOpts::default().size);
    }
    let app = Tana { st, ui: UiState::new(theme::palette()), actions: Vec::new(), start_sent: false, focus: None, polled: false, scale_file: plain.then_some(scale_file), clock_due: None, clock_armed: None };
    tana_kit::run(app, WindowOpts::default());
}
