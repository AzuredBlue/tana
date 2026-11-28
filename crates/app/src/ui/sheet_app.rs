//! The app settings sheet: library folders, AniList, player and titles.

use gpui::{
    AnyElement, Context, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, svg,
};
use tana_core::engine::Command;
use tana_core::model::{PlayerChoice, TitleLanguage};

use crate::assets::{ICON_CLOSE, ICON_FOLDER, ICON_PLUS};
use crate::relative_time;
use crate::theme;
use crate::ui::widgets::{button_secondary, ellipsize_middle, heading, icon_button, radio_row};
use crate::TanaApp;

fn section(title: &'static str) -> gpui::Div {
    div().flex().flex_col().gap(px(12.)).child(heading(title))
}

fn quiet(text: impl Into<SharedString>) -> gpui::Div {
    div().text_size(theme::TEXT_SECONDARY).text_color(theme::nezumi()).child(text.into())
}

impl TanaApp {
    pub(crate) fn app_sheet_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .gap(px(32.))
            .pt(px(8.))
            .child(self.library_section(cx))
            .child(self.anilist_section(cx))
            .child(self.player_section(cx))
            .child(self.titles_section(cx))
            .into_any_element()
    }

    fn library_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let dirs = self.settings.library_dirs.clone();
        let rows = dirs.into_iter().enumerate().map(|(ix, dir)| {
            let remove = dir.clone();
            div()
                .h(px(36.))
                .pl(px(8.))
                .flex()
                .items_center()
                .gap(px(10.))
                .child(svg().path(ICON_FOLDER).size(px(16.)).flex_none().text_color(theme::nezumi()))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .child(ellipsize_middle(&dir.to_string_lossy(), 44)),
                )
                .child(
                    icon_button(("remove-dir", ix), ICON_CLOSE).on_click(cx.listener(
                        move |app, _, _, cx| {
                            app.change_settings(cx, |s| s.library_dirs.retain(|d| *d != remove));
                        },
                    )),
                )
        });
        section("Library folders")
            .children(rows)
            .child(
                div().flex().child(
                    button_secondary("add-folder", "Add folder\u{2026}", Some(ICON_PLUS))
                        .on_click(cx.listener(|app, _, _, cx| app.add_library_folder(cx))),
                ),
            )
            .into_any_element()
    }

    fn anilist_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let last = match self.status_last_synced() {
            Some(at) => format!("Last synced {}", relative_time(at)),
            None => "Not synced yet".to_string(),
        };
        section("AniList")
            .child(quiet("Username, to follow your Watching list"))
            .child(self.user_input.clone())
            .child(
                div()
                    .flex()
                    .items_center()
                    .justify_between()
                    .child(quiet(last))
                    .child(button_secondary("sync-now", "Sync now", None).on_click(cx.listener(
                        |app, _, _, _| app.engine.send(Command::SyncNow),
                    ))),
            )
            .into_any_element()
    }

    fn player_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.player.clone();
        let mut body = section("Player");

        let system_label = match self.players.iter().find(|p| p.is_default) {
            Some(p) => format!("System default ({})", p.name),
            None => "System default".to_string(),
        };
        body = body.child(
            radio_row("player-system", system_label, None, current == PlayerChoice::SystemDefault)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.change_settings(cx, |s| s.player = PlayerChoice::SystemDefault);
                })),
        );

        let mut known = false;
        for (ix, player) in self.players.clone().into_iter().enumerate() {
            let selected = matches!(
                &current,
                PlayerChoice::Command { program, .. } if *program == player.program
            );
            known |= selected;
            let note = player.is_default.then(|| SharedString::from("Default for video"));
            let choice = PlayerChoice::Command {
                name: player.name.clone(),
                program: player.program.clone(),
                args: player.args.clone(),
            };
            body = body.child(
                radio_row(("player", ix), player.name.clone(), note, selected).on_click(
                    cx.listener(move |app, _, _, cx| {
                        let choice = choice.clone();
                        app.change_settings(cx, |s| s.player = choice);
                    }),
                ),
            );
        }
        // A program picked by hand (or one no longer detected) stays visible and selected.
        if !known && let PlayerChoice::Command { name, .. } = &current {
            body = body.child(radio_row("player-custom", name.clone(), None, true));
        }

        body.child(
            div().flex().child(
                button_secondary("choose-program", "Choose a program\u{2026}", None).on_click(
                    cx.listener(|app, _, _, cx| {
                        app.pick_path(false, cx, |app, path, cx| {
                            let name = path
                                .file_stem()
                                .map(|n| n.to_string_lossy().into_owned())
                                .unwrap_or_else(|| "Player".into());
                            let choice = PlayerChoice::Command {
                                name,
                                program: path.to_string_lossy().into_owned(),
                                args: vec!["{file}".into()],
                            };
                            app.change_settings(cx, |s| s.player = choice);
                        });
                    }),
                ),
            ),
        )
        .into_any_element()
    }

    fn titles_section(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.title_language;
        let option = |id: &'static str, label: &'static str, language: TitleLanguage, cx: &mut Context<Self>| {
            radio_row(id, label, None, current == language).on_click(cx.listener(
                move |app, _, _, cx| app.change_settings(cx, |s| s.title_language = language),
            ))
        };
        section("Titles")
            .child(option("titles-english", "English", TitleLanguage::English, cx))
            .child(option("titles-romaji", "Romaji", TitleLanguage::Romaji, cx))
            .into_any_element()
    }
}
