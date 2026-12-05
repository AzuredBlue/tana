//! The menu flyout shared by the card's gear and the episode list's "more" button: a surface with
//! a soft edge, rows with a 16 px leading icon and thin dividers.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, BoxShadow, Div, ElementId, InteractiveElement,
    IntoElement, ParentElement, SharedString, Stateful, StatefulInteractiveElement, Styled, Window,
    div, point, px, svg,
};

use crate::theme;

/// A menu fades in over this long.
const FADE: Duration = Duration::from_millis(120);

/// One row: the icon, then the label. `on_click` runs after the click is kept from reaching
/// whatever is under the menu.
pub fn menu_item(
    id: impl Into<ElementId>,
    icon: &'static str,
    label: impl Into<SharedString>,
    on_click: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    div()
        .id(id)
        .h(px(34.))
        .px(px(10.))
        .flex()
        .items_center()
        .gap(px(10.))
        .rounded(px(4.))
        .text_size(theme::TEXT_BODY)
        .text_color(theme::washi())
        .cursor_pointer()
        .hover(|s| s.bg(theme::kon_raised2()))
        .child(svg().path(icon).size(px(16.)).flex_none().text_color(theme::nezumi_light()))
        .child(div().min_w_0().truncate().child(label.into()))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_click(window, cx);
        })
        .into_any_element()
}

/// A hairline between groups of rows.
pub fn menu_divider() -> AnyElement {
    div().h(px(1.)).mx(px(6.)).my(px(4.)).bg(theme::line_soft()).into_any_element()
}

/// The surface around `rows`. A click outside it calls `on_close`; a click on it never reaches
/// what is below.
pub fn flyout(
    id: &'static str,
    width: f32,
    rows: Vec<AnyElement>,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> AnyElement {
    let on_close = Rc::new(on_close);
    let menu: Stateful<Div> = div()
        .id(id)
        .occlude()
        .w(px(width))
        .p(px(4.))
        .flex()
        .flex_col()
        .rounded(px(8.))
        .bg(theme::kon())
        .border_1()
        .border_color(theme::line_soft())
        .shadow(vec![BoxShadow {
            color: gpui::black().opacity(0.5),
            offset: point(px(0.), px(12.)),
            blur_radius: px(28.),
            spread_radius: px(0.),
        }])
        .on_mouse_down_out(move |_, window, cx| on_close(window, cx))
        // A click on the menu's padding must not reach the card and open the show page.
        .on_click(|_, _, cx| cx.stop_propagation())
        .children(rows);
    menu.with_animation(id, Animation::new(FADE), |el, delta| el.opacity(delta)).into_any_element()
}
