//! Small shared widgets: buttons, tabs, the right-hand sheet and the toast area.
//!
//! Buttons return a `Stateful<Div>`: chain `.on_click(...)` on the result. No pills, no
//! gradients, sentence case.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, App, Div, ElementId, InteractiveElement, IntoElement, MouseButton,
    ParentElement, ScrollHandle, SharedString, StatefulInteractiveElement, Stateful, Styled,
    Window, actions, div, ease_out_quint, px, svg,
};

use crate::assets::{ICON_CLOSE, ICON_MINUS, ICON_PLUS};
use crate::theme;

actions!(tana, [Dismiss, FocusFilter]);

fn button_base(
    id: impl Into<ElementId>,
    label: SharedString,
    icon: Option<&'static str>,
    icon_color: gpui::Hsla,
) -> Stateful<Div> {
    let mut b = div()
        .id(id)
        .h(px(32.))
        .px(px(14.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .gap(px(6.))
        .rounded(theme::RADIUS_CONTROL)
        .text_size(theme::TEXT_BODY)
        .font_weight(gpui::FontWeight::MEDIUM)
        .whitespace_nowrap()
        .cursor_pointer();
    if let Some(icon) = icon {
        b = b.child(svg().path(icon).size(px(14.)).flex_none().text_color(icon_color));
    }
    b.child(label)
}

/// Wisteria fill, `ink` text. The one call to action on a surface.
pub fn button_primary(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<&'static str>,
) -> Stateful<Div> {
    button_base(id, label.into(), icon, theme::ink())
        .bg(theme::fuji())
        .text_color(theme::ink())
        .hover(|s| s.bg(theme::fuji_soft()))
}

/// `kon_raised` ground, `washi` text.
pub fn button_secondary(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    icon: Option<&'static str>,
) -> Stateful<Div> {
    button_base(id, label.into(), icon, theme::washi())
        .bg(theme::kon_raised())
        .text_color(theme::washi())
        .hover(|s| s.bg(theme::kon_raised2()))
}

/// A 32 px square, icon only. Transparent at rest, `kon_raised` on hover.
pub fn icon_button(id: impl Into<ElementId>, icon: &'static str) -> Stateful<Div> {
    div()
        .id(id)
        .size(px(32.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded(theme::RADIUS_CONTROL)
        .cursor_pointer()
        .hover(|s| s.bg(theme::kon_raised()))
        .child(svg().path(icon).size(px(18.)).flex_none().text_color(theme::nezumi_light()))
}

pub struct TabItem {
    pub label: SharedString,
    pub count: usize,
}

/// Tabs as kisetsu's navigation: the current one sits on the `tonal` ground with the accent's
/// soft tone for its label, the others are `nezumi` and lift to `kon_raised` on hover. The count
/// is plain text.
pub fn tabs(
    items: Vec<TabItem>,
    current: usize,
    on_select: impl Fn(usize, &mut Window, &mut App) + 'static,
) -> Div {
    let on_select = Rc::new(on_select);
    div().flex().gap(px(4.)).children(items.into_iter().enumerate().map(|(ix, item)| {
        let on_select = on_select.clone();
        let is_current = ix == current;
        let tab = div()
            .id(("tab", ix))
            .h(px(32.))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(8.))
            .rounded(theme::RADIUS_CONTROL)
            .cursor_pointer()
            .text_size(theme::TEXT_BODY)
            .font_weight(gpui::FontWeight::MEDIUM)
            .child(item.label)
            .child(
                div()
                    .text_size(theme::TEXT_SECONDARY)
                    .font(theme::tabular(gpui::FontWeight::NORMAL))
                    .child(item.count.to_string()),
            )
            .on_click(move |_, window, cx| on_select(ix, window, cx));
        if is_current {
            tab.bg(theme::tonal()).text_color(theme::fuji_soft())
        } else {
            tab.text_color(theme::nezumi()).hover(|s| s.bg(theme::kon_raised()).text_color(theme::washi()))
        }
    }))
}

/// A 440 px sheet on the right edge over a scrim. Place it last in the root element. Clicking the
/// scrim or the close button calls `on_close`; Esc is the `Dismiss` action, handled by the root.
pub fn sheet(
    title: impl Into<SharedString>,
    body: impl IntoElement,
    scroll: ScrollHandle,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> impl IntoElement {
    let on_close = Rc::new(on_close);
    let close_scrim = on_close.clone();
    let close_button = on_close;
    let scrim = gpui::black().opacity(0.55);
    let width = theme::SHEET_WIDTH;

    div()
        .absolute()
        .inset_0()
        .occlude()
        .child(
            div()
                .id("sheet-scrim")
                .absolute()
                .inset_0()
                .bg(scrim)
                .on_click(move |_, window, cx| close_scrim(window, cx))
                .with_animation(
                    "sheet-scrim-fade",
                    Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                    |el, delta| el.opacity(delta),
                ),
        )
        .child(
            div()
                .id("sheet-panel")
                .absolute()
                .top_0()
                .bottom_0()
                .right_0()
                .w(width)
                .bg(theme::kon())
                .border_l_1()
                .border_color(theme::line_soft())
                .flex()
                .flex_col()
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(
                    div()
                        .h(px(64.))
                        .px(px(24.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_between()
                        .child(
                            div()
                                .min_w_0()
                                .truncate()
                                .text_size(theme::TEXT_SHEET_TITLE)
                                .font_weight(gpui::FontWeight::SEMIBOLD)
                                .child(title.into()),
                        )
                        .child(
                            icon_button("sheet-close", ICON_CLOSE)
                                .on_click(move |_, window, cx| close_button(window, cx)),
                        ),
                )
                .child(
                    div()
                        .id("sheet-body")
                        .flex_1()
                        .min_h_0()
                        .overflow_y_scroll()
                        .track_scroll(&scroll)
                        .px(px(24.))
                        .pb(px(24.))
                        .child(body),
                )
                .with_animation(
                    "sheet-slide",
                    Animation::new(Duration::from_millis(180)).with_easing(ease_out_quint()),
                    move |el, delta| el.right(width * (delta - 1.0)),
                ),
        )
}

/// Bottom-left stack of transient messages ("Playing episode 6").
pub fn toast_area(messages: &[SharedString]) -> Div {
    div()
        .absolute()
        .left(theme::GUTTER)
        .bottom(px(24.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .children(messages.iter().map(|m| {
            div()
                .px(px(14.))
                .py(px(10.))
                .rounded(theme::RADIUS_CONTROL)
                .bg(theme::kon_raised())
                .text_color(theme::washi())
                .text_size(theme::TEXT_BODY)
                .child(m.clone())
        }))
}

/// A plain 20 px section heading inside a sheet or page.
pub fn heading(text: impl Into<SharedString>) -> Div {
    div()
        .text_size(theme::TEXT_SECTION)
        .line_height(px(26.))
        .font_weight(gpui::FontWeight::SEMIBOLD)
        .child(text.into())
}

/// A click handler that needs no event data.
pub type PlainAction = Rc<dyn Fn(&mut Window, &mut App)>;

/// `- value +` with the value in the middle. Pass `None` to disable a side.
pub fn stepper(
    id: &'static str,
    value: impl Into<SharedString>,
    on_minus: Option<PlainAction>,
    on_plus: Option<PlainAction>,
) -> Div {
    let side = |suffix: &'static str, icon: &'static str, action: Option<PlainAction>| {
        let b = div()
            .id(ElementId::Name(format!("{id}-{suffix}").into()))
            .size(px(32.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded(theme::RADIUS_CONTROL)
            .bg(theme::kon_raised());
        let icon_color = if action.is_some() { theme::washi() } else { theme::nezumi() };
        let b = b.child(svg().path(icon).size(px(16.)).text_color(icon_color));
        match action {
            Some(action) => b
                .cursor_pointer()
                .hover(|s| s.bg(theme::kon_raised2()))
                .on_click(move |_, window, cx| action(window, cx)),
            None => b.opacity(0.5),
        }
    };
    div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(side("minus", ICON_MINUS, on_minus))
        .child(
            div()
                .min_w(px(40.))
                .text_center()
                .text_size(theme::TEXT_CARD_TITLE)
                .font_weight(gpui::FontWeight::MEDIUM)
                .child(value.into()),
        )
        .child(side("plus", ICON_PLUS, on_plus))
}

/// One option of a single-choice list: a 16 px square mark (filled when selected), a label and an
/// optional quiet note.
pub fn radio_row(
    id: impl Into<ElementId>,
    label: impl Into<SharedString>,
    note: Option<SharedString>,
    selected: bool,
) -> Stateful<Div> {
    let mark = div()
        .size(px(16.))
        .flex_none()
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(4.))
        .border_1()
        .border_color(if selected { theme::fuji() } else { theme::nezumi() })
        .children(selected.then(|| div().size(px(8.)).rounded(px(2.)).bg(theme::fuji())));
    div()
        .id(id)
        .min_h(px(36.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(12.))
        .rounded(theme::RADIUS_CONTROL)
        .cursor_pointer()
        .hover(|s| s.bg(theme::kon_raised()))
        .child(mark)
        .child(div().min_w_0().truncate().child(label.into()))
        .children(note.map(|n| {
            div().flex_none().text_size(theme::TEXT_SECONDARY).text_color(theme::nezumi()).child(n)
        }))
}

/// "1.4 GB", "820 MB".
pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// Keeps the start and the end of a long path: "/home/user/Vid…/Blue Box Season 2".
pub fn ellipsize_middle(text: &str, max_chars: usize) -> String {
    let chars: Vec<char> = text.chars().collect();
    if chars.len() <= max_chars || max_chars < 8 {
        return text.to_string();
    }
    let tail = (max_chars - 1) * 2 / 3;
    let head = max_chars - 1 - tail;
    let start: String = chars[..head].iter().collect();
    let end: String = chars[chars.len() - tail..].iter().collect();
    format!("{start}\u{2026}{end}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sizes_and_paths() {
        assert_eq!(human_size(1_400_000_000), "1.4 GB");
        assert_eq!(human_size(820_000_000), "820 MB");
        assert_eq!(human_size(12), "12 B");
        let long = "/home/user/Videos/Anime/Blue Box Season 2";
        let short = ellipsize_middle(long, 30);
        assert_eq!(short.chars().count(), 30);
        assert!(short.ends_with("Season 2"));
        assert_eq!(ellipsize_middle("abc", 30), "abc");
    }
}
