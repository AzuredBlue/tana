//! The 48 px top bar: wordmark, tabs, filter, AniList trouble, settings and window controls.
//! It is also the window's drag area, and it rounds the top corners of the pane below it.

use tana_kit::ui::id;
use tana_kit::{Align, Cursor, FieldAction, Icon, IconButton, IconVariant, Rect, Ui};
use tana_kit::widgets::Id;

use super::nav;
use crate::action::Action;
use crate::state::{AppState, Route};
use crate::theme::*;

/// Hit width of a window button.
const CONTROL_W: f32 = 46.0;
const FILTER_W: f32 = 280.0;

pub fn filter_id() -> Id {
    id("filter", 0)
}

/// Paints the bar's colour outside the rounded top corners of the pane, over whatever the page
/// drew there.
pub fn corners(ui: &mut Ui, pane: Rect) {
    ui.p.fill_outside_rounded(pane, pane, [PANE_RADIUS, PANE_RADIUS, 0.0, 0.0], surface_container());
}

/// The window buttons at the right edge (not tab stops: the window manager has its own keys).
fn window_controls(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, x0: f32) {
    let max_icon = if st.maximized { Icon::WinRestore } else { Icon::WinMaximize };
    let controls = [(Icon::WinMinimize, 0), (max_icon, 1), (Icon::Close, 2)];
    for (i, (ic, kind)) in controls.into_iter().enumerate() {
        let r = Rect::new(x0 + i as f32 * CONTROL_W, 0.0, CONTROL_W, BAR_H);
        let resp = ui.interact(id("winctl", kind), r);
        if resp.hovered {
            ui.p.fill_rounded_rect(r.centered(36.0, 36.0), 18.0, if kind == 2 { error_container() } else { on_surface().fade(0.08) });
        }
        ui.icon(r, ic, if resp.hovered { on_surface() } else { on_surface_variant() }, false);
        if resp.clicked {
            out.push(match kind {
                0 => Action::Minimize,
                1 => Action::ToggleMaximize,
                _ => Action::Quit,
            });
        }
    }
}

/// The wordmark, one tab and the "More" tab stay clear of the trouble text.
const TROUBLE_MIN_X: f32 = 280.0;

/// Syncing needs no one, so the bar says nothing about it until it fails. Draws the trouble so
/// that it ends at `right` and returns where it starts.
fn trouble(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, right: f32) -> Option<f32> {
    let unknown = st.status.unknown_user;
    if !unknown && st.status.error.is_none() {
        return None;
    }
    let text = if unknown { "AniList user not found" } else { "Can't reach AniList" };
    let w = ui.measure(text, &HINT.s);
    // no room beside the tabs: the settings page says it
    if right - w < TROUBLE_MIN_X {
        return None;
    }
    let r = Rect::new(right - w, (BAR_H - 32.0) / 2.0, w, 32.0);
    let resp = if unknown { ui.control(id("sync-trouble", 0), r) } else { ui.interact(id("sync-trouble", 0), r) };
    ui.text(r, text, &HINT.s, error(), Align::Left);
    if unknown {
        if resp.hovered {
            ui.set_cursor(Cursor::Pointer);
        }
        ui.focus_ring(resp.id, r, 8.0);
        if resp.clicked && st.route != Route::Settings {
            out.push(Action::Open(Route::Settings));
        }
    } else if resp.hovered {
        ui.tooltip(&resp, &super::forms::status_line(st).0);
    }
    Some(r.x)
}

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let (w, _) = ui.size;
    let bar = Rect::new(0.0, 0.0, w, BAR_H);
    ui.p.fill_rect(bar, surface_container());
    corners(ui, st.content);

    // drag area: registered first, so everything else is on top of it
    let drag = ui.interact(id("drag", 0), bar);
    if drag.pressed {
        out.push(if ui.press_count() >= 2 { Action::ToggleMaximize } else { Action::DragWindow });
    }

    // wordmark (a mouse shortcut for Home; the Home tab is the keyboard's)
    let ww = ui.measure("tana", &WORDMARK.s);
    let wm = Rect::new(20.0, 0.0, ww, BAR_H);
    let r = ui.interact(id("wordmark", 0), wm);
    if r.hovered {
        ui.set_cursor(Cursor::Pointer);
    }
    if r.clicked {
        out.push(Action::Nav(Route::Home));
    }
    ui.text(wm, "tana", &WORDMARK.s, on_surface(), Align::Left);

    let cx0 = w - 3.0 * CONTROL_W;
    if st.route == Route::Onboarding {
        window_controls(ui, st, out, cx0);
        return;
    }

    // layout from the right: settings, filter, trouble
    let gear = Rect::new(cx0 - 4.0 - 40.0, 4.0, 40.0, 40.0);
    let fid = filter_id();
    let collapsed = w < 1000.0 && st.filter.text().is_empty() && !ui.is_focused(fid);
    let fr = if collapsed { Rect::new(gear.x - 8.0 - 40.0, 4.0, 40.0, 40.0) } else { Rect::new(gear.x - 8.0 - FILTER_W, 8.0, FILTER_W, 32.0) };
    let left = trouble(ui, st, out, fr.x - 12.0).unwrap_or(fr.x);

    // drawn left to right, which is the tab order: tabs, filter, settings
    let more = nav::ui(ui, st, out, wm.right() + 20.0, left - 16.0);

    // filter field (a search button below 1000 px, until it has focus or text)
    if collapsed {
        if IconButton::new(id("filter-btn", 0), Icon::Search).fit(40.0).show(ui, fr).clicked {
            ui.set_focus(Some(fid));
        }
    } else {
        // The page under the bar was drawn before the field took the key: draw it again with
        // the new text, or the results would trail one keystroke behind.
        match ui.search_bar(fid, fr, &mut st.filter) {
            FieldAction::Escape => {
                st.filter.clear();
                ui.request_redraw();
            }
            FieldAction::Changed => {
                st.home.scroll.offset = 0.0;
                // these pages have nothing to filter: typing goes back to the one they came from
                if matches!(st.route, Route::Show(_) | Route::Settings) && !st.filter.text().is_empty() {
                    out.push(Action::Back);
                }
                ui.request_redraw();
            }
            _ => {}
        }
        if st.filter.text().is_empty() && !ui.is_focused(fid) {
            ui.text(Rect::new(fr.right() - 36.0, fr.y, 24.0, fr.h), "/", &LABEL_MEDIUM.s, on_surface_variant(), Align::Right);
        }
    }

    let open = st.route == Route::Settings;
    let (icon, variant) = if open { (Icon::GearFill, IconVariant::Tonal) } else { (Icon::Gear, IconVariant::Standard) };
    let g = IconButton::new(id("gear", 0), icon).variant(variant).fit(40.0).show(ui, gear);
    ui.tooltip(&g, "Settings");
    if g.clicked {
        out.push(if open { Action::Back } else { Action::Open(Route::Settings) });
    }
    window_controls(ui, st, out, cx0);
    if let Some(m) = more {
        nav::more_menu(ui, st, out, m);
    }
}
