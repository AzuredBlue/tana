//! tana: the shelf of downloaded anime. Thin entry point: load the boot shelf, run the kit.
//!
//! malloc tuning (mmap threshold, one arena) is done by `tana_kit::run`.

// The state, actions and theme carry what the screens still to be written will use.
#![allow(dead_code)]

mod action;
mod engine_link;
mod libraries;
mod picker;
mod screens;
mod state;
mod theme;

use tana_core::engine::{self, Event as EngineEvent};
use tana_core::images::poster_width_for_card;
use tana_core::model::AfterPlay;
use tana_kit::{App, Cx, Event, ImageCache, Painter, UiState, WindowOpts};

use action::Action;
use engine_link::Msg;
use state::AppState;

/// Timer token: a toast may have expired.
const TOK_TOAST: u64 = 1;

struct Tana {
    st: AppState,
    ui: UiState,
    actions: Vec<Action>,
    start_sent: bool,
}

impl App for Tana {
    type Msg = Msg;

    fn init(&mut self, cx: &mut Cx<Msg>) {
        self.st.scale = cx.scale();
        self.st.size = cx.size();
        self.st.maximized = cx.is_maximized();
        self.st.images = Some(ImageCache::new(8 << 20, cx.proxy().waker()));
        self.st.apply_boot_env();
    }

    fn event(&mut self, cx: &mut Cx<Msg>, ev: Event<Msg>) {
        match ev {
            Event::User(Msg::StartEngine) => {
                let width = poster_width_for_card(theme::CARD_W, self.st.scale);
                self.st.link.start(cx.proxy(), width);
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
                        AfterPlay::Close => cx.exit(),
                    },
                    EngineEvent::PlayerClosed if self.st.exit_on_player_closed => cx.exit(),
                    _ => {}
                }
                self.st.on_engine(e);
                cx.request_redraw();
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
            Event::Resized { .. } => {
                self.st.maximized = cx.is_maximized();
                cx.request_redraw();
            }
            Event::ScaleChanged(s) => {
                self.st.set_scale(s);
                cx.request_redraw();
            }
            Event::CloseRequested => self.st.link.send(engine::Command::Shutdown),
            Event::MouseDown { button: tana_kit::MouseButton::Back, .. } => {
                action::apply(&mut self.st, cx, Action::Back);
                cx.request_redraw();
            }
            other => self.ui.event(cx, &other),
        }
        self.flush_timer(cx);
    }

    fn paint(&mut self, cx: &mut Cx<Msg>, p: &mut Painter) {
        p.clear(theme::BG);
        let (st, actions) = (&mut self.st, &mut self.actions);
        self.ui.run(cx, p, |ui| screens::root(ui, st, actions));
        if !self.actions.is_empty() {
            for a in std::mem::take(&mut self.actions) {
                action::apply(&mut self.st, cx, a);
            }
            // A click changed the state: draw the result.
            cx.request_redraw();
        }
        if !self.start_sent && !cx.headless() {
            // The engine starts after this frame is presented (the message is handled after it).
            self.start_sent = true;
            cx.proxy().send(Msg::StartEngine);
        }
        self.flush_timer(cx);
    }
}

impl Tana {
    fn flush_timer(&mut self, cx: &mut Cx<Msg>) {
        if let Some(d) = self.st.take_timer() {
            cx.after(d, TOK_TOAST);
        }
    }
}

fn main() {
    let boot = engine::load_boot(&engine_link::dirs());
    let app = Tana { st: AppState::new(boot), ui: UiState::new(theme::palette()), actions: Vec::new(), start_sent: false };
    tana_kit::run(app, WindowOpts::default());
}
