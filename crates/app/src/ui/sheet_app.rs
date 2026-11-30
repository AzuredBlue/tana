//! The app settings sheet: library folders, AniList, player, titles and the goanime import.
//! Short enough to show without scrolling at 820 px of window height.

use std::rc::Rc;

use gpui::{
    AnyElement, Context, InteractiveElement, IntoElement, ParentElement, SharedString,
    StatefulInteractiveElement, Styled, div, px, svg,
};
use tana_core::engine::Command;
use tana_core::model::{PlayerChoice, TitleLanguage};

use crate::assets::{ICON_FOLDER, ICON_MINUS, ICON_PLUS};
use crate::relative_time;
use crate::theme;
use crate::ui::widgets::{
    PlainAction, button_secondary, ellipsize_middle, radio_row, row, row_inline, segmented, tip,
};
use crate::TanaApp;

fn quiet(text: impl Into<SharedString>) -> gpui::Div {
    div().text_size(theme::TEXT_SECONDARY).text_color(theme::nezumi()).child(text.into())
}

impl TanaApp {
    pub(crate) fn app_sheet_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        div()
            .flex()
            .flex_col()
            .child(self.library_row(cx))
            .child(self.anilist_row())
            .child(self.player_row(cx))
            .child(self.titles_row(cx))
            .child(self.import_row(cx))
            .into_any_element()
    }

    fn library_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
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
                // A minus on its own, and `beni` on hover: not the sheet's close cross.
                .child(
                    div()
                        .id(("remove-dir", ix))
                        .size(px(28.))
                        .flex()
                        .flex_none()
                        .items_center()
                        .justify_center()
                        .rounded(theme::RADIUS_CONTROL)
                        .cursor_pointer()
                        .group("remove-dir")
                        .hover(|s| s.bg(theme::kon_raised()))
                        .tooltip(tip("Remove folder"))
                        .child(
                            svg()
                                .path(ICON_MINUS)
                                .size(px(16.))
                                .flex_none()
                                .text_color(theme::nezumi())
                                .group_hover("remove-dir", |s| s.text_color(theme::beni())),
                        )
                        .on_click(cx.listener(move |app, _, _, cx| {
                            app.change_settings(cx, |s| s.library_dirs.retain(|d| *d != remove));
                        })),
                )
        });
        row(
            "Library folders",
            Some(
                button_secondary("add-folder", "Add folder\u{2026}", Some(ICON_PLUS))
                    .on_click(cx.listener(|app, _, _, cx| app.add_library_folder(cx)))
                    .into_any_element(),
            ),
            div().flex().flex_col().children(rows),
        )
        .into_any_element()
    }

    /// The username and a quiet line with the state of the last sync (the top bar's refresh
    /// does the syncing).
    fn anilist_row(&mut self) -> AnyElement {
        let status = if let Some(error) = &self.status.error {
            quiet(error.clone()).text_color(theme::beni())
        } else {
            quiet(match self.status_last_synced() {
                Some(at) => format!("Last synced {}", relative_time(at)),
                None if self.status.syncing => "Syncing\u{2026}".to_string(),
                None => "Not synced yet".to_string(),
            })
        };
        row(
            "AniList username",
            None,
            div().flex().flex_col().gap(px(8.)).child(self.user_input.clone()).child(status),
        )
        .into_any_element()
    }

    fn player_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.player.clone();
        let mut list = div().flex().flex_col();

        let system_label = match self.players.iter().find(|p| p.is_default) {
            Some(p) => format!("System default ({})", p.name),
            None => "System default".to_string(),
        };
        list = list.child(
            radio_row("player-system", system_label, None, current == PlayerChoice::SystemDefault)
                .on_click(cx.listener(|app, _, _, cx| {
                    app.change_settings(cx, |s| s.player = PlayerChoice::SystemDefault);
                })),
        );

        let mut known = false;
        // The system's default already has its own row, named after the player it opens.
        for (ix, player) in self.players.clone().into_iter().enumerate().filter(|(_, p)| !p.is_default) {
            let selected = matches!(
                &current,
                PlayerChoice::Command { program, .. } if *program == player.program
            );
            known |= selected;
            let choice = PlayerChoice::Command {
                name: player.name.clone(),
                program: player.program.clone(),
                args: player.args.clone(),
            };
            list = list.child(radio_row(("player", ix), player.name.clone(), None, selected).on_click(
                cx.listener(move |app, _, _, cx| {
                    let choice = choice.clone();
                    app.change_settings(cx, |s| s.player = choice);
                }),
            ));
        }
        // A program picked by hand (or one no longer detected) stays visible and selected.
        if !known && let PlayerChoice::Command { name, .. } = &current {
            list = list.child(radio_row("player-custom", name.clone(), None, true));
        }

        row(
            "Player",
            Some(
                button_secondary("choose-program", "Choose a program\u{2026}", None)
                    .on_click(cx.listener(|app, _, _, cx| {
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
                    }))
                    .into_any_element(),
            ),
            list,
        )
        .into_any_element()
    }

    fn titles_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        let current = self.settings.title_language;
        let option = |label: &'static str, language: TitleLanguage, cx: &mut Context<Self>| {
            let this = cx.entity().downgrade();
            let action: PlainAction = Rc::new(move |_window, cx| {
                this.update(cx, |app, cx| app.change_settings(cx, |s| s.title_language = language))
                    .ok();
            });
            (label, current == language, action)
        };
        row_inline(
            "Titles",
            segmented(
                "titles",
                vec![
                    option("English", TitleLanguage::English, cx),
                    option("Romaji", TitleLanguage::Romaji, cx),
                ],
            ),
        )
        .into_any_element()
    }

    /// Takes goanime's folder answers (its `cache.json`) in as manual links. The engine says how
    /// many it imported.
    fn import_row(&mut self, cx: &mut Context<Self>) -> AnyElement {
        row_inline(
            "Import",
            button_secondary("import-goanime", "Import from goanime\u{2026}", None).on_click(
                cx.listener(|app, _, _, cx| {
                    app.pick_path(false, cx, |app, cache_file, _| {
                        app.engine.send(Command::ImportGoanime { cache_file });
                    });
                }),
            ),
        )
        .into_any_element()
    }
}
