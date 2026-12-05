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
use tana_kit::{Align, Button, Icon, Key, Motion, Rect, Ui};

use crate::action::Action;
use crate::state::{AppState, Route, Sheet, ToastKind};
use crate::theme::*;

/// One frame of the whole window.
pub fn root(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let (w, h) = ui.size;
    st.size = (w, h);
    st.content = Rect::new(0.0, BAR_H, w, h - BAR_H);
    match st.route.clone() {
        Route::Home => home::ui(ui, st, out),
        Route::Library(_) => library::ui(ui, st, out),
        Route::Show(_) => show::ui(ui, st, out),
        Route::Onboarding => onboarding::ui(ui, st, out),
    }
    titlebar::ui(ui, st, out);
    match st.sheet.clone() {
        Some(Sheet::AppSettings) => settings_app::ui(ui, st, out),
        Some(Sheet::ShowSettings(_)) => settings_show::ui(ui, st, out),
        None => {}
    }
    card::menu_overlay(ui, st, out);
    toasts(ui, st);
    global_keys(ui, st, out);
}

/// Keys no widget took.
fn global_keys(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    if ui.key(Key::Escape, false, false) {
        if st.sheet.is_some() {
            out.push(Action::CloseSheet);
        } else if !st.filter.text().is_empty() {
            st.filter.clear();
        } else if matches!(st.route, Route::Show(_)) {
            out.push(Action::Back);
        }
    }
    // Onboarding has no filter, no settings and nowhere to go back to; a sheet is modal.
    let free = st.sheet.is_none() && st.route != Route::Onboarding;
    if (ui.key(Key::Char('/'), false, false) || ui.key(Key::Char('f'), true, false)) && free {
        ui.set_focus(Some(titlebar::filter_id()));
    }
    if (ui.key(Key::Backspace, false, false) || ui.key(Key::Left, false, true)) && free {
        out.push(Action::Back);
    }
    if ui.key(Key::Char(','), true, false) && st.route != Route::Onboarding && st.sheet.is_none() {
        out.push(Action::OpenSheet(Sheet::AppSettings));
    }
}

/// Bottom-left, newest on top, 3 at most.
fn toasts(ui: &mut Ui, st: &AppState) {
    let (_, h) = ui.size;
    let mut y = h - 24.0 - 40.0;
    for t in &st.toasts {
        let tw = ui.measure(&t.text, &UI.s).min(420.0 - 32.0);
        let r = Rect::new(24.0, y, tw + 32.0, 40.0);
        ui.p.fill_rounded_rect(r, 4.0, RAISED);
        ui.p.stroke_rounded_rect(r, 4.0, LINE);
        let c = match t.kind {
            ToastKind::Info => TEXT,
            ToastKind::Warn => WARN,
            ToastKind::Error => BAD,
        };
        ui.text(r.inset_xy(16.0, 0.0), &t.text, &UI.s, c, Align::Left);
        y -= 48.0;
    }
}

/// A sheet over the content area: scrim, a 440 wide panel, title and close button. Returns the
/// body rectangle (under the 56 px header). Clicking the scrim or the close button closes it.
pub fn sheet_frame(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, title: &str) -> Rect {
    let c = st.content;
    let backdrop = ui.interact(id("sheet-scrim", 0), c);
    // slides in from the right with a spatial spring; the scrim fades with it
    let t = ui.animate_from(id("sheet-slide", 0), 0.0, 1.0, Motion::SPATIAL_DEFAULT);
    ui.p.fill_rect(c, scrim().fade(t.clamp(0.0, 1.0)));
    let panel = Rect::new(c.right() - 440.0 * t, c.y, 440.0, c.h);
    ui.interact(id("sheet-panel", 0), panel);
    ui.p.fill_rect(panel, SURFACE_CONTAINER);
    ui.p.vline(panel.x, panel.y, panel.bottom(), LINE);
    ui.text(Rect::new(panel.x + 24.0, panel.y, 340.0, 56.0), title, &ROW_HEADING.s, TEXT, Align::Left);
    let close = Rect::new(panel.right() - 44.0, panel.y + 12.0, 32.0, 32.0);
    let x = ui.icon_button(id("sheet-close", 0), close, Icon::Close, false, true);
    ui.p.hline(panel.x + 1.0, panel.right(), panel.y + 56.0, LINE_SOFT);
    if backdrop.clicked || x.clicked {
        out.push(Action::CloseSheet);
    }
    Rect::new(panel.x, panel.y + 57.0, panel.w, panel.h - 57.0)
}

/// Placeholder body for pages not built yet: a heading and a Back button.
pub fn stub_page(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, title: &str, note: &str) {
    let c = st.content;
    ui.text(Rect::new(GUTTER, c.y + 24.0, c.w - 64.0, PAGE_TITLE.lh), title, &PAGE_TITLE.s, TEXT, Align::Left);
    ui.text(Rect::new(GUTTER, c.y + 68.0, c.w - 64.0, 24.0), note, &BODY.s, TEXT_2, Align::Left);
    if Button::new(id("stub-back", 0), "Back").icon(Icon::ChevronLeft).show_at(ui, GUTTER, c.y + 108.0).clicked {
        out.push(Action::Back);
    }
}
