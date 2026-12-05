//! Framework floor: an empty gpui window with one line of text. Used to measure what a bare
//! gpui 0.2.2 window costs.

use gpui::{AppContext as _, App, Application, Bounds, Context, IntoElement, ParentElement, Render, Styled, Window,
    WindowBounds, WindowOptions, div, px, rgb, size};

struct Empty;

impl Render for Empty {
    fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
        div().size_full().bg(rgb(0x000000)).text_color(rgb(0xffffff)).child("empty")
    }
}

fn main() {
    // Set TANA_TRACE_STARTUP=1 to print how long gpui takes before its `run` closure starts.
    let start = std::time::Instant::now();
    let trace = std::env::var_os("TANA_TRACE_STARTUP").is_some();
    Application::new().run(move |cx: &mut App| {
        if trace {
            eprintln!("[empty] gpui app running {:.1} ms", start.elapsed().as_secs_f64() * 1e3);
        }
        let bounds = Bounds::centered(None, size(px(1280.), px(820.)), cx);
        cx.open_window(
            WindowOptions { window_bounds: Some(WindowBounds::Windowed(bounds)), ..Default::default() },
            |_, cx| cx.new(|_| Empty),
        )
        .unwrap();
        cx.activate(true);
    });
}
