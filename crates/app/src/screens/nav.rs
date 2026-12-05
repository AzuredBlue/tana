//! The tabs of the top bar: Home and one per library, as M3 primary
//! tabs with a sliding indicator, and a "More" menu for the tabs that do not fit.

use tana_kit::ui::id;
use tana_kit::{Icon, MenuItem, MenuResult, Rect, Tab, TabKind, Ui};

use crate::action::Action;
use crate::state::{AppState, Route};
use crate::theme::*;

/// Draws the tabs between `x0` and `x1` (the filter's left edge).
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, x0: f32, x1: f32) -> Option<MoreMenu> {
    let mut tabs: Vec<(String, Route)> = vec![("Home".into(), Route::Home)];
    tabs.extend(st.libs.iter().filter(|l| !l.hidden).map(|l| (l.name.clone(), Route::Library(l.name.clone()))));
    let label_w: Vec<f32> = tabs.iter().map(|(n, _)| ui.measure(n, &NAV_TAB.s)).collect();
    let widths: Vec<f32> = label_w.iter().map(|w| w + 32.0).collect();
    let more_lw = ui.measure("More", &NAV_TAB.s);
    let more_w = more_lw + 32.0 + 24.0;
    let total: f32 = widths.iter().sum();
    let fit = if total <= x1 - x0 {
        tabs.len()
    } else {
        let mut used = more_w;
        let mut n = 0;
        while n < tabs.len() && x0 + used + widths[n] <= x1 {
            used += widths[n];
            n += 1;
        }
        n.max(1)
    };
    let current = st.current_tab();
    let mut rects = Vec::new();
    let mut x = x0;
    for w in widths.iter().take(fit) {
        rects.push(Rect::new(x, 0.0, *w, BAR_H));
        x += w;
    }
    let more_rect = Rect::new(x, 0.0, more_w, BAR_H);
    let more_head = Rect::new(more_rect.x, more_rect.y, more_rect.w - 12.0, more_rect.h);
    let in_more = tabs[fit..].iter().any(|(_, rt)| *rt == current);
    // the indicator glides to the current tab with a spatial spring
    let cur = tabs.iter().take(fit).position(|(_, rt)| *rt == current).map(|i| (rects[i], label_w[i])).or(in_more.then_some((more_head, more_lw)));
    for (i, (name, route)) in tabs.iter().enumerate().take(fit) {
        if ui.tab_cell(id("tab", i as u32), rects[i], &Tab::new(name), *route == current, TabKind::Primary).clicked {
            out.push(Action::Nav(route.clone()));
        }
    }
    if let Some((cell, lw)) = cur {
        ui.tab_indicator(0x4E41_5649, cell, lw, TabKind::Primary);
    }
    if fit < tabs.len() {
        let r = more_rect;
        if ui.tab_cell(id("tab-more", 0), more_head, &Tab::new("More"), in_more, TabKind::Primary).clicked {
            st.nav_more = !st.nav_more;
        }
        let ink = if in_more { PRIMARY } else { ON_SURFACE_VARIANT };
        ui.icon_sized(Rect::new(r.right() - 36.0, r.y, 24.0, r.h), Icon::ChevronDown, 20.0, ink, false);
        if st.nav_more {
            return Some(MoreMenu { anchor: r, tabs: tabs[fit..].to_vec(), current });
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
    match ui.menu("nav-more", m.anchor, 220.0, &items) {
        MenuResult::Open => {}
        MenuResult::Dismissed => st.nav_more = false,
        MenuResult::Chosen(i) => {
            st.nav_more = false;
            out.push(Action::Nav(m.tabs[i].1.clone()));
        }
    }
}
