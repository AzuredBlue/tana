//! The navigation items of the top bar: Home and one per library, as
//! M3 navigation items (32 high, round, 4 apart) over a gliding `secondary-container` active
//! indicator, and a "More" menu for the items that do not fit.

use tana_kit::ui::id;
use tana_kit::{Icon, MenuItem, MenuResult, Rect, Ui};

use crate::action::Action;
use crate::state::{AppState, Route};
use crate::theme::*;

const ITEM_H: f32 = 32.0;
const ITEM_GAP: f32 = 4.0;

/// Draws the items between `x0` and `x1` (the filter's left edge).
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, x0: f32, x1: f32) -> Option<MoreMenu> {
    let mut tabs: Vec<(String, Route)> = vec![("Home".into(), Route::Home)];
    tabs.extend(st.libs.iter().filter(|l| !l.hidden).map(|l| (l.name.clone(), Route::Library(l.name.clone()))));
    let widths: Vec<f32> = tabs.iter().map(|(n, _)| ui.nav_item_width(n)).collect();
    let more_w = ui.nav_item_width("More") + 24.0;
    let total: f32 = widths.iter().sum::<f32>() + ITEM_GAP * (widths.len() as f32 - 1.0);
    let fit = if total <= x1 - x0 {
        tabs.len()
    } else {
        let mut used = more_w;
        let mut n = 0;
        while n < tabs.len() && x0 + used + widths[n] + ITEM_GAP <= x1 {
            used += widths[n] + ITEM_GAP;
            n += 1;
        }
        n.max(1)
    };
    let current = st.current_tab();
    let y = (BAR_H - ITEM_H) / 2.0;
    let mut rects = Vec::new();
    let mut x = x0;
    for w in widths.iter().take(fit) {
        rects.push(Rect::new(x, y, *w, ITEM_H));
        x += w + ITEM_GAP;
    }
    let more_rect = Rect::new(x, y, more_w, ITEM_H);
    let in_more = tabs[fit..].iter().any(|(_, rt)| *rt == current);
    // the indicator glides to the current item with a spatial spring
    let cur = tabs.iter().take(fit).position(|(_, rt)| *rt == current).map(|i| rects[i]).or(in_more.then_some(more_rect));
    if let Some(cell) = cur {
        ui.nav_indicator(0x4E41_5649, cell);
    }
    for (i, (name, route)) in tabs.iter().enumerate().take(fit) {
        if ui.nav_item(id("tab", i as u32), rects[i], name, *route == current).clicked {
            out.push(Action::Nav(route.clone()));
        }
    }
    if fit < tabs.len() {
        let r = more_rect;
        let head = Rect::new(r.x, r.y, r.w - 8.0, r.h);
        if ui.nav_item(id("tab-more", 0), r, "More", in_more).clicked {
            st.nav_more = !st.nav_more;
        }
        let ink = if in_more { on_secondary_container() } else { on_surface_variant() };
        ui.icon_sized(Rect::new(head.right() - 12.0, r.y, 20.0, r.h), Icon::ChevronDown, 20.0, ink, false);
        if st.nav_more {
            return Some(MoreMenu { anchor: Rect::new(r.x, 0.0, r.w, BAR_H), tabs: tabs[fit..].to_vec(), current });
        }
    }
    None
}

/// The open "More" menu, drawn after the rest of the bar so it traps the keyboard focus last.
pub struct MoreMenu {
    anchor: Rect,
    tabs: Vec<(String, Route)>,
    current: Route,
}

pub fn more_menu(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, m: MoreMenu) {
    let items: Vec<MenuItem> = m.tabs.iter().map(|(n, rt)| MenuItem::new(n).selected(*rt == m.current)).collect();
    match ui.menu_aligned("nav-more", m.anchor, 224.0, &items, true) {
        MenuResult::Open => {}
        MenuResult::Dismissed => st.nav_more = false,
        MenuResult::Chosen(i) => {
            st.nav_more = false;
            out.push(Action::Nav(m.tabs[i].1.clone()));
        }
    }
}
