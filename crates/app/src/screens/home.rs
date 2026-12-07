//! Home: horizontal rows under the bar, or the filter's results grid.

use std::collections::HashMap;

use tana_kit::ui::id;
use tana_kit::{Align, Button, ButtonSize, ButtonVariant, HScroll, Rect, Scroll, Ui};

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

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let view = st.content;
    let shelf = st.shelf.clone();
    let filter = st.filter.text().trim().to_string();
    if shelf.shows.is_empty() {
        if shelf.provisional || st.status.syncing {
            card::skeleton_rows(ui, view, 2);
        } else {
            ui.text(view, "Nothing here yet.", &BODY.s, on_surface_variant(), Align::Center);
        }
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
            let tw = ui.tx.draw_ellipsis(ui.p, &format!("Results for \u{201c}{filter}\u{201d}"), GUTTER, b, w - 160.0, &PAGE_TITLE.s, on_surface());
            let count = if hits.len() == shelf.shows.len() { hits.len().to_string() } else { format!("{} of {}", hits.len(), shelf.shows.len()) };
            ui.tx.draw(ui.p, &count, GUTTER + tw + 12.0, b, &ROW_COUNT.s, on_surface_variant());
            y += PAGE_TITLE.lh + 20.0;
            if hits.is_empty() {
                let msg = Rect::new(0.0, y + 80.0, w, 24.0);
                ui.text(msg, &format!("No shows match \u{201c}{filter}\u{201d}."), &BODY.s, on_surface_variant(), Align::Center);
                let btn = Button::new(id("clear-filter", 0), "Clear filter").variant(ButtonVariant::Filled).size(ButtonSize::S);
                let bw = btn.width(ui);
                if btn.show(ui, Rect::new((w - bw) / 2.0, y + 124.0, bw, 40.0)).clicked {
                    st.filter.clear();
                }
                return y + 200.0 - y0;
            }
            return y + card::grid(ui, st, out, &shelf, &hits, 0, (y, w)) + 32.0 - y0;
        }

        if !rows.iter().any(|r| r.key == 1 || r.key == 2) {
            ui.text(Rect::new(GUTTER, y, w - 64.0, 24.0), "You're all caught up.", &BODY.s, on_surface_variant(), Align::Left);
            y += 24.0 + 32.0;
        }
        let mut row_ys: Vec<f32> = Vec::new();
        for (ri, row) in rows.iter().enumerate() {
            let n = row.shows.len();
            let content_w = 2.0 * GUTTER + n as f32 * STEP - CARD_GAP;
            let overflow = content_w > w + 0.5;
            let s = hs.entry(row.key).or_default();
            s.content = content_w;
            s.view = w;

            // header: heading and count share a baseline; See all and the arrows sit at the right
            let b = ui.tx.baseline_in(y, 40.0, &ROW_HEADING.s);
            let tw = ui.tx.draw_ellipsis(ui.p, &row.title, GUTTER, b, w - 2.0 * GUTTER - 260.0, &ROW_HEADING.s, primary());
            ui.tx.draw(ui.p, &n.to_string(), GUTTER + tw + 10.0, b, &ROW_COUNT.s, on_surface_variant());
            let mut right = w - GUTTER;
            if overflow {
                ui.arrows(row.key, right, y + 4.0, s, page);
                right -= 72.0 + 8.0;
            }
            if let Some(lib) = &row.see_all {
                let btn = Button::new(id("see-all", row.key), "See all").variant(ButtonVariant::Text).size(ButtonSize::XS);
                let bw = btn.width(ui);
                if btn.show(ui, Rect::new(right - bw, y + 4.0, bw, 32.0)).clicked {
                    out.push(Action::Nav(Route::Library(lib.clone())));
                }
            }
            y += 40.0 + 8.0;

            let cards_y = y;
            row_ys.push(cards_y);
            // a little taller than the cards, so the focus ring is not cut off
            ui.hscroll(id("row-scroll", row.key), Rect::new(0.0, cards_y - 8.0, w, CARD_TOTAL_H + 16.0), s, content_w, |ui, origin| {
                for (i, &idx) in row.shows.iter().enumerate() {
                    let x = origin.x + GUTTER + i as f32 * STEP;
                    if card::near(ui, Rect::new(x, cards_y, CARD_W, CARD_TOTAL_H), STEP, 0.0) {
                        card::card(ui, st, out, &shelf, idx, ri as u32, (x, cards_y));
                    }
                }
            });
            y += CARD_TOTAL_H + 32.0;
        }
        // arrows move the focus between the cards of the rows
        let focused = rows.iter().enumerate().find_map(|(ri, row)| row.shows.iter().position(|&idx| ui.is_focused(card::card_id(ri as u32, idx))).map(|pos| (ri, pos)));
        if let Some(at) = focused {
            let lens: Vec<usize> = rows.iter().map(|r| r.shows.len()).collect();
            if let Some((tr, tpos)) = card::arrow_move(ui, at, &lens) {
                ui.focus_by_key(card::card_id(tr as u32, rows[tr].shows[tpos]));
                // the target row scrolls so the card is inside the gutters
                let s = hs.entry(rows[tr].key).or_default();
                let left = GUTTER + tpos as f32 * STEP;
                if left < s.target + GUTTER {
                    s.to(left - GUTTER);
                } else if left + CARD_W > s.target + w - GUTTER {
                    s.to(left + CARD_W + GUTTER - w);
                }
                ui.scroll_into_view(Rect::new(0.0, row_ys[tr] - 16.0, w, CARD_TOTAL_H + 32.0));
            }
        }
        y - y0
    });

    st.rows = rows;
    st.home.scroll = scroll;
    st.home.rows = hs;
}
