//! One module per screen. Every screen is `pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut
//! Vec<Action>)`: straight-line immediate-mode code that draws and pushes `Action`s.

pub mod card;
pub mod forms;
pub mod home;
pub mod library;
pub mod nav;
pub mod onboarding;
pub mod settings_app;
pub mod settings_show;
pub mod show;
pub mod titlebar;

use tana_kit::ui::id;
use tana_kit::{Align, Button, Icon, IconButton, Key, Motion, Rect, SnackTone, Ui};

use crate::action::Action;
use crate::state::{AppState, Route, ToastKind};
use crate::theme::*;

/// One frame of the whole window.
pub fn root(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    // a show page recolours the whole window with the show's colour
    let page_seed = match &st.route {
        Route::Show(key) => st.show(key).and_then(|s| s.accent_seed()).map(rgb_u32),
        _ => None,
    };
    crate::theme::apply(ui, st.settings.theme_seed, page_seed);
    let (w, h) = ui.size;
    st.size = (w, h);
    st.content = Rect::new(0.0, BAR_H, w, h - BAR_H);
    // tab order: the bar (layer 0), the page's Back button, the page, then a sheet
    ui.focus_layer(2);
    // the wheel belongs to a sheet over the page, not to the page behind it
    ui.block_wheel(st.sheet_shown().is_some());
    match st.route.clone() {
        Route::Home => home::ui(ui, st, out),
        Route::Library(_) => library::ui(ui, st, out),
        Route::Show(_) => show::ui(ui, st, out),
        Route::Onboarding => onboarding::ui(ui, st, out),
        Route::Settings => settings_app::ui(ui, st, out),
    }
    transitions(ui, st);
    ui.block_wheel(false);
    if matches!(st.route, Route::Show(_)) {
        ui.focus_layer(1);
        back_button(ui, st, out);
    }
    ui.focus_layer(0);
    titlebar::ui(ui, st, out);
    let sliding_out = st.sheet.is_none();
    let before = out.len();
    ui.focus_layer(3);
    if st.sheet_shown().is_some() {
        settings_show::ui(ui, st, out);
        // the sheet and its scrim stay inside the pane's rounded shape
        titlebar::corners(ui, st.content);
    }
    if sliding_out {
        // a sheet on its way out takes no input
        out.truncate(before);
        if st.sheet_gone {
            st.finish_sheet_exit();
        }
    }
    card::menu_overlay(ui, st, out);
    show::menu_overlay(ui, st, out);
    toasts(ui, st);
    global_keys(ui, st, out);
}

/// Page changes, over the page just drawn. A tab, a library or the way back from a show fades
/// in through the page ground (M3 fade through, fast effects); the show page has its own enter.
/// A poster moving between a card and the show page is drawn last, on top (container
/// transform, spatial spring). Nothing blocks input, and with reduced motion both are instant.
#[inline(never)]
fn transitions(ui: &mut Ui, st: &mut AppState) {
    let view = st.content;
    // the first page of a launch is not faded in: the first frame shows it whole
    if st.route_gen != 0 && !matches!(st.route, Route::Show(_)) {
        let a = ui.animate_from(id("route-fade", st.route_gen), 1.0, 0.0, Motion::EFFECTS_FAST);
        if a > 0.004 {
            ui.p.fill_rect(view, surface().fade(a));
        }
    }
    let Some(f) = &mut st.flight else { return };
    let (Some(at), Some(to)) = (f.at_route, f.to.take()) else {
        // the page has not drawn the poster's place (scrolled away, or another page): no flight
        if f.at_route.is_some() {
            st.flight = None;
        }
        return;
    };
    let m = if f.back { Motion::SPATIAL_FAST } else { Motion::SPATIAL_DEFAULT };
    let t = ui.animate_from(id("flight", at), 0.0, 1.0, m);
    let lerp = |a: f32, b: f32| a + (b - a) * t;
    let r = Rect::new(lerp(f.from.x, to.x), lerp(f.from.y, to.y), lerp(f.from.w, to.w), lerp(f.from.h, to.h));
    let radius = lerp(f.from_radius, f.to_radius).max(0.0);
    let show = st.shelf.shows.iter().find(|s| s.key == f.key);
    let greyed = show.is_some_and(|s| s.folder.is_none());
    let img = show.and_then(card::poster_key).and_then(|k| st.images.as_mut()?.get(k));
    ui.p.push_clip(view);
    // on the way to the show page a greyed poster has the page's ground under it, as there
    if greyed && !f.back {
        ui.p.fill_rounded_rect(r, radius, surface_container());
    }
    match img {
        Some(img) => ui.p.draw_image(&img, r, radius, if greyed { 0.45 } else { 1.0 }, greyed),
        None => ui.p.fill_rounded_rect(r, radius, surface_container_low()),
    }
    ui.p.stroke_rounded_rect(r, radius, edge());
    ui.p.pop_clip();
    if t >= 1.0 {
        // landed: one more frame lets the page draw the poster itself (badge, name, greying)
        st.flight = None;
        ui.request_redraw();
    }
}

/// The show page's Back button, pinned to the pane's corner while the page scrolls.
fn back_button(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>) {
    let r = Rect::new(st.content.x + 12.0, st.content.y + 12.0, 40.0, 40.0);
    ui.p.fill_rounded_rect(r, 20.0, surface_container());
    let b = IconButton::new(id("show-back", 0), Icon::Back).fit(40.0).show(ui, r);
    if b.hovered {
        let to = match st.back.last() {
            Some(Route::Library(name)) => name.as_str(),
            Some(Route::Settings) => "Settings",
            _ => "Home",
        };
        ui.tooltip(&b, &format!("Back to {to}"));
    }
    if b.clicked {
        out.push(Action::Back);
    }
}

/// Keys no widget took.
#[inline(never)]
fn global_keys(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    if ui.key(Key::Escape, false, false) {
        if st.sheet.is_some() {
            out.push(Action::CloseSheet);
        } else if !st.filter.text().is_empty() {
            st.filter.clear();
            ui.request_redraw();
        } else if matches!(st.route, Route::Show(_) | Route::Settings) {
            out.push(Action::Back);
        }
    }
    // Onboarding has no filter, no settings and nowhere to go back to; the sheet is modal.
    let free = st.sheet.is_none() && st.route != Route::Onboarding;
    if (ui.key(Key::Char('/'), false, false) || ui.key(Key::Char('f'), true, false)) && free {
        ui.set_focus(Some(titlebar::filter_id()));
    }
    if (ui.key(Key::Backspace, false, false) || ui.key(Key::Left, false, true)) && free {
        out.push(Action::Back);
    }
    if ui.key(Key::Char(','), true, false) && free && st.route != Route::Settings {
        out.push(Action::Open(Route::Settings));
    }
    // One window, so closing it quits.
    if ui.key(Key::Char('w'), true, false) || ui.key(Key::Char('q'), true, false) {
        out.push(Action::Quit);
    }
}

/// Bottom-left, newest on top, 3 at most.
#[inline(never)]
fn toasts(ui: &mut Ui, st: &AppState) {
    let (_, h) = ui.size;
    let mut bottom = h - 24.0;
    for t in &st.toasts {
        let tone = match t.kind {
            ToastKind::Info => SnackTone::Normal,
            ToastKind::Warn => SnackTone::Warn,
            ToastKind::Error => SnackTone::Error,
        };
        let key = id(&t.text, 0x544F_4153);
        let (top, _) = ui.snackbar(key, 24.0, bottom, &t.text, None, tone, 420.0);
        bottom = top - 8.0;
    }
}

/// A modal side sheet over the content area (420 wide, M3 side sheet), with its title and close
/// button. Returns the body rectangle under the header. Clicking the scrim or the close button
/// closes it.
pub fn sheet_frame(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, title: &str) -> Rect {
    let open = st.sheet.is_some();
    let f = ui.side_sheet_state(0, st.content, 420.0, title, open);
    if f.close {
        out.push(Action::CloseSheet);
    }
    st.sheet_gone = f.closed;
    f.body
}

/// Placeholder body for pages not built yet: a heading and a Back button.
pub fn stub_page(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, title: &str, note: &str) {
    let c = st.content;
    ui.text(Rect::new(GUTTER, c.y + 24.0, c.w - 64.0, PAGE_TITLE.lh), title, &PAGE_TITLE.s, on_surface(), Align::Left);
    ui.text(Rect::new(GUTTER, c.y + 68.0, c.w - 64.0, 24.0), note, &BODY.s, on_surface_variant(), Align::Left);
    if Button::new(id("stub-back", 0), "Back").icon(Icon::ChevronLeft).show_at(ui, GUTTER, c.y + 108.0).clicked {
        out.push(Action::Back);
    }
}
