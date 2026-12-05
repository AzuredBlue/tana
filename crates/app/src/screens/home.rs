//! Home: horizontal rows under the bar, or the filter's results grid.

use std::collections::HashMap;

use tana_kit::ui::id;
use tana_kit::{Align, Button, ButtonStyle, Cursor, HScroll, Rect, Scroll, Ui};

use super::card;
use crate::action::Action;
use crate::state::{AppState, Route};
use crate::theme::*;

#[derive(Default)]
pub struct State {
    pub scroll: Scroll,
    /// Row scroll positions by row key; kept while the app runs.
    pub rows: HashMap<u32, HScroll>,
}

const STEP: f32 = CARD_W + CARD_GAP;

pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let view = st.content;
    let shelf = st.shelf.clone();
    let filter = st.filter.text().trim().to_string();
    if shelf.shows.is_empty() {
        let msg = if shelf.provisional || st.status.syncing { "Looking through your folders\u{2026}" } else { "Nothing here yet." };
        ui.text(view, msg, &BODY.s, TEXT_2, Align::Center);
        return;
    }
    let rows = std::mem::take(&mut st.rows);
    let mut scroll = std::mem::take(&mut st.home.scroll);
    let mut hs = std::mem::take(&mut st.home.rows);
    let page = ((view.w - 2.0 * GUTTER) / STEP).floor().max(1.0) * STEP;
    let cols = (view.w / STEP).ceil() as usize + 2;
    let rows_in_view = (view.h / (CARD_TOTAL_H + 44.0)).ceil() as usize + 1;
    card::set_budget(st, cols * rows_in_view);

    ui.vscroll(id("home-scroll", 0), view, &mut scroll, |ui, y0| {
        let w = view.w;
        let mut y = y0 + 24.0;
        if !filter.is_empty() {
            let hits: Vec<usize> = (0..shelf.shows.len()).filter(|&i| AppState::matches_filter(&shelf.shows[i], &filter)).collect();
            let b = ui.tx.baseline_in(y, PAGE_TITLE.lh, &PAGE_TITLE.s);
            let tw = ui.tx.draw_ellipsis(ui.p, &format!("Results for \u{201c}{filter}\u{201d}"), GUTTER, b, w - 160.0, &PAGE_TITLE.s, TEXT);
            let count = if hits.len() == shelf.shows.len() { hits.len().to_string() } else { format!("{} of {}", hits.len(), shelf.shows.len()) };
            ui.tx.draw(ui.p, &count, GUTTER + tw + 12.0, b, &ROW_COUNT.s, TEXT_3);
            y += PAGE_TITLE.lh + 20.0;
            if hits.is_empty() {
                let msg = Rect::new(0.0, y + 80.0, w, 24.0);
                ui.text(msg, &format!("No shows match \u{201c}{filter}\u{201d}."), &BODY.s, TEXT_2, Align::Center);
                let btn = Button::new(id("clear-filter", 0), "Clear filter").style(ButtonStyle::Primary).pad(16.0);
                let bw = btn.width(ui);
                if btn.show(ui, Rect::new((w - bw) / 2.0, y + 124.0, bw, 32.0)).clicked {
                    st.filter.clear();
                }
                return y + 200.0 - y0;
            }
            return y + card::grid(ui, st, out, &shelf, &hits, 0, (y, w)) + 32.0 - y0;
        }

        if !rows.iter().any(|r| r.key == 1 || r.key == 2) {
            ui.text(Rect::new(GUTTER, y, w - 64.0, 24.0), "You're all caught up.", &BODY.s, TEXT_2, Align::Left);
            y += 24.0 + 32.0;
        }
        for (ri, row) in rows.iter().enumerate() {
            let n = row.shows.len();
            let content_w = 2.0 * GUTTER + n as f32 * STEP - CARD_GAP;
            let overflow = content_w > w + 0.5;
            let s = hs.entry(row.key).or_default();
            s.content = content_w;
            s.view = w;

            // header: heading and count share a baseline; See all and the arrows sit at the right
            let b = ui.tx.baseline_in(y, ROW_HEADING.lh, &ROW_HEADING.s);
            let tw = ui.tx.draw_ellipsis(ui.p, &row.title, GUTTER, b, w - 2.0 * GUTTER - 220.0, &ROW_HEADING.s, TEXT);
            ui.tx.draw(ui.p, &n.to_string(), GUTTER + tw + 8.0, b, &ROW_COUNT.s, TEXT_3);
            let mut right = w - GUTTER;
            if overflow {
                ui.arrows(row.key, right, y, s, page);
                right -= 60.0 + 16.0;
            }
            if let Some(lib) = &row.see_all {
                let sw = ui.measure("See all", &UI_MED.s);
                let r = Rect::new(right - sw, y, sw, 28.0);
                let resp = ui.interact(id("see-all", row.key), r);
                ui.text(r, "See all", &UI_MED.s, AC_SOFT, Align::Left);
                if resp.hovered {
                    ui.set_cursor(Cursor::Pointer);
                    let ub = ui.tx.baseline_in(r.y, r.h, &UI_MED.s) + 2.0;
                    ui.p.hline(r.x, r.right(), ub, AC_SOFT);
                }
                if resp.clicked {
                    out.push(Action::Nav(Route::Library(lib.clone())));
                }
            }
            y += 28.0 + 12.0;

            let cards_y = y;
            ui.hscroll(id("row-scroll", row.key), Rect::new(0.0, cards_y, w, CARD_TOTAL_H), s, content_w, |ui, origin| {
                for (i, &idx) in row.shows.iter().enumerate() {
                    let x = origin.x + GUTTER + i as f32 * STEP;
                    if card::near(ui, Rect::new(x, cards_y, CARD_W, CARD_TOTAL_H), STEP, 0.0) {
                        card::card(ui, st, out, &shelf, idx, ri as u32, (x, cards_y));
                    }
                }
            });
            y += CARD_TOTAL_H + 32.0;
        }
        y - y0
    });

    st.rows = rows;
    st.home.scroll = scroll;
    st.home.rows = hs;
}
