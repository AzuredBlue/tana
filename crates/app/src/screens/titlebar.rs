//! The 48 px top bar: wordmark, tabs, filter, sync status, settings and window controls.
//! It is also the window's drag area.

use crate::clock::now;
use tana_kit::ui::id;
use tana_kit::{Align, Color, Cursor, FieldAction, Icon, IconButton, Motion, Rect, Ui};
use tana_kit::widgets::Id;

use super::nav;
use crate::action::Action;
use crate::state::{AppState, Route, Sheet};
use crate::theme::*;

pub fn filter_id() -> Id {
    id("filter", 0)
}

fn sync_text(st: &AppState) -> (String, Color) {
    let s = &st.status;
    if !st.status_known {
        // the engine reports within moments of the launch; until then there is nothing true to say
        (String::new(), on_surface_variant())
    } else if s.syncing {
        ("Syncing\u{2026}".into(), on_surface_variant())
    } else if s.error.is_some() || s.unknown_user {
        ("Sync failed".into(), error())
    } else if let Some(at) = s.last_synced {
        (format!("Synced {}", super::forms::ago(at, now())), on_surface_variant())
    } else {
        ("Not synced yet".into(), on_surface_variant())
    }
}

/// The window buttons at the right edge (not tab stops: the window manager has its own keys).
fn window_controls(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, x0: f32) {
    let max_icon = if st.maximized { Icon::WinRestore } else { Icon::WinMaximize };
    let controls = [(Icon::WinMinimize, 0), (max_icon, 1), (Icon::Close, 2)];
    for (i, (ic, kind)) in controls.into_iter().enumerate() {
        let r = Rect::new(x0 + i as f32 * 46.0, 0.0, 46.0, BAR_H);
        let resp = ui.interact(id("winctl", kind), r);
        if resp.hovered {
            ui.p.fill_rect(r, if kind == 2 { error_container() } else { on_surface().fade(0.08) });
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

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let (w, _) = ui.size;
    let bar = Rect::new(0.0, 0.0, w, BAR_H);
    ui.p.fill_rect(bar, surface_container());

    // drag area: registered first, so everything else is on top of it
    let drag = ui.interact(id("drag", 0), bar);
    if drag.pressed {
        out.push(if ui.press_count() >= 2 { Action::ToggleMaximize } else { Action::DragWindow });
    }

    // wordmark (a mouse shortcut for Home; the Home tab is the keyboard's)
    let ww = ui.measure("tana", &WORDMARK.s);
    let wm = Rect::new(16.0, 0.0, ww, BAR_H);
    let r = ui.interact(id("wordmark", 0), wm);
    if r.hovered {
        ui.set_cursor(Cursor::Pointer);
    }
    if r.clicked {
        out.push(Action::Nav(Route::Home));
    }
    ui.text(wm, "tana", &WORDMARK.s, on_surface(), Align::Left);

    let cx0 = w - 3.0 * 46.0;
    if st.route == Route::Onboarding {
        window_controls(ui, st, out, cx0);
        return;
    }

    // layout from the right: settings, refresh, sync status, filter
    let gear = Rect::new(cx0 - 44.0, 4.0, 40.0, 40.0);
    let refresh = Rect::new(gear.x - 4.0 - 40.0, 4.0, 40.0, 40.0);
    let mut left = refresh.x;
    let (sync, sync_c) = sync_text(st);
    let sync_w = ui.measure(&sync, &HINT.s);
    if w >= 1100.0 {
        left = refresh.x - 12.0 - sync_w;
    }
    let fid = filter_id();
    let collapsed = w < 1000.0 && st.filter.text().is_empty() && !ui.is_focused(fid);
    // a 36 high pill; it grows by 36 while it has focus or text
    let grow = ui.animate(id("filter-grow", 0), if ui.is_focused(fid) || !st.filter.text().is_empty() { 36.0 } else { 0.0 }, Motion::SPATIAL_FAST);
    let fw = if collapsed { 40.0 } else { 300.0 + grow };
    let fr = if collapsed { Rect::new(left - 16.0 - fw, 4.0, fw, 40.0) } else { Rect::new(left - 16.0 - fw, 6.0, fw, 36.0) };

    // drawn left to right, which is the tab order: tabs, filter, refresh, settings
    let more = nav::ui(ui, st, out, 16.0 + ww + 24.0, fr.x - 16.0);

    // filter field (a search button below 1000 px, expanding while it has focus or text)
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
                // a show page has nothing to filter: typing goes back to the grid it came from
                if matches!(st.route, Route::Show(_)) && !st.filter.text().is_empty() {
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

    if w >= 1100.0 {
        ui.text(Rect::new(left, 0.0, sync_w, BAR_H), &sync, &HINT.s, sync_c, Align::Right);
    }
    // while it syncs the button is disabled (38%)
    let rr = IconButton::new(id("refresh", 0), Icon::Refresh).fit(40.0).enabled(!st.status.syncing).show(ui, refresh);
    ui.tooltip(&rr, if sync.is_empty() { "Sync now" } else { &sync });
    if rr.clicked {
        out.push(Action::SyncNow);
    }
    let g = IconButton::new(id("gear", 0), Icon::Gear).fit(40.0).show(ui, gear);
    ui.tooltip(&g, "Settings");
    if g.clicked {
        out.push(Action::OpenSheet(Sheet::AppSettings));
    }
    window_controls(ui, st, out, cx0);
    if let Some(m) = more {
        nav::more_menu(ui, st, out, m);
    }
}
