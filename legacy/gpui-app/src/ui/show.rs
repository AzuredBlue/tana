//! The show page: banner fading into black, poster overlapping it, facts, the play button, the
//! synopsis and the episode list. Follows kisetsu's show page.

use std::path::PathBuf;

use gpui::prelude::FluentBuilder as _;
use gpui::{
    AnyElement, Context, Corner, ElementId, Entity, FontWeight, Hsla, InteractiveElement, IntoElement, ObjectFit,
    ParentElement, Stateful, StatefulInteractiveElement, Styled, StyledImage, div, img,
    anchored, deferred, linear_color_stop, linear_gradient, px, svg,
};
use tana_core::engine::Command;
use tana_core::library::{Episode, Show, ShowKey};
use tana_core::scan::VideoFile;

use crate::assets::{
    ICON_CHECK, ICON_CHECK_ALL, ICON_CHEVRON_LEFT, ICON_FOLDER, ICON_GEAR, ICON_MORE, ICON_PLAY,
    ICON_RESET,
};
use crate::theme;
use crate::ui::card::{placeholder, poster_path};
use crate::ui::image_cache::LruImageCache;
use crate::ui::menu::{flyout, menu_item};
use crate::ui::smooth_scroll::handle_scroller;
use crate::ui::titlebar;
use crate::ui::widgets::{
    button_primary, button_secondary, ellipsize_middle, heading, human_size, icon_button_tip,
};
use crate::TanaApp;

const BANNER_HEIGHT: f32 = 280.0;
const POSTER_WIDTH: f32 = 190.0;
const POSTER_OVERLAP: f32 = 150.0;
const ROW_HEIGHT: f32 = 40.0;
const SYNOPSIS_MAX_CHARS: usize = 320;

fn divider() -> gpui::Div {
    div().h(px(1.)).w_full().bg(theme::line())
}

/// AniList descriptions carry `<br>`, `<i>` and HTML entities.
pub fn plain_text(html: &str) -> String {
    let spaced = html.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n");
    let mut out = String::with_capacity(spaced.len());
    let mut in_tag = false;
    for c in spaced.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&amp;", "&")
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        // GPUI's line wrapper treats ASCII ' as part of a word but U+2019 as a break opportunity
        // ("he" / "'s" on two lines), so the typographic apostrophe is drawn as the plain one.
        .replace('\u{2019}', "'")
        .replace("&lt;", "<")
        .replace("&gt;", ">");
    let mut result = String::with_capacity(out.len());
    let mut newlines = 0;
    for c in out.trim().chars() {
        if c == '\n' {
            newlines += 1;
            if newlines <= 1 {
                result.push(c);
            }
        } else {
            newlines = 0;
            result.push(c);
        }
    }
    result
}

fn format_label(format: &str) -> String {
    match format {
        "TV" => "TV".into(),
        "TV_SHORT" => "TV short".into(),
        "MOVIE" => "Movie".into(),
        "OVA" | "ONA" => format.into(),
        other => {
            let lower = other.to_lowercase().replace('_', " ");
            let mut chars = lower.chars();
            chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
        }
    }
}

fn season_label(season: &str) -> String {
    let lower = season.to_lowercase();
    let mut chars = lower.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

/// The facts as (value, label) columns.
fn facts(show: &Show) -> Vec<(String, &'static str)> {
    let mut facts = Vec::new();
    if let Some(media) = &show.media {
        let mut parts = Vec::new();
        if let Some(format) = &media.format {
            parts.push(format_label(format));
        }
        let when = match (&media.season, media.season_year.or(media.start_year)) {
            (Some(season), Some(year)) => Some(format!("{} {year}", season_label(season))),
            (None, Some(year)) => Some(year.to_string()),
            _ => None,
        };
        parts.extend(when);
        if !parts.is_empty() {
            facts.push((parts.join(", "), "Format"));
        }
        if let Some(episodes) = media.episodes {
            facts.push((episodes.to_string(), "Episodes"));
        }
        if let Some(score) = media.average_score {
            facts.push((format!("{score}%"), "Score"));
        }
    }
    if let Some(status) = show.list_status {
        facts.push((status.label().to_string(), "List"));
    }
    facts
}

fn overlay_button(id: &'static str, icon: &'static str, label: String) -> Stateful<gpui::Div> {
    let backing = theme::ai().opacity(0.72);
    div()
        .id(id)
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(theme::RADIUS_CONTROL)
        .bg(backing)
        .text_size(theme::TEXT_BODY)
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(|s| s.bg(theme::kon_raised()))
        .child(svg().path(icon).size(px(16.)).flex_none().text_color(theme::washi()))
        .child(label)
}

impl TanaApp {
    pub(crate) fn render_show(
        &mut self,
        window: &gpui::Window,
        key: &ShowKey,
        images: &Entity<LruImageCache>,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let shelf = self.shelf.clone();
        let Some(show) = shelf.shows.iter().find(|s| &s.key == key) else {
            return div().into_any_element();
        };
        let media = show.media.as_ref();
        let cover = media.and_then(|m| m.cover_color.as_deref());
        let accent = theme::show_accent(cover);
        let lang = self.settings.title_language;
        let key = key.clone();

        // Banner: the engine's path, or the one an ImageReady event reported.
        let banner: Option<PathBuf> = show
            .banner
            .clone()
            .or_else(|| media.and_then(|m| self.banners.get(&m.id).cloned()))
            .filter(|p| p.exists());
        let mut transparent = theme::ai();
        transparent.a = 0.0;
        let banner_block = div()
            .relative()
            .flex_none()
            .w_full()
            .h(px(BANNER_HEIGHT))
            .bg(theme::kon())
            .overflow_hidden()
            .children(banner.map(|path| {
                img(path)
                    .image_cache(images)
                    .absolute()
                    .top_0()
                    .left_0()
                    .size_full()
                    .object_fit(ObjectFit::Cover)
            }))
            .child(
                div().absolute().left_0().right_0().bottom_0().h(px(190.)).bg(linear_gradient(
                    180.,
                    linear_color_stop(transparent, 0.),
                    linear_color_stop(theme::ai(), 1.),
                )),
            );

        // Poster.
        let poster_height = POSTER_WIDTH * 1.5;
        let title = media.map(|m| m.title(lang).to_string()).unwrap_or_else(|| show.title.clone());
        let poster = div()
            .flex_none()
            .w(px(POSTER_WIDTH))
            .h(px(poster_height))
            .rounded(theme::RADIUS_POSTER)
            .overflow_hidden()
            .bg(theme::kon())
            .child(match poster_path(show) {
                Some(path) => {
                    let fallback = title.clone();
                    img(path)
                        .image_cache(images)
                        .size_full()
                        .object_fit(ObjectFit::Cover)
                        .rounded(theme::RADIUS_POSTER)
                        .with_fallback(move || placeholder(fallback.clone().into()).into_any_element())
                        .into_any_element()
                }
                None => placeholder(title.clone().into()).into_any_element(),
            });

        // Subtitle: the other spellings of the title.
        let mut subtitle = Vec::new();
        if let Some(m) = media {
            if m.title_romaji != title {
                subtitle.push(m.title_romaji.clone());
            }
            if let Some(native) = &m.title_native
                && *native != title
            {
                subtitle.push(native.clone());
            }
        }

        let facts_row = div().flex().gap(px(36.)).children(facts(show).into_iter().map(
            |(value, label)| {
                div()
                    .flex()
                    .flex_col()
                    .child(
                        div()
                            .text_size(px(15.))
                            .line_height(px(22.))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(value),
                    )
                    .child(
                        div()
                            .text_size(theme::TEXT_META)
                            .line_height(px(16.))
                            .text_color(theme::nezumi())
                            .child(label),
                    )
            },
        ));

        // The primary action and the progress count.
        let has_files = show.episodes.iter().any(|e| !e.files.is_empty());
        let action: AnyElement = match (show.next_episode, show.folder.is_some()) {
            (Some(episode), _) => {
                let key = key.clone();
                button_primary("play", format!("Play episode {episode}"), Some(ICON_PLAY))
                    .h(px(40.))
                    // The triangle's box has 4 px of air at its left: less padding there makes
                    // the visible left and right margins equal.
                    .pl(px(14.))
                    .pr(px(18.))
                    .bg(accent)
                    .on_click(cx.listener(move |app, _, _, _| {
                        app.engine.send(Command::Play { key: key.clone(), episode });
                    }))
                    .into_any_element()
            }
            (None, false) => {
                let key = key.clone();
                button_primary("link-folder", "Link folder", Some(ICON_FOLDER))
                    .h(px(40.))
                    .px(px(18.))
                    .bg(accent)
                    .on_click(cx.listener(move |app, _, _, cx| app.open_folder_settings(&key, cx)))
                    .into_any_element()
            }
            (None, true) => button_secondary(
                "play-disabled",
                if has_files { "Up to date" } else { "Not downloaded" },
                None,
            )
            .h(px(40.))
            .px(px(18.))
            .cursor_default()
            .text_color(theme::nezumi())
            .into_any_element(),
        };
        let watched_text = match show.total_episodes {
            Some(total) => format!("{} of {} watched", show.progress, total),
            None => format!("{} watched", show.progress),
        };

        let info = div()
            .flex_1()
            .min_w_0()
            .flex()
            .flex_col()
            .gap(px(10.))
            .pb(px(6.))
            .child(
                div()
                    .font_weight(FontWeight::BOLD)
                    .text_size(theme::TEXT_SHOW_TITLE)
                    .line_height(gpui::relative(1.15))
                    .child(title.clone()),
            )
            .when(!subtitle.is_empty(), |d| {
                d.child(
                    div()
                        .flex()
                        .gap(px(16.))
                        .text_size(theme::TEXT_BODY)
                        .text_color(theme::nezumi())
                        .children(subtitle.into_iter().map(|s| div().child(s))),
                )
            })
            .child(facts_row)
            .child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(16.))
                    .mt(px(4.))
                    .child(action)
                    .child(
                        div()
                            .text_size(theme::TEXT_BODY)
                            .text_color(theme::nezumi())
                            .child(watched_text),
                    ),
            );

        let header = div()
            .flex()
            .items_end()
            .gap(px(28.))
            .px(theme::GUTTER)
            .mt(px(-POSTER_OVERLAP))
            .child(poster)
            .child(info);

        // Synopsis: four lines, "More" expands.
        let synopsis = media.and_then(|m| m.description.as_deref()).map(plain_text);
        let synopsis_block = synopsis.filter(|t| !t.is_empty()).map(|text| {
            let long = text.chars().count() > SYNOPSIS_MAX_CHARS;
            let open = self.synopsis_open;
            div()
                .px(theme::GUTTER)
                .mt(px(24.))
                .max_w(px(760.))
                .flex()
                .flex_col()
                .items_start()
                .gap(px(4.))
                .child(
                    div()
                        .text_size(theme::TEXT_BODY)
                        .line_height(px(22.))
                        .text_color(theme::washi())
                        .when(!open, |d| d.line_clamp(4).max_h(px(88.)).overflow_hidden())
                        .child(text),
                )
                .when(long, |d| {
                    d.child(
                        div()
                            .id("synopsis-toggle")
                            .cursor_pointer()
                            .text_size(theme::TEXT_SECONDARY)
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(theme::nezumi())
                            .hover(|s| s.text_color(theme::washi()))
                            .child(if open { "Less" } else { "More" })
                            .on_click(cx.listener(|app, _, _, cx| {
                                app.synopsis_open = !app.synopsis_open;
                                cx.notify();
                            })),
                    )
                })
        });

        let episodes = self.episodes_section(show, &key, accent, cx);

        // Back and settings float over the banner and do not scroll.
        let back_label = "Shelf".to_string();
        let overlay = div()
            .absolute()
            .top_0()
            .left_0()
            .right_0()
            .h(px(56.))
            .pl(px(24.))
            .pr(titlebar::bar_right_padding(window))
            .flex()
            .items_center()
            .child(
                overlay_button("back", ICON_CHEVRON_LEFT, back_label)
                    .on_click(cx.listener(|app, _, _, cx| app.back_to_shelf(cx))),
            )
            .child(titlebar::drag_area(window))
            .child({
                let key = key.clone();
                overlay_button("show-settings", ICON_GEAR, "Show settings".into())
                    .on_click(cx.listener(move |app, _, _, cx| app.toggle_show_panel(&key, cx)))
            })
            .children(titlebar::controls(window, true));

        let mut hasher = std::hash::DefaultHasher::new();
        std::hash::Hash::hash(&key, &mut hasher);
        let scroll_id = ElementId::from((
            "show-page",
            std::hash::Hasher::finish(&hasher) as usize,
        ));

        // The settings panel docks to the right of the page, below the overlay bar.
        let panel = self.show_panel.then(|| self.show_panel_view(&key, cx));

        div()
            .relative()
            .size_full()
            .flex()
            .flex_row()
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_w_0()
                    .h_full()
                    .child(self.page_smooth.element(handle_scroller(&self.page_scroll)))
                    .child(
                        div()
                            .id(scroll_id)
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.page_scroll)
                            .child(
                                div()
                                    .flex()
                                    .flex_col()
                                    .pb(px(64.))
                                    .child(banner_block)
                                    .child(header)
                                    .children(synopsis_block)
                                    .child(episodes),
                            ),
                    ),
            )
            .children(panel)
            .child(overlay)
            .into_any_element()
    }

    fn episodes_section(
        &mut self,
        show: &Show,
        key: &ShowKey,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let mut section = div().flex().flex_col().px(theme::GUTTER).mt(px(36.));

        let Some(folder) = &show.folder else {
            return section
                .child(heading("Episodes"))
                .child(
                    div()
                        .mt(px(12.))
                        .text_color(theme::nezumi())
                        .child("No folder linked. Choose the folder this show is saved in."),
                )
                .into_any_element();
        };

        // A film's folder is where its one file sits.
        let path = folder.containing_dir().to_path_buf();
        let header = div()
            .flex()
            .items_center()
            .gap(px(8.))
            .pb(px(12.))
            .child(heading("Episodes"))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_right()
                    .pr(px(8.))
                    .text_size(theme::TEXT_SECONDARY)
                    .text_color(theme::nezumi())
                    .child(ellipsize_middle(&path.to_string_lossy(), 64)),
            )
            .child(
                icon_button_tip("open-folder", ICON_FOLDER, "Open folder")
                    .on_click(move |_, _, cx| cx.open_with_system(&path)),
            )
            .child(self.episodes_menu_button(show, key, cx));
        section = section.child(header).child(divider());

        let mut rows: Vec<AnyElement> = Vec::new();
        for episode in &show.episodes {
            if episode.files.is_empty() && !episode.aired {
                continue;
            }
            rows.extend(self.episode_rows(show, key, episode, accent, cx));
        }
        if rows.is_empty() {
            section = section.child(
                div()
                    .py(px(16.))
                    .text_color(theme::nezumi())
                    .child("No video files in this folder yet."),
            );
        }
        section = section.children(rows);

        if !show.extras.is_empty() {
            section = section.child(
                div()
                    .mt(px(28.))
                    .pb(px(8.))
                    .text_size(theme::TEXT_CARD_TITLE)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(theme::nezumi())
                    .child("Other files"),
            );
            for (ix, file) in show.extras.iter().enumerate() {
                section = section.child(self.file_row(
                    ElementId::Name(format!("extra-{ix}").into()),
                    key,
                    file,
                    None,
                    px(12.),
                    cx,
                ));
            }
        }
        section.into_any_element()
    }

    /// The "more" button of the episode list's header. Its menu keeps words: both entries change
    /// the whole show's progress, and a bare double check or arrow next to each other is too easy
    /// to misread for that.
    fn episodes_menu_button(
        &mut self,
        show: &Show,
        key: &ShowKey,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let button = icon_button_tip("episodes-more", ICON_MORE, "More").on_click(cx.listener(
            |app, _, _, cx| {
                // The press that closes an open menu is also a click on this button.
                let just_closed = app
                    .episodes_menu_closed_at
                    .is_some_and(|at| at.elapsed() < std::time::Duration::from_millis(250));
                app.episodes_menu = !app.episodes_menu && !just_closed;
                cx.notify();
            },
        ));
        let mut wrapper = div().relative().flex_none().child(button);
        if self.episodes_menu {
            let max = show
                .total_episodes
                .unwrap_or_else(|| show.episodes.iter().map(|e| e.number).max().unwrap_or(0));
            let this = cx.entity().downgrade();
            let act = move |episode: u32, message: &'static str, key: ShowKey| {
                let this = this.clone();
                move |_window: &mut gpui::Window, cx: &mut gpui::App| {
                    this.update(cx, |app, cx| {
                        app.episodes_menu = false;
                        app.engine.send(Command::SetProgress { key: key.clone(), episode });
                        app.toast(message, cx);
                    })
                    .ok();
                }
            };
            let close = cx.entity().downgrade();
            let rows = vec![
                menu_item(
                    "mark-all",
                    ICON_CHECK_ALL,
                    "Mark all watched",
                    act(max, "Marked all episodes watched", key.clone()),
                ),
                menu_item("reset-progress", ICON_RESET, "Reset progress", act(0, "Progress reset", key.clone())),
            ];
            let menu = flyout("episodes-menu", 200., rows, move |_window, cx| {
                close
                    .update(cx, |app, cx| {
                        app.episodes_menu = false;
                        app.episodes_menu_closed_at = Some(std::time::Instant::now());
                        cx.notify();
                    })
                    .ok();
            });
            wrapper = wrapper.child(
                div()
                    .absolute()
                    .top(px(36.))
                    .right_0()
                    .child(deferred(anchored().anchor(Corner::TopRight).child(menu))),
            );
        }
        wrapper.into_any_element()
    }

    /// One episode: its main row, then any other files for it, indented.
    fn episode_rows(
        &mut self,
        show: &Show,
        key: &ShowKey,
        episode: &Episode,
        accent: Hsla,
        cx: &mut Context<Self>,
    ) -> Vec<AnyElement> {
        let number = episode.number;
        let watched = number <= show.progress;
        let is_next = show.next_episode == Some(number);
        let best = episode.files.first();

        let check = {
            let key = key.clone();
            let mark = div()
                .size(px(16.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(px(3.))
                .when(!watched, |d| d.border_1().border_color(theme::nezumi()))
                .when(watched, |d| {
                    d.child(svg().path(ICON_CHECK).size(px(16.)).text_color(theme::matcha()))
                });
            div()
                .id(("check", number as usize))
                .size(px(24.))
                .flex_none()
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .child(mark)
                .on_click(cx.listener(move |app, _, _, cx| {
                    cx.stop_propagation();
                    let episode = if watched { number.saturating_sub(1) } else { number };
                    app.engine.send(Command::SetProgress { key: key.clone(), episode });
                }))
        };

        let mut row = div()
            .id(("episode", number as usize))
            .relative()
            .h(px(ROW_HEIGHT))
            .px(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(theme::RADIUS_CONTROL)
            .text_size(theme::TEXT_BODY)
            .when(is_next, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .top(px(4.))
                        .bottom(px(4.))
                        .w(px(3.))
                        .bg(accent),
                )
            })
            .child(check)
            .child(
                div()
                    .w(px(32.))
                    .flex_none()
                    .font(theme::tabular(FontWeight::MEDIUM))
                    .text_color(if best.is_some() { theme::washi() } else { theme::nezumi() })
                    .child(number.to_string()),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .truncate()
                    .text_color(theme::nezumi())
                    .child(match best {
                        Some(file) => file.file_name.clone(),
                        None => "Not downloaded".to_string(),
                    }),
            );
        if is_next {
            row = row.child(
                div()
                    .flex_none()
                    .text_size(theme::TEXT_SECONDARY)
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(accent)
                    .child("Up next"),
            );
        }
        if let Some(file) = best {
            let key = key.clone();
            let path = file.path.clone();
            row = row
                .child(size_cell(file.size))
                .cursor_pointer()
                .hover(|s| s.bg(theme::kon()))
                .on_click(cx.listener(move |app, _, _, _| {
                    app.engine.send(Command::PlayFile {
                        key: key.clone(),
                        path: path.clone(),
                        episode: Some(number),
                    });
                }));
        } else {
            row = row.opacity(0.55);
        }

        let mut out = vec![row.into_any_element()];
        for (ix, file) in episode.files.iter().enumerate().skip(1) {
            out.push(
                self.file_row(
                    ElementId::Name(format!("alt-{number}-{ix}").into()),
                    key,
                    file,
                    Some(number),
                    px(12. + 24. + 12. + 32. + 12.),
                    cx,
                )
                .into_any_element(),
            );
        }
        out
    }

    /// A smaller row for a file that is not an episode's main one.
    fn file_row(
        &mut self,
        id: ElementId,
        key: &ShowKey,
        file: &VideoFile,
        episode: Option<u32>,
        left: gpui::Pixels,
        cx: &mut Context<Self>,
    ) -> Stateful<gpui::Div> {
        let key = key.clone();
        let path = file.path.clone();
        div()
            .id(id)
            .h(px(32.))
            .pl(left)
            .pr(px(12.))
            .flex()
            .items_center()
            .gap(px(12.))
            .rounded(theme::RADIUS_CONTROL)
            .text_size(theme::TEXT_SECONDARY)
            .text_color(theme::nezumi())
            .cursor_pointer()
            .hover(|s| s.bg(theme::kon()))
            .child(div().flex_1().min_w_0().truncate().child(file.file_name.clone()))
            .child(size_cell(file.size))
            .on_click(cx.listener(move |app, _, _, _| {
                app.engine.send(Command::PlayFile {
                    key: key.clone(),
                    path: path.clone(),
                    episode,
                });
            }))
    }
}

fn size_cell(bytes: u64) -> gpui::Div {
    div()
        .w(px(72.))
        .flex_none()
        .text_right()
        .text_size(theme::TEXT_SECONDARY)
        .text_color(theme::nezumi())
        .child(human_size(bytes))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_html_from_descriptions() {
        let text = plain_text("A <i>quiet</i> story.<br><br>It&#039;s &quot;good&quot;.<br>");
        assert_eq!(text, "A quiet story.\nIt's \"good\".");
    }

    #[test]
    fn curly_apostrophes_stay_inside_words() {
        assert_eq!(plain_text("if he\u{2019}s ever"), "if he's ever");
    }

    #[test]
    fn labels() {
        assert_eq!(format_label("TV_SHORT"), "TV short");
        assert_eq!(format_label("MOVIE"), "Movie");
        assert_eq!(season_label("FALL"), "Fall");
    }
}
