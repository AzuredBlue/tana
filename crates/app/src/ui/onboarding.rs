//! First run: two steps in place of the grid.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};

use crate::assets::ICON_FOLDER;
use crate::theme;
use crate::ui::widgets::button_primary;
use crate::TanaApp;

/// A numbered step: title, a line of explanation, then the control.
fn step(
    number: &'static str,
    title: &'static str,
    note: &'static str,
    control: impl IntoElement,
) -> gpui::Div {
    div()
        .flex()
        .gap(px(20.))
        .child(
            div()
                .w(px(28.))
                .flex_none()
                .font_weight(FontWeight::SEMIBOLD)
                .text_size(px(28.))
                .line_height(px(32.))
                .text_color(theme::fuji())
                .child(number),
        )
        .child(
            div()
                .flex()
                .flex_col()
                .items_start()
                .gap(px(10.))
                .child(
                    div()
                        .text_size(theme::TEXT_SECTION)
                        .line_height(px(28.))
                        .font_weight(FontWeight::MEDIUM)
                        .child(title),
                )
                .child(div().max_w(px(420.)).text_color(theme::nezumi()).child(note))
                .child(control),
        )
}

impl TanaApp {
    pub(crate) fn first_run(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let choose = button_primary("first-folder", "Choose folder\u{2026}", Some(ICON_FOLDER))
            .on_click(cx.listener(|app, _, _, cx| app.add_library_folder(cx)));

        // Left aligned on the content gutter, a little below the top bar.
        div()
            .size_full()
            .px(theme::GUTTER)
            .pt(px(48.))
            .child(
                div()
                    .flex()
                    .flex_col()
                    .gap(px(44.))
                    .child(step(
                        "1",
                        "Choose your anime folder",
                        "tana lists what is in it and matches each folder to AniList.",
                        choose,
                    ))
                    .child(step(
                        "2",
                        "Your AniList username, to see what you're watching",
                        "Including shows you have not downloaded. Saved when you press Enter.",
                        div().w(px(280.)).child(self.first_input.clone()),
                    )),
            )
            .into_any_element()
    }
}
