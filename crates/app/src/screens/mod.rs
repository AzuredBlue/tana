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
use tana_kit::{Align, Button, Icon, Key, Rect, SnackTone, Ui};

use crate::action::Action;
use crate::state::{AppState, Route, Sheet, ToastKind};
use crate::theme::*;

/// One frame of the whole window.
pub fn root(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    crate::theme::apply(ui, st.settings.theme_seed);
    let (w, h) = ui.size;
    st.size = (w, h);
    st.content = Rect::new(0.0, BAR_H, w, h - BAR_H);
    // tab order: the bar (layer 0), then the content, then a sheet
    ui.focus_layer(1);
    // the wheel belongs to a sheet over the page, not to the page behind it
    ui.block_wheel(st.sheet_shown().is_some());
    match st.route.clone() {
        Route::Home => home::ui(ui, st, out),
        Route::Library(_) => library::ui(ui, st, out),
        Route::Show(_) => show::ui(ui, st, out),
        Route::Onboarding => onboarding::ui(ui, st, out),
    }
    ui.block_wheel(false);
    ui.focus_layer(0);
    titlebar::ui(ui, st, out);
    let sliding_out = st.sheet.is_none();
    let before = out.len();
    ui.focus_layer(2);
    match st.sheet_shown().cloned() {
        Some(Sheet::AppSettings) => settings_app::ui(ui, st, out),
        Some(Sheet::ShowSettings(_)) => settings_show::ui(ui, st, out),
        None => {}
    }
    if sliding_out {
        // a sheet on its way out takes no input
        out.truncate(before);
        if st.sheet_gone {
            st.finish_sheet_exit();
        }
    }
    card::menu_overlay(ui, st, out);
    toasts(ui, st);
    global_keys(ui, st, out);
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

/// A modal side sheet over the content area (400 wide, M3 side sheet), with its title and close
/// button. Returns the body rectangle under the header. Clicking the scrim or the close button
/// closes it.
pub fn sheet_frame(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, title: &str) -> Rect {
    let open = st.sheet.is_some();
    let f = ui.side_sheet_state(0, st.content, 400.0, title, open);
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
