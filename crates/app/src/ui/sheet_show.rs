//! The show settings sheet: AniList entry, folder, episode numbering and progress.
//! Also the dispatch from the open sheet to its title and body.

use std::path::{Path, PathBuf};
use std::rc::Rc;

use gpui::{
    AnyElement, App, Context, Entity, FontWeight, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, SharedString, StatefulInteractiveElement, Styled, StyledImage, Window, div, img,
    px, svg,
};
use tana_core::engine::Command;
use tana_core::library::{Show, ShowKey};
use tana_core::model::Media;
use tana_core::paths;

use crate::assets::ICON_FOLDER;
use crate::theme;
use crate::ui::image_cache::LruImageCache;
use crate::ui::widgets::{
    button_secondary, ellipsize_middle, heading, stepper,
};
use crate::{Sheet, TanaApp};

type Action = Rc<dyn Fn(&mut Window, &mut App)>;

/// A small poster, or a `kon` block when there is none on disk.
fn thumb(path: Option<PathBuf>, width: f32, images: &Entity<LruImageCache>) -> gpui::Div {
    let frame = div()
        .flex_none()
        .w(px(width))
        .h(px(width * 1.5))
        .rounded(px(3.))
        .overflow_hidden()
        .bg(theme::kon_raised());
    match path.filter(|p| p.exists()) {
        Some(path) => frame
            .child(img(path).image_cache(images).size_full().object_fit(ObjectFit::Cover).rounded(px(3.))),
        None => frame,
    }
}

fn poster_file(media_id: i32) -> Option<PathBuf> {
    Some(paths::posters_dir().join(format!("{media_id}.jpg"))).filter(|p| p.exists())
}

fn section(title: &'static str) -> gpui::Div {
    div().flex().flex_col().gap(px(12.)).child(heading(title))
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

impl TanaApp {
    pub(crate) fn sheet_title(&self) -> Option<SharedString> {
        match self.sheet.as_ref()? {
            Sheet::App => Some("Settings".into()),
            Sheet::Show(key) => {
                Some(self.show(key).map(|s| s.title.clone()).unwrap_or_default().into())
            }
        }
    }

    pub(crate) fn sheet_body(&mut self, cx: &mut Context<Self>) -> AnyElement {
        match &self.sheet {
            Some(Sheet::App) => self.app_sheet_body(cx),
            Some(Sheet::Show(key)) => {
                let key = key.clone();
                self.show_sheet_body(&key, cx)
            }
            None => div().into_any_element(),
        }
    }

    fn show_sheet_body(&mut self, key: &ShowKey, cx: &mut Context<Self>) -> AnyElement {
        let shelf = self.shelf.clone();
        let Some(show) = shelf.shows.iter().find(|s| &s.key == key) else {
            return div().into_any_element();
        };
        let mut sections: Vec<AnyElement> = vec![self.entry_section(show, key, cx)];

        let folder_ix = sections.len();
        if let Some(folder_section) = self.folder_section(show, key, cx) {
            sections.push(folder_section);
        }
        if show.folder.is_some() {
            sections.push(self.numbering_section(show, cx));
        }
        sections.push(self.progress_section(show, key, cx));

        if self.scroll_to_folder {
            self.scroll_to_folder = false;
            self.sheet_scroll.scroll_to_item(folder_ix);
        }

        div().flex().flex_col().gap(px(32.)).pt(px(8.)).children(sections).into_any_element()
    }

    /// The current match, a search field with results, and unlink / match automatically.
    fn entry_section(&mut self, show: &Show, key: &ShowKey, cx: &mut Context<Self>) -> AnyElement {
        let lang = self.settings.title_language;
        let mut body = section("AniList entry");

        body = body.child(match &show.media {
            Some(media) => div()
                .flex()
                .items_center()
                .gap(px(12.))
                .child(thumb(poster_file(media.id), 40., &self.posters))
                .child(
                    div()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .child(
                            div()
                                .font_weight(FontWeight::MEDIUM)
                                .text_size(theme::TEXT_CARD_TITLE)
                                .child(media.title(lang).to_string()),
                        )
                        .children(year_of(media).map(|y| quiet(y.to_string()))),
                ),
            None => div().child(quiet("Not matched to an AniList entry.")),
        });

        let Some(folder) = show.folder.as_ref().map(|f| f.path.clone()) else {
            return body.into_any_element();
        };

        body = body.child(self.search_input.clone());

        if let Some(results) = &self.search_results {
            if results.is_empty() {
                body = body.child(quiet("No results."));
            }
            let rows = results.iter().take(8).map(|media| {
                let media_id = media.id;
                let title = media.title(lang).to_string();
                let folder = folder.clone();
                let linked_title = title.clone();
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
            });
            body = body.child(div().flex().flex_col().children(rows));
        }

        let mut buttons = div().flex().gap(px(8.));
        if show.media.is_some() {
            let folder = folder.clone();
            buttons = buttons.child(
                button_secondary("unlink", "Unlink", None).on_click(cx.listener(
                    move |app, _, _, _| app.engine.send(Command::Unlink { folder: folder.clone() }),
                )),
            );
        }
        let _ = key;
        buttons = buttons.child(
            button_secondary("auto-match", "Match automatically", None).on_click(cx.listener(
                move |app, _, _, _| app.engine.send(Command::ResetLink { folder: folder.clone() }),
            )),
        );
        body.child(buttons).into_any_element()
    }

    /// The linked folder, "Choose folder…" and the folders waiting for a match.
    fn folder_section(
        &mut self,
        show: &Show,
        key: &ShowKey,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
        let linkable = matches!(key, ShowKey::Media(_));
        if show.folder.is_none() && !linkable {
            return None;
        }
        let mut body = section("Folder");
        body = body.child(match &show.folder {
            Some(folder) => quiet(ellipsize_middle(&folder.path.to_string_lossy(), 52)),
            None => quiet("No folder linked."),
        });
        if !linkable {
            return Some(body.into_any_element());
        }

        let choose_key = key.clone();
        body = body.child(
            div().flex().child(
                button_secondary("choose-folder", "Choose folder\u{2026}", Some(ICON_FOLDER))
                    .on_click(cx.listener(move |app, _, _, cx| {
                        let key = choose_key.clone();
                        app.pick_path(true, cx, move |app, folder, _| {
                            app.engine.send(Command::LinkFolder { key, folder });
                        });
                    })),
            ),
        );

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
                        svg().path(ICON_FOLDER).size(px(16.)).flex_none().text_color(theme::nezumi()),
                    )
                    .child(div().min_w_0().truncate().child(name))
                    .on_click(cx.listener(move |app, _, _, _| {
                        app.engine.send(Command::LinkFolder { key: key.clone(), folder: folder.clone() });
                    }))
            });
            body = body.child(div().flex().flex_col().children(rows));
        }
        Some(body.into_any_element())
    }

    /// Offset stepper with a live example line.
    fn numbering_section(&mut self, show: &Show, cx: &mut Context<Self>) -> AnyElement {
        let folder: PathBuf = show.folder.as_ref().map(|f| f.path.clone()).unwrap_or_default();
        let offset = show.offset;
        let set = |cx: &mut Context<Self>, folder: &Path, value: Option<i32>| -> Action {
            let folder = folder.to_path_buf();
            let this = cx.entity().downgrade();
            Rc::new(move |_window, cx| {
                this.update(cx, |app, _| {
                    app.engine.send(Command::SetOffset { folder: folder.clone(), offset: value });
                })
                .ok();
            })
        };
        let example = show
            .episodes
            .iter()
            .find_map(|e| e.files.first().map(|f| (f, e.number)))
            .map(|(file, number)| {
                let raw = file.parsed.episode.unwrap_or((number as i32 - offset).max(0) as u32);
                format!("File {raw} plays as episode {number}")
            });

        let mut body = section("Episode numbering").child(
            div()
                .flex()
                .items_center()
                .justify_between()
                .child(stepper(
                    "offset",
                    signed(offset),
                    Some(set(cx, &folder, Some(offset - 1))),
                    Some(set(cx, &folder, Some(offset + 1))),
                ))
                .child({
                    let folder = folder.clone();
                    button_secondary("offset-auto", "Automatic", None).on_click(cx.listener(
                        move |app, _, _, _| {
                            app.engine.send(Command::SetOffset { folder: folder.clone(), offset: None });
                        },
                    ))
                }),
        );
        if let Some(example) = example {
            body = body.child(quiet(example));
        }
        body.into_any_element()
    }

    /// Last watched stepper, "Mark all watched" and "Reset".
    fn progress_section(&mut self, show: &Show, key: &ShowKey, cx: &mut Context<Self>) -> AnyElement {
        let progress = show.progress;
        let max = show
            .total_episodes
            .unwrap_or_else(|| show.episodes.iter().map(|e| e.number).max().unwrap_or(0));
        let set = |cx: &mut Context<Self>, episode: u32| -> Action {
            let key = key.clone();
            let this = cx.entity().downgrade();
            Rc::new(move |_window, cx| {
                this.update(cx, |app, _| {
                    app.engine.send(Command::SetProgress { key: key.clone(), episode });
                })
                .ok();
            })
        };
        let minus = (progress > 0).then(|| set(cx, progress - 1));
        let plus = (progress < max).then(|| set(cx, progress + 1));
        let all = set(cx, max);
        let reset = set(cx, 0);

        section("Progress")
            .child(quiet("Last watched episode"))
            .child(stepper("progress", progress.to_string(), minus, plus))
            .child(
                div()
                    .flex()
                    .gap(px(8.))
                    .child(
                        button_secondary("mark-all", "Mark all watched", None)
                            .on_click(move |_, window, cx| all(window, cx)),
                    )
                    .child(
                        button_secondary("reset-progress", "Reset", None)
                            .on_click(move |_, window, cx| reset(window, cx)),
                    ),
            )
            .into_any_element()
    }
}
