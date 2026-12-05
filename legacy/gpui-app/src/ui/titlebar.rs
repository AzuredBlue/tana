//! The window's own title bar on Linux: the compositor is asked not to draw one
//! (client-side decorations), and tana's top bar carries the drag area and the window controls.
//! When the compositor insists on drawing its own (`Decorations::Server`) every function here
//! does nothing and the normal bar is shown. Other platforms always take that path.

use gpui::{
    AnyElement, CursorStyle, Decorations, Div, InteractiveElement, IntoElement, MouseButton,
    ParentElement, ResizeEdge, Stateful, StatefulInteractiveElement, Styled, Window, div, px, svg,
};

use crate::assets::{ICON_CLOSE, ICON_WIN_MAXIMIZE, ICON_WIN_MINIMIZE, ICON_WIN_RESTORE};
use crate::theme;
use crate::ui::widgets::tip;

/// Whether tana draws the title bar itself.
pub fn is_client(window: &Window) -> bool {
    matches!(window.window_decorations(), Decorations::Client { .. })
}

/// The empty stretch of a bar that moves the window: press and drag, double click to maximise,
/// right click for the window menu.
pub fn drag_area(window: &Window) -> Stateful<Div> {
    let area = div().id("drag-area").flex_1().h_full().min_w_0();
    if !is_client(window) {
        return area;
    }
    area.on_mouse_down(MouseButton::Left, |event, window, _| {
        if event.click_count == 2 {
            window.zoom_window();
        } else {
            window.start_window_move();
        }
    })
    .on_mouse_down(MouseButton::Right, |event, window, _| {
        window.show_window_menu(event.position);
    })
}

fn control(
    id: &'static str,
    icon: &'static str,
    label: &'static str,
    close: bool,
) -> Stateful<Div> {
    let group = format!("win-{id}");
    let hover = if close { theme::beni() } else { theme::washi() };
    div()
        .id(id)
        .group(group.clone())
        .size(px(32.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_CONTROL)
        .cursor_pointer()
        .hover(|s| s.bg(theme::kon_raised2()))
        .tooltip(tip(label))
        .child(
            svg()
                .path(icon)
                .size(px(16.))
                .flex_none()
                .text_color(theme::nezumi())
                .group_hover(group, move |s| s.text_color(hover)),
        )
}

/// Minimise, maximise or restore, and close, at the right of a bar. `None` with server-side
/// decorations.
pub fn controls(window: &Window, over_art: bool) -> Option<Div> {
    if !is_client(window) {
        return None;
    }
    let available = window.window_controls();
    let maximized = window.is_maximized();
    let mut row = div().flex().flex_none().items_center().gap(px(2.)).ml(px(8.));
    if over_art {
        // On the show page's banner: the same translucent backing as the other buttons there.
        row = row.rounded(theme::RADIUS_CONTROL).bg(theme::ai().opacity(0.72));
    }
    if available.minimize {
        row = row.child(
            control("minimize", ICON_WIN_MINIMIZE, "Minimise", false)
                .on_click(|_, window, _| window.minimize_window()),
        );
    }
    if available.maximize {
        let (icon, label) =
            if maximized { (ICON_WIN_RESTORE, "Restore") } else { (ICON_WIN_MAXIMIZE, "Maximise") };
        row = row.child(
            control("maximize", icon, label, false).on_click(|_, window, _| window.zoom_window()),
        );
    }
    Some(row.child(
        control("close", ICON_CLOSE, "Close", true).on_click(|_, window, _| window.remove_window()),
    ))
}

/// Right padding of a bar: the controls sit near the window's corner, the content's gutter
/// otherwise.
pub fn bar_right_padding(window: &Window) -> gpui::Pixels {
    if is_client(window) { px(12.) } else { theme::GUTTER }
}

const EDGE: f32 = 5.0;
const CORNER: f32 = 10.0;

/// A one pixel edge line and the invisible resize handles around the window. Empty while the
/// window is maximised or tiled on that side, and with server-side decorations. Add these as the
/// last children of the root element.
pub fn frame(window: &Window) -> Vec<AnyElement> {
    let Decorations::Client { tiling } = window.window_decorations() else {
        return Vec::new();
    };
    if window.is_maximized() || window.is_fullscreen() {
        return Vec::new();
    }
    let mut parts: Vec<AnyElement> = Vec::new();
    parts.push(
        div()
            .absolute()
            .inset_0()
            .border_1()
            .border_color(theme::line())
            .into_any_element(),
    );
    let handle = |id: &'static str, edge: ResizeEdge, cursor: CursorStyle| {
        div()
            .id(id)
            .absolute()
            .cursor(cursor)
            .on_mouse_down(MouseButton::Left, move |_, window, cx| {
                cx.stop_propagation();
                window.start_window_resize(edge);
            })
    };
    let (e, c) = (px(EDGE), px(CORNER));
    if !tiling.top {
        parts.push(
            handle("resize-top", ResizeEdge::Top, CursorStyle::ResizeUpDown)
                .top_0()
                .left(c)
                .right(c)
                .h(e)
                .into_any_element(),
        );
    }
    if !tiling.bottom {
        parts.push(
            handle("resize-bottom", ResizeEdge::Bottom, CursorStyle::ResizeUpDown)
                .bottom_0()
                .left(c)
                .right(c)
                .h(e)
                .into_any_element(),
        );
    }
    if !tiling.left {
        parts.push(
            handle("resize-left", ResizeEdge::Left, CursorStyle::ResizeLeftRight)
                .left_0()
                .top(c)
                .bottom(c)
                .w(e)
                .into_any_element(),
        );
    }
    if !tiling.right {
        parts.push(
            handle("resize-right", ResizeEdge::Right, CursorStyle::ResizeLeftRight)
                .right_0()
                .top(c)
                .bottom(c)
                .w(e)
                .into_any_element(),
        );
    }
    let corners: [(&'static str, ResizeEdge, CursorStyle, bool, bool, bool, bool); 4] = [
        ("resize-tl", ResizeEdge::TopLeft, CursorStyle::ResizeUpLeftDownRight, true, true, tiling.top, tiling.left),
        ("resize-tr", ResizeEdge::TopRight, CursorStyle::ResizeUpRightDownLeft, true, false, tiling.top, tiling.right),
        ("resize-bl", ResizeEdge::BottomLeft, CursorStyle::ResizeUpRightDownLeft, false, true, tiling.bottom, tiling.left),
        ("resize-br", ResizeEdge::BottomRight, CursorStyle::ResizeUpLeftDownRight, false, false, tiling.bottom, tiling.right),
    ];
    for (id, edge, cursor, top, left, tiled_v, tiled_h) in corners {
        if tiled_v || tiled_h {
            continue;
        }
        let mut corner = handle(id, edge, cursor).size(c);
        corner = if top { corner.top_0() } else { corner.bottom_0() };
        corner = if left { corner.left_0() } else { corner.right_0() };
        parts.push(corner.into_any_element());
    }
    parts
}
