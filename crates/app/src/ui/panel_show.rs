//! The show settings panel, docked on the show page to the right of the episode list (kisetsu's
//! edit panel): the AniList entry, the folder and the episode numbers. No scrim; the page stays
//! visible so the numbering example and the rows change where the user can see them.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    px, svg,
};
use tana_core::engine::Command;
use tana_core::library::{Show, ShowKey};
use tana_core::model::Media;
use tana_core::paths;

use crate::assets::{
    ICON_CHEVRON_DOWN, ICON_CHEVRON_UP, ICON_EXTERNAL_LINK, ICON_FOLDER, ICON_RESET, ICON_UNLINK,
};
use crate::theme;
use crate::ui::image_cache::LruImageCache;
use crate::ui::smooth_scroll::handle_scroller;
use crate::ui::widgets::{
    button_secondary, ellipsize_middle, icon_button_tip, panel_header, row, row_label, stepper,
};
use crate::TanaApp;

type Action = Rc<dyn Fn(&mut Window, &mut App)>;

/// Width of the docked panel.
pub const PANEL_WIDTH: f32 = 360.0;
/// The panel starts below the page's 56 px top bar, which carries the window controls.
pub const BAR_HEIGHT: f32 = 56.0;

/// A small poster, or a `kon_raised` block when there is none on disk.
fn thumb(path: Option<PathBuf>, width: f32, images: &Entity<LruImageCache>) -> gpui::Div {
    let frame = div()
        .flex_none()
        .w(px(width))
        .h(px(width * 1.5))
        .rounded(theme::RADIUS_POSTER)
        .overflow_hidden()
        .bg(theme::kon_raised());
    match path.filter(|p| p.exists()) {
        Some(path) => frame.child(
            img(path)
                .image_cache(images)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded(theme::RADIUS_POSTER),
        ),
        None => frame,
    }
}

fn poster_file(media_id: i32) -> Option<PathBuf> {
    Some(paths::posters_dir().join(format!("{media_id}.jpg"))).filter(|p| p.exists())
}

fn quiet(text: impl Into<SharedString>) -> gpui::Div {
    div().text_size(theme::TEXT_SECONDARY).text_color(theme::nezumi()).child(text.into())
}

fn year_of(media: &Media) -> Option<i32> {
    media.season_year.or(media.start_year)
}

fn signed(value: i32) -> String {
    if value > 0 { format!("+{value}") } else { value.to_string() }
}

/// "File 25 plays as episode 1", from the first file on disk.
fn numbering_example(show: &Show) -> Option<String> {
    show.episodes.iter().find_map(|e| e.files.first().map(|f| (f, e.number))).map(|(file, number)| {
        let raw = file.parsed.episode.unwrap_or((number as i32 - show.offset).max(0) as u32);
        format!("File {raw} plays as episode {number}")
    })
}

impl TanaApp {
    /// The panel column: a strip under the window controls, then the header and the rows.
    pub(crate) fn show_panel_view(&mut self, key: &ShowKey, cx: &mut Context<Self>) -> AnyElement {
        let shelf = self.shelf.clone();
        let Some(show) = shelf.shows.iter().find(|s| &s.key == key) else {
            return div().into_any_element();
        };
        let mut rows: Vec<AnyElement> = vec![self.entry_row(show, cx)];
        let folder_ix = rows.len();
        if let Some(folder_row) = self.folder_row(show, key, cx) {
            rows.push(folder_row);
        }
        if show.folder.is_some() {
            rows.push(self.numbers_row(show, cx));
        }
        if self.scroll_to_folder {
            self.scroll_to_folder = false;
            self.panel_scroll.scroll_to_item(folder_ix);
        }

        let this = cx.entity().downgrade();
        div()
            .w(px(PANEL_WIDTH))
            .h_full()
            .flex_none()
            .flex()
            .flex_col()
            .child(div().h(px(BAR_HEIGHT)).flex_none())
            .child(
                div()
                    .id("show-panel")
                    .flex_1()
                    .min_h_0()
                    .flex()
                    .flex_col()
                    .bg(theme::kon())
                    .border_l_1()
                    .border_t_1()
                    .border_color(theme::line_soft())
                    .child(panel_header("Show settings", move |_window, cx| {
                        this.update(cx, |app, cx| {
                            app.show_panel = false;
                            cx.notify();
                        })
                        .ok();
                    }))
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .child(self.panel_smooth.element(handle_scroller(&self.panel_scroll)))
                            .child(
                                div()
                                    .id("show-panel-body")
                                    .size_full()
                                    .overflow_y_scroll()
                                    .track_scroll(&self.panel_scroll)
                                    .px(px(20.))
                                    .pb(px(20.))
                                    .children(rows),
                            ),
                    ),
            )
            .into_any_element()
    }

    /// The current match, a search field with results, and the icons to unlink or match again.
    fn entry_row(&mut self, show: &Show, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.title_language;
        let folder = show.folder.as_ref().map(|f| f.path.clone());

        let actions = folder.as_ref().map(|folder| {
            let mut buttons = div().flex().gap(px(4.));
            if show.media.is_some() {
                let folder = folder.clone();
                buttons = buttons.child(
                    icon_button_tip("unlink", ICON_UNLINK, "Unlink from AniList").on_click(
                        cx.listener(move |app, _, _, _| {
                            app.engine.send(Command::Unlink { folder: folder.clone() })
                        }),
                    ),
                );
            }
            let folder = folder.clone();
            buttons
                .child(icon_button_tip("auto-match", ICON_RESET, "Match automatically").on_click(
                    cx.listener(move |app, _, _, _| {
                        app.engine.send(Command::ResetLink { folder: folder.clone() })
                    }),
                ))
                .into_any_element()
        });

        let current = match &show.media {
            Some(media) => div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(thumb(poster_file(media.id), 36., &self.posters))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .line_clamp(2)
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(theme::TEXT_CARD_TITLE)
                                .child(media.title(lang).to_string()),
                        )
                        .children(year_of(media).map(|y| quiet(y.to_string()))),
                ),
            None => div().child(quiet("Not matched to an AniList entry.")),
        };

        let mut body = div().flex().flex_col().gap(px(12.)).child(current);
        if let Some(folder) = folder {
            body = body.child(self.search_input.clone());
            if let Some(results) = &self.search_results {
                if results.is_empty() {
                    body = body.child(quiet("No results."));
                }
                body = body.child(div().flex().flex_col().children(
                    results.iter().take(8).map(|media| self.result_row(media, &folder, cx)),
                ));
            }
        }
        row("AniList entry", actions, body).into_any_element()
    }

    /// One search result: pick it to link the folder to it.
    fn result_row(&self, media: &Media, folder: &Path, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.title_language;
        let media_id = media.id;
        let title = media.title(lang).to_string();
        let linked_title = title.clone();
        let folder = folder.to_path_buf();
        let mut details = Vec::new();
        if let Some(format) = &media.format {
            details.push(format.replace('_', " "));
        }
        if let Some(year) = year_of(media) {
            details.push(year.to_string());
        }
        if let Some(episodes) = media.episodes {
            details.push(format!("{episodes} episodes"));
        }
        div()
            .id(("result", media_id as usize))
            .p(px(8.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(theme::RADIUS_CONTROL)
            .cursor_pointer()
            .hover(|s| s.bg(theme::kon_raised()))
            .child(thumb(poster_file(media_id), 32., &self.posters))
            .child(
                div()
                    .min_w_0()
                    .flex_1()
                    .flex()
                    .flex_col()
                    .child(div().truncate().child(title))
                    .child(
                        div()
                            .flex()
                            .gap(px(12.))
                            .text_size(theme::TEXT_SECONDARY)
                            .text_color(theme::nezumi())
                            .children(details.into_iter().map(|d| div().child(d))),
                    ),
            )
            .on_click(cx.listener(move |app, _, _, cx| {
                app.engine.send(Command::LinkMedia { folder: folder.clone(), media_id });
                app.search_results = None;
                app.search_input.update(cx, |i, cx| i.set_text("", cx));
                app.toast(format!("Linked to {linked_title}"), cx);
            }))
            .into_any_element()
    }

    /// The linked folder, an open-folder icon, "Choose folder…" and the folders waiting for a
    /// match.
    fn folder_row(&mut self, show: &Show, key: &ShowKey, cx: &mut Context<Self>) -> Option<AnyElement> {
        let linkable = matches!(key, ShowKey::Media(_));
        if show.folder.is_none() && !linkable {
            return None;
        }
        let mut actions = div().flex().items_center().gap(px(8.));
        if let Some(folder) = &show.folder {
            let path = folder.containing_dir().to_path_buf();
            actions = actions.child(
                icon_button_tip("open-folder", ICON_EXTERNAL_LINK, "Open folder")
                    .on_click(move |_, _, cx| cx.open_with_system(&path)),
            );
        }
        if linkable {
            let choose_key = key.clone();
            actions = actions.child(
                button_secondary("choose-folder", "Choose folder\u{2026}", Some(ICON_FOLDER))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let key = choose_key.clone();
                        app.pick_path(true, cx, move |app, folder, _| {
                            app.engine.send(Command::LinkFolder { key, folder });
                        });
                    })),
            );
        }

        let mut body = div().flex().flex_col().gap(px(12.)).child(match &show.folder {
            Some(folder) => quiet(ellipsize_middle(&folder.containing_dir().to_string_lossy(), 46)),
            None => quiet("No folder linked."),
        });

        if linkable {
            let current = show.folder.as_ref().map(|f| f.path.clone());
            let unlinked: Vec<PathBuf> = self
                .shelf
                .unlinked_folders
                .iter()
                .filter(|p| Some(*p) != current.as_ref())
                .cloned()
                .collect();
            if !unlinked.is_empty() {
                body = body.child(quiet("Folders without an AniList entry"));
                let rows = unlinked.into_iter().enumerate().map(|(ix, folder)| {
                    let key = key.clone();
                    let name = folder
                        .file_name()
                        .map(|n| n.to_string_lossy().into_owned())
                        .unwrap_or_else(|| folder.to_string_lossy().into_owned());
                    div()
                        .id(("unlinked", ix))
                        .h(px(36.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(10.))
                        .rounded(theme::RADIUS_CONTROL)
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::kon_raised()))
                        .child(
                            svg()
                                .path(ICON_FOLDER)
                                .size(px(16.))
                                .flex_none()
                                .text_color(theme::nezumi()),
                        )
                        .child(div().min_w_0().truncate().child(name))
                        .on_click(cx.listener(move |app, _, _, _| {
                            app.engine.send(Command::LinkFolder {
                                key: key.clone(),
                                folder: folder.clone(),
                            });
                        }))
                });
                body = body.child(div().flex().flex_col().children(rows));
            }
        }
        Some(row("Folder", Some(actions.into_any_element()), body).into_any_element())
    }

    /// "Episode numbers" as one line (automatic, or what the offset does) that opens into the
    /// stepper.
    fn numbers_row(&mut self, show: &Show, cx: &mut Context<Self>) -> AnyElement {
        let folder: PathBuf = show.folder.as_ref().map(|f| f.path.clone()).unwrap_or_default();
        let offset = show.offset;
        let open = self.numbers_open;
        let example = numbering_example(show);

        let summary = if offset == 0 && !show.offset_manual {
            "Automatic".to_string()
        } else {
            example.clone().unwrap_or_else(|| format!("Offset {}", signed(offset)))
        };
        let toggle = div()
            .id("numbers-toggle")
            .min_h(px(32.))
            .flex()
            .items_center()
            .justify_between()
            .gap(px(12.))
            .cursor_pointer()
            .child(row_label("Episode numbers"))
            .child(
                div()
                    .min_w_0()
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .text_size(theme::TEXT_SECONDARY)
                    .text_color(theme::nezumi())
                    .child(div().min_w_0().truncate().child(summary))
                    .child(
                        svg()
                            .path(if open { ICON_CHEVRON_UP } else { ICON_CHEVRON_DOWN })
                            .size(px(16.))
                            .flex_none()
                            .text_color(theme::nezumi_light()),
                    ),
            )
            .on_click(cx.listener(|app, _, _, cx| {
                app.numbers_open = !app.numbers_open;
                cx.notify();
            }));

        let mut section = div()
            .py(px(14.))
            .flex()
            .flex_col()
            .gap(px(10.))
            .border_b_1()
            .border_color(theme::line_soft())
            .child(toggle);

        if open {
            let set = |cx: &mut Context<Self>, value: Option<i32>| -> Action {
                let folder = folder.clone();
                let this = cx.entity().downgrade();
                Rc::new(move |_window, cx| {
                    this.update(cx, |app, _| {
                        app.engine.send(Command::SetOffset { folder: folder.clone(), offset: value });
                    })
                    .ok();
                })
            };
            let reset = icon_button_tip("offset-auto", ICON_RESET, "Automatic")
                .when(!show.offset_manual, |d| d.opacity(0.5))
                .on_click({
                    let action = set(cx, None);
                    move |_, window, cx| action(window, cx)
                });
            section = section
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .child(stepper(
                            "offset",
                            signed(offset),
                            Some(set(cx, Some(offset - 1))),
                            Some(set(cx, Some(offset + 1))),
                        ))
                        .child(reset),
                )
                .children(example.map(quiet));
        }
        section.into_any_element()
    }
}
