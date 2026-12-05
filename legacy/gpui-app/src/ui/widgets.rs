//! Small shared widgets: buttons, tabs, the right-hand sheet and the toast area.
//!
//! Buttons return a `Stateful<Div>`: chain `.on_click(...)` on the result. No pills, no
//! gradients, sentence case.

use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, AnyView, App, AppContext as _, Context, Div, ElementId, InteractiveElement,
    IntoElement, MouseButton, ParentElement, Render, ScrollHandle, SharedString,
    StatefulInteractiveElement, Stateful, Styled, Window, actions, div, ease_out_quint, px, svg,
};

use crate::assets::{ICON_CLOSE, ICON_MINUS, ICON_PLUS};
use crate::theme;
use crate::ui::smooth_scroll::{SmoothScroll, handle_scroller};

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
    icon_button_with(id, icon, theme::nezumi_light())
}

/// The same with the icon in `color`.
pub fn icon_button_with(
    id: impl Into<ElementId>,
    icon: &'static str,
    color: gpui::Hsla,
) -> Stateful<Div> {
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
        .child(svg().path(icon).size(px(18.)).flex_none().text_color(color))
}

/// The tooltip view: `kon_raised2` ground, 13 px `washi`, 6 px radius. Created by GPUI only
/// while the pointer rests on its element.
pub struct Tip(SharedString);

impl Render for Tip {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .px(px(8.))
            .py(px(4.))
            .rounded(theme::RADIUS_CONTROL)
            .bg(theme::kon_raised2())
            .font_family(theme::FONT_SANS)
            .text_size(theme::TEXT_SECONDARY)
            .line_height(px(18.))
            .text_color(theme::washi())
            .child(self.0.clone())
    }
}

/// Builds the tooltip for `.tooltip(...)`.
pub fn tip(text: impl Into<SharedString>) -> impl Fn(&mut Window, &mut App) -> AnyView + 'static {
    let text = text.into();
    move |_window, cx| cx.new(|_| Tip(text.clone())).into()
}

/// An `icon_button` with a tooltip.
pub fn icon_button_tip(
    id: impl Into<ElementId>,
    icon: &'static str,
    text: impl Into<SharedString>,
) -> Stateful<Div> {
    icon_button(id, icon).tooltip(tip(text))
}

/// The 56 px header of a sheet or the show panel: the title, a close icon, a hairline under it.
pub fn panel_header(
    title: impl Into<SharedString>,
    on_close: impl Fn(&mut Window, &mut App) + 'static,
) -> Div {
    div()
        .h(px(56.))
        .px(px(20.))
        .flex()
        .flex_none()
        .items_center()
        .justify_between()
        .border_b_1()
        .border_color(theme::line_soft())
        .child(
            div()
                .min_w_0()
                .truncate()
                .text_size(theme::TEXT_SECTION)
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .child(title.into()),
        )
        .child(
            icon_button_tip("panel-close", ICON_CLOSE, "Close")
                .on_click(move |_, window, cx| on_close(window, cx)),
        )
}

/// A 440 px sheet on the right edge over a scrim. Place it last in the root element. Clicking the
/// scrim or the close button calls `on_close`; Esc is the `Dismiss` action, handled by the root.
pub fn sheet(
    title: impl Into<SharedString>,
    body: impl IntoElement,
    (scroll, smooth): (ScrollHandle, SmoothScroll),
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
                    panel_header(title, move |window, cx| close_button(window, cx)),
                )
                .child(
                    div().relative().flex_1().min_h_0().child(smooth.element(handle_scroller(&scroll))).child(
                        div()
                            .id("sheet-body")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&scroll)
                            .px(px(24.))
                            .pb(px(24.))
                            .child(body),
                    ),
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
        .gap(px(4.))
        .child(side("minus", ICON_MINUS, on_minus))
        .child(
            // The value sits in a field box, so it reads as an input and not as floating text.
            div()
                .w(px(48.))
                .h(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::RADIUS_CONTROL)
                .bg(theme::field())
                .text_size(theme::TEXT_CARD_TITLE)
                .font(theme::tabular(gpui::FontWeight::MEDIUM))
                .child(value.into()),
        )
        .child(side("plus", ICON_PLUS, on_plus))
}

/// A settings row: the label on top with optional actions at its right, the body below, and a
/// hairline under the row.
pub fn row(
    label: impl Into<SharedString>,
    actions: Option<AnyElement>,
    body: impl IntoElement,
) -> Div {
    div()
        .py(px(14.))
        .flex()
        .flex_col()
        .gap(px(10.))
        .border_b_1()
        .border_color(theme::line_soft())
        .child(
            div()
                .min_h(px(32.))
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .child(row_label(label))
                .children(actions),
        )
        .child(body)
}

/// The label of a row: 13 px, medium, one step brighter than quiet text.
pub fn row_label(label: impl Into<SharedString>) -> Div {
    div()
        .flex_none()
        .text_size(theme::TEXT_SECONDARY)
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(theme::nezumi_light())
        .child(label.into())
}

/// A settings row with its label on the left and the control on the right, for short controls.
pub fn row_inline(label: impl Into<SharedString>, control: impl IntoElement) -> Div {
    div()
        .py(px(14.))
        .min_h(px(60.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(16.))
        .border_b_1()
        .border_color(theme::line_soft())
        .child(row_label(label))
        .child(control)
}

/// Two or three exclusive options side by side: a `kon_raised` track, the chosen one on `tonal`.
pub fn segmented(id: &'static str, options: Vec<(&'static str, bool, PlainAction)>) -> Div {
    div()
        .h(px(28.))
        .p(px(2.))
        .flex()
        .flex_none()
        .items_center()
        .gap(px(2.))
        .rounded(theme::RADIUS_CONTROL)
        .bg(theme::kon_raised())
        .children(options.into_iter().enumerate().map(|(ix, (label, selected, action))| {
            let segment = div()
                .id(ElementId::Name(format!("{id}-{ix}").into()))
                .h(px(24.))
                .px(px(12.))
                .flex()
                .items_center()
                .rounded(px(4.))
                .text_size(theme::TEXT_BODY)
                .font_weight(gpui::FontWeight::MEDIUM)
                .cursor_pointer()
                .child(label)
                .on_click(move |_, window, cx| action(window, cx));
            if selected {
                segment.bg(theme::tonal()).text_color(theme::fuji_soft())
            } else {
                segment
                    .text_color(theme::nezumi())
                    .hover(|s| s.bg(theme::kon_raised2()).text_color(theme::washi()))
            }
        }))
}

/// One option of a single-choice list: a 16 px radio circle (filled when selected), a label and
/// an optional quiet note.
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
        .rounded_full()
        .border_1()
        .border_color(if selected { theme::fuji() } else { theme::nezumi() })
        .children(selected.then(|| div().size(px(8.)).rounded_full().bg(theme::fuji())));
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
