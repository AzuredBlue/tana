//! The tabs of the top bar: Home and one per library, with a "More"
//! menu for the tabs that do not fit.

use tana_kit::ui::id;
use tana_kit::{Align, Color, Cursor, Icon, MenuItem, MenuResult, Motion, Rect, Ui};

use crate::action::Action;
use crate::state::{AppState, Route};
use crate::theme::*;

/// Draws the tabs between `x0` and `x1` (the filter's left edge).
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, x0: f32, x1: f32) {
    let mut tabs: Vec<(String, Route)> = vec![("Home".into(), Route::Home)];
    tabs.extend(st.libs.iter().map(|l| (l.name.clone(), Route::Library(l.name.clone()))));
    let widths: Vec<f32> = tabs.iter().map(|(n, _)| ui.measure(n, &NAV_TAB.s) + 24.0).collect();
    let more_w = ui.measure("More", &NAV_TAB.s) + 24.0 + 20.0;
    let total: f32 = widths.iter().map(|w| w + 4.0).sum::<f32>() - 4.0;
    let fit = if total <= x1 - x0 {
        tabs.len()
    } else {
        let mut used = more_w;
        let mut n = 0;
        while n < tabs.len() && x0 + used + widths[n] + 4.0 <= x1 {
            used += widths[n] + 4.0;
            n += 1;
        }
        n.max(1)
    };
    let current = st.current_tab();
    // positions first: the selected indicator glides to the current tab with a spatial spring
    let mut rects = Vec::new();
    let mut x = x0;
    for w in widths.iter().take(fit) {
        rects.push(Rect::new(x, 8.0, *w, 32.0));
        x += w + 4.0;
    }
    let more_rect = Rect::new(x, 8.0, more_w, 32.0);
    let in_more = tabs[fit..].iter().any(|(_, rt)| *rt == current);
    let cur = tabs.iter().take(fit).position(|(_, rt)| *rt == current).map(|i| rects[i]).or(in_more.then_some(more_rect));
    if let Some(c) = cur {
        let m = Motion::SPATIAL_DEFAULT;
        let ix = ui.animate(id("nav-ind-x", 0), c.x, m);
        let iw = ui.animate(id("nav-ind-w", 0), c.w, m);
        ui.p.fill_rounded_rect(Rect::new(ix, c.y, iw.max(0.0), c.h), SHAPE_BUTTON, TONAL);
    }
    for (i, (name, route)) in tabs.iter().enumerate().take(fit) {
        tab(ui, rects[i], name, *route == current, id("tab", i as u32), || out.push(Action::Nav(route.clone())));
    }
    if fit < tabs.len() {
        let r = more_rect;
        let mut toggle = false;
        tab(ui, r, "More", in_more, id("tab-more", 0), || toggle = true);
        ui.icon(Rect::new(r.right() - 24.0, r.y, 16.0, 32.0), Icon::ChevronDown, if in_more { AC_SOFT } else { TEXT_3 }, false);
        if toggle {
            st.nav_more = !st.nav_more;
        }
        if st.nav_more {
            let items: Vec<MenuItem> = tabs[fit..].iter().map(|(n, _)| MenuItem { label: n, icon: None, enabled: true }).collect();
            match ui.menu("nav-more", r, 200.0, &items) {
                MenuResult::Open => {}
                MenuResult::Dismissed => st.nav_more = false,
                MenuResult::Chosen(i) => {
                    st.nav_more = false;
                    out.push(Action::Nav(tabs[fit + i].1.clone()));
                }
            }
        }
    }
}

fn tab(ui: &mut Ui, r: Rect, label: &str, current: bool, id: u32, on_click: impl FnOnce()) {
    let resp = ui.interact(id, r);
    if resp.hovered {
        ui.set_cursor(Cursor::Pointer);
    }
    // the selected container is drawn by the caller (it moves); hover is a state layer
    let t = ui.state_layer(&resp, r, SHAPE_BUTTON, if current { AC_SOFT } else { TEXT });
    let fg: Color = if current { AC_SOFT } else { TEXT_3.lerp(TEXT, t.min(1.0)) };
    ui.text(Rect::new(r.x + 12.0, r.y, r.w - 24.0, r.h), label, &NAV_TAB.s, fg, Align::Left);
    if resp.clicked {
        on_click();
    }
}
