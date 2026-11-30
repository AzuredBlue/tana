//! First run: two steps in place of the grid.

use gpui::{
    AnyElement, Context, FontWeight, IntoElement, ParentElement, StatefulInteractiveElement,
    Styled, div, px,
};

use crate::assets::{ICON_FOLDER, ICON_PLUS};
use crate::theme;
use crate::ui::widgets::{button_primary, button_secondary};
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
    /// The line under the username field: what became of the name.
    fn username_state(&self) -> gpui::Div {
        let (text, color) = if self.settings.anilist_user.is_empty() {
            ("Saved when you press Enter.".to_string(), theme::nezumi())
        } else if self.status.unknown_user {
            ("No AniList user with that name".to_string(), theme::beni())
        } else if let Some(error) = &self.status.error {
            (error.clone(), theme::beni())
        } else if self.status.last_synced.is_none() {
            ("Checking your list\u{2026}".to_string(), theme::nezumi())
        } else {
            ("List synced".to_string(), theme::nezumi())
        };
        div().max_w(px(420.)).text_size(theme::TEXT_SECONDARY).text_color(color).child(text)
    }

    /// The chosen folders, or the button that chooses the first one.
    fn first_folders(&mut self, cx: &mut Context<Self>) -> AnyElement {
        // A name typed but not entered is saved too: choosing a folder must not lose it.
        let choose = cx.listener(|app: &mut Self, _: &gpui::ClickEvent, _, cx| {
            let typed = app.first_input.read(cx).text().to_string();
            app.commit_username(typed, cx);
            app.add_library_folder(cx);
        });
        let dirs = self.settings.library_dirs.clone();
        if dirs.is_empty() {
            return button_primary("first-folder", "Choose folder\u{2026}", Some(ICON_FOLDER))
                .on_click(choose)
                .into_any_element();
        }
        div()
            .w(px(420.))
            .flex()
            .flex_col()
            .items_start()
            .gap(px(8.))
            .child(
                self.folder_items(
                    "first-remove-dir",
                    dirs,
                    |s, remove| s.library_dirs.retain(|d| d != remove),
                    cx,
                )
                .w_full(),
            )
            .child(
                button_secondary("first-add-folder", "Add folder\u{2026}", Some(ICON_PLUS))
                    .on_click(choose),
            )
            .into_any_element()
    }

    pub(crate) fn first_run(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let username = div()
            .flex()
            .flex_col()
            .gap(px(8.))
            .child(div().w(px(280.)).child(self.first_input.clone()))
            .child(self.username_state());
        let folders = self.first_folders(cx);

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
                        "Your AniList username",
                        "tana matches your folders to your AniList list. Enter your username to start.",
                        username,
                    ))
                    .child(step(
                        "2",
                        "Choose your anime folder",
                        "tana lists what is in it and matches each folder to your list.",
                        folders,
                    )),
            )
            .into_any_element()
    }
}
