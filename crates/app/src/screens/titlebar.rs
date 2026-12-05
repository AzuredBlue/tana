//! The 48 px top bar: wordmark, tabs, filter, sync status, settings and window controls.
//! It is also the window's drag area.

use tana_core::model::now;
use tana_kit::ui::id;
use tana_kit::{Align, Color, Cursor, FieldAction, FieldStyle, Icon, Rect, Ui};
use tana_kit::widgets::Id;

use super::nav;
use crate::action::Action;
use crate::state::{AppState, Route, Sheet};
use crate::theme::*;

pub fn filter_id() -> Id {
    id("filter", 0)
}

fn relative(at: i64) -> String {
    let secs = (now() - at).max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86400),
    }
}

fn sync_text(st: &AppState) -> (String, Color) {
    let s = &st.status;
    if s.syncing {
        ("Syncing\u{2026}".into(), TEXT_3)
    } else if s.error.is_some() || s.unknown_user {
        ("Sync failed".into(), BAD)
    } else if let Some(at) = s.last_synced {
        (format!("Synced {}", relative(at)), TEXT_3)
    } else {
        ("Not synced yet".into(), TEXT_3)
    }
}

pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let (w, _) = ui.size;
    let bar = Rect::new(0.0, 0.0, w, BAR_H);
    ui.p.fill_rect(bar, CHROME);
    ui.p.hline(0.0, w, BAR_H - 1.0, LINE_SOFT);

    // drag area: registered first, so everything else is on top of it
    let drag = ui.interact(id("drag", 0), bar);
    if drag.pressed {
        out.push(if ui.press_count() >= 2 { Action::ToggleMaximize } else { Action::DragWindow });
    }

    // wordmark
    let ww = ui.measure("tana", &WORDMARK.s);
    let wm = Rect::new(16.0, 0.0, ww, BAR_H);
    let r = ui.interact(id("wordmark", 0), wm);
    if r.hovered {
        ui.set_cursor(Cursor::Pointer);
    }
    if r.clicked {
        out.push(Action::Nav(Route::Home));
    }
    ui.text(wm, "tana", &WORDMARK.s, TEXT, Align::Left);

    // window controls
    let max_icon = if st.maximized { Icon::WinRestore } else { Icon::WinMaximize };
    let controls = [(Icon::WinMinimize, 0), (max_icon, 1), (Icon::Close, 2)];
    let cx0 = w - 3.0 * 46.0;
    for (i, (ic, kind)) in controls.into_iter().enumerate() {
        let r = Rect::new(cx0 + i as f32 * 46.0, 0.0, 46.0, BAR_H);
        let resp = ui.interact(id("winctl", kind), r);
        if resp.hovered {
            ui.p.fill_rect(r, if kind == 2 { CLOSE_HOVER } else { RAISED });
        }
        ui.icon(r, ic, if resp.hovered { TEXT } else { TEXT_3 }, false);
        if resp.clicked {
            out.push(match kind {
                0 => Action::Minimize,
                1 => Action::ToggleMaximize,
                _ => Action::Quit,
            });
        }
    }
    if st.route == Route::Onboarding {
        return;
    }

    // settings, refresh, sync status
    let gear = Rect::new(cx0 - 32.0, 8.0, 32.0, 32.0);
    let g = ui.icon_button(id("gear", 0), gear, Icon::Gear, false, true);
    ui.tooltip(&g, "Settings");
    if g.clicked {
        out.push(Action::OpenSheet(Sheet::AppSettings));
    }
    let refresh = Rect::new(gear.x - 8.0 - 32.0, 8.0, 32.0, 32.0);
    let rr = ui.interact(id("refresh", 0), refresh);
    if rr.hovered {
        ui.set_cursor(Cursor::Pointer);
        ui.p.fill_rounded_rect(refresh, 4.0, RAISED);
    }
    let ic = if rr.hovered { TEXT } else { TEXT_3 };
    ui.icon(refresh, Icon::Refresh, if st.status.syncing { ic.fade(0.5) } else { ic }, false);
    let (sync, sync_c) = sync_text(st);
    ui.tooltip(&rr, &sync);
    if rr.clicked {
        out.push(Action::SyncNow);
    }
    let mut left = refresh.x;
    if w >= 1100.0 {
        let sw = ui.measure(&sync, &HINT.s);
        ui.text(Rect::new(refresh.x - 12.0 - sw, 0.0, sw, BAR_H), &sync, &HINT.s, sync_c, Align::Right);
        left = refresh.x - 12.0 - sw;
    }

    // filter field (a search button below 1000 px, expanding while it has focus or text)
    let fid = filter_id();
    let collapsed = w < 1000.0 && st.filter.text().is_empty() && !ui.is_focused(fid);
    let fw = if collapsed { 32.0 } else { 220.0 };
    let fr = Rect::new(left - 16.0 - fw, 8.0, fw, 32.0);
    if collapsed {
        if ui.icon_button(id("filter-btn", 0), fr, Icon::Search, false, true).clicked {
            ui.set_focus(Some(fid));
        }
    } else {
        let style = FieldStyle {
            text: UI.s,
            color: TEXT,
            placeholder: TEXT_3,
            selection: Color::rgba(0x8DA2F5, 0x60),
            caret: TEXT,
            bg: SUNKEN,
            border: if ui.hovered(fid) { LINE_HOVER } else { LINE_FIELD },
            border_focus: AC,
            radius: 4.0,
            pad: 34.0,
        };
        match ui.text_field(fid, fr, &mut st.filter, &style) {
            FieldAction::Escape => st.filter.clear(),
            FieldAction::Changed => st.home.scroll.offset = 0.0,
            _ => {}
        }
        ui.icon(Rect::new(fr.x + 10.0, fr.y, 16.0, 32.0), Icon::Search, TEXT_3, false);
        if st.filter.text().is_empty() && !ui.is_focused(fid) {
            ui.text(Rect::new(fr.right() - 28.0, fr.y, 16.0, 32.0), "/", &HINT.s, TEXT_3, Align::Right);
        }
    }

    nav::ui(ui, st, out, 16.0 + ww + 24.0, fr.x - 16.0);
}
