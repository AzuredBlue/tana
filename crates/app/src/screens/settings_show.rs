//! Show settings sheet: the AniList entry, the folder, the episode
//! numbering offset and the progress.

use tana_core::engine::Command;
use tana_core::library::{Show, ShowKey};
use tana_core::model::{Media, TitleLanguage};
use tana_kit::ui::id;
use tana_kit::{Align, ButtonVariant, FieldAction, Icon, ListItem, Rect, Scroll, Source, TextField, Ui};

use super::forms::{self, FIELD_H, ROW_H};
use super::sheet_frame;
use crate::action::Action;
use crate::picker::Target;
use crate::state::{AppState, Sheet, ToastKind};
use crate::theme::*;

#[derive(Default)]
pub struct State {
    pub scroll: Scroll,
    pub search: Option<TextField>,
    /// The query whose results the sheet shows.
    pub searched: Option<String>,
    /// Values just sent, shown until the shelf catches up (so fast clicks add up).
    pub offset_local: Option<i32>,
    pub progress_local: Option<i32>,
    /// Image cache keys of the thumbnails this sheet decoded (released on close).
    pub thumbs: Vec<u64>,
    /// "Link folder" scrolled to the Folder section once.
    pub positioned: bool,
}

/// Cache keys of the sheet's thumbnails: poster keys are AniList ids and the show page's banners
/// use bit 40, so this bit keeps all three apart.
const THUMB_KEY: u64 = 1 << 41;

/// "File 25 plays as episode 1": what the offset does to the first file's number.
pub fn numbering_example(raw: Option<u32>, offset: i32) -> Option<String> {
    let raw = raw?;
    let ep = raw as i64 + offset as i64;
    Some(if ep >= 0 { format!("File {raw} plays as episode {ep}") } else { format!("File {raw} is before episode 1") })
}

/// The one-line summary above the stepper.
pub fn numbering_summary(offset: i32, manual: bool, raw: Option<u32>) -> String {
    if offset == 0 && !manual {
        return "Automatic".into();
    }
    numbering_example(raw, offset).unwrap_or_else(|| if offset > 0 { format!("Offset +{offset}") } else { format!("Offset {offset}") })
}

/// The episode "Mark all watched" moves to: the show's episode count, else the highest known.
pub fn mark_all_target(show: &Show) -> u32 {
    let known = show.episodes.iter().map(|e| e.number).max().unwrap_or(0);
    mark_all_number(show.total_episodes.or(show.media.as_ref().and_then(|m| m.episodes)), known)
}

fn mark_all_number(total: Option<u32>, known: u32) -> u32 {
    total.filter(|n| *n > 0).unwrap_or(known)
}

fn first_raw_number(show: &Show) -> Option<u32> {
    show.episodes.iter().find_map(|e| e.files.first()).and_then(|f| f.parsed.episode)
}

fn details(m: &Media) -> String {
    let mut parts = Vec::new();
    if let Some(f) = &m.format {
        parts.push(f.replace('_', " "));
    }
    if let Some(y) = m.season_year.or(m.start_year) {
        parts.push(y.to_string());
    }
    if let Some(n) = m.episodes {
        parts.push(format!("{n} episodes"));
    }
    parts.join(", ")
}

/// A small poster from the cache (decoded at 40x60, dropped when the sheet closes).
fn thumb(ui: &mut Ui, st: &mut AppState, r: Rect, show: &Show) {
    ui.p.fill_rounded_rect(r, 6.0, surface_container_high());
    let (Some(m), Some(path)) = (&show.media, &show.poster) else { return };
    let key = THUMB_KEY | m.id as u64;
    let (w, h) = ((40.0 * ui.scale).round() as u32, (60.0 * ui.scale).round() as u32);
    let Some(cache) = st.images.as_mut() else { return };
    cache.request(key, Source::File(path.clone()), w, h);
    if !st.settings_show.thumbs.contains(&key) {
        st.settings_show.thumbs.push(key);
    }
    if let Some(img) = cache.get(key) {
        ui.p.draw_image(&img, r, 6.0, 1.0, false);
    }
}

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let body = sheet_frame(ui, st, out, "Show settings");
    let Some(Sheet::ShowSettings(key)) = st.sheet_shown().cloned() else { return };
    let Some(show) = st.show(&key).cloned() else {
        ui.text(Rect::new(body.x + 24.0, body.y + 24.0, body.w - 48.0, 24.0), "This show is no longer on your shelf.", &BODY.s, on_surface_variant(), Align::Left);
        return;
    };
    let lang: TitleLanguage = st.settings.title_language;
    let mut scroll = std::mem::take(&mut st.settings_show.scroll);
    let mut search = st.settings_show.search.take().unwrap_or_else(|| TextField::new(""));
    let (x, w) = (body.x + 24.0, body.w - 48.0);
    let folder = show.folder.as_ref().map(|f| f.path.clone());
    let more: Vec<_> = show.more_folders.iter().map(|f| f.path.clone()).collect();
    let linkable = matches!(key, ShowKey::Media(_));
    let mut folder_top = 0.0;

    // values sent a moment ago win until the shelf shows them
    if st.settings_show.offset_local == Some(show.offset) {
        st.settings_show.offset_local = None;
    }
    if st.settings_show.progress_local == Some(show.progress as i32) {
        st.settings_show.progress_local = None;
    }
    let offset = st.settings_show.offset_local.unwrap_or(show.offset);
    let progress = st.settings_show.progress_local.unwrap_or(show.progress as i32);

    ui.vscroll(id("ss-scroll", 0), body, &mut scroll, |ui, y0| {
        let mut y = y0 + 24.0;

        // ---- AniList entry
        y = forms::section(ui, x, y, w, "AniList entry", None);
        match &show.media {
            Some(m) => {
                thumb(ui, st, Rect::new(x, y, 40.0, 60.0), &show);
                let title = m.title(lang);
                let lines = ui.tx.wrap(title, w - 56.0, 2, &UI_MED.s).len().max(1);
                ui.text_wrapped(Rect::new(x + 56.0, y + 4.0, w - 56.0, 0.0), 2, UI_MED.lh, title, &UI_MED.s, on_surface());
                ui.text(Rect::new(x + 56.0, y + 4.0 + lines as f32 * UI_MED.lh, w - 56.0, 18.0), &details(m), &HINT.s, on_surface_variant(), Align::Left);
                y += 60.0 + 12.0;
            }
            None => y = forms::note(ui, x, y, w, "Not matched to an AniList entry.", on_surface_variant()) + 4.0,
        }
        if let Some(f) = &folder {
            let mut bx = x;
            if show.media.is_some() {
                let (r, nx) = forms::button(ui, id("ss-unlink", 0), "Unlink", Some(Icon::Unlink), ButtonVariant::Tonal, true, bx, y);
                bx = nx;
                if r.clicked {
                    for folder in std::iter::once(f).chain(&more) {
                        out.push(Action::Engine(Command::Unlink { folder: folder.clone() }));
                    }
                }
            }
            let (r, _) = forms::button(ui, id("ss-auto", 0), "Match automatically", Some(Icon::Reset), ButtonVariant::Text, true, bx, y);
            if r.clicked {
                for folder in std::iter::once(f).chain(&more) {
                    out.push(Action::Engine(Command::ResetLink { folder: folder.clone() }));
                }
            }
            y += 40.0 + 12.0;

            // search
            y += 12.0;
            let sw = w - 48.0;
            let mut go = false;
            match ui.labeled_field(id("ss-search", 0), Rect::new(x, y, sw, FIELD_H), "Search AniList", &mut search, None) {
                FieldAction::Submit => go = true,
                FieldAction::Escape => out.push(Action::CloseSheet),
                _ => {}
            }
            if ui.tonal_icon_button(id("ss-search-go", 0), Rect::new(x + sw + 8.0, y + 8.0, 40.0, 40.0), Icon::Search, !search.text().trim().is_empty()).clicked {
                go = true;
            }
            y += FIELD_H + 12.0;
            let q = search.text().trim().to_string();
            if go && !q.is_empty() {
                st.settings_show.searched = Some(q.clone());
                st.search_results = None;
                out.push(Action::Engine(Command::Search { query: q }));
            }
            if let Some(q) = &st.settings_show.searched {
                match &st.search_results {
                    Some((rq, results)) if rq == q => {
                        if results.is_empty() {
                            y = forms::note(ui, x, y, w, "No results.", on_surface_variant());
                        }
                        let mut picked = None;
                        let shown = results.len().min(8);
                        for (i, m) in results.iter().take(8).enumerate() {
                            let d = details(m);
                            let title = m.title(lang);
                            let r = ui.list_item(Rect::new(x, y, w, 72.0), ListItem::new(id("ss-result", m.id as u32), title).supporting(&d).connected(i, shown));
                            if r.row.clicked {
                                picked = Some((m.id, title.to_string()));
                            }
                            y += 72.0 + forms::ROW_GAP;
                        }
                        if let Some((media_id, title)) = picked {
                            out.push(Action::Engine(Command::LinkMedia { folder: f.clone(), media_id }));
                            out.push(Action::Toast(format!("Linked to {title}"), ToastKind::Info));
                            st.settings_show.searched = None;
                            st.search_results = None;
                            search.clear();
                        }
                    }
                    _ => y = forms::note(ui, x, y, w, "Searching AniList\u{2026}", on_surface_variant()),
                }
            }
        }
        y += 20.0;

        // ---- folder
        folder_top = y - y0;
        y = forms::section(ui, x, y, w, "Folder", None);
        match &show.folder {
            Some(f) => {
                let b = ui.tx.baseline_in(y, 20.0, &UI.s);
                ui.tx.draw_middle_ellipsis(ui.p, &f.containing_dir().to_string_lossy(), x, b, w, &UI.s, on_surface_variant());
                y += 20.0 + 12.0;
                for more in &show.more_folders {
                    let b = ui.tx.baseline_in(y - 4.0, 20.0, &UI.s);
                    ui.tx.draw_middle_ellipsis(ui.p, &more.containing_dir().to_string_lossy(), x, b, w, &UI.s, on_surface_variant());
                    y += 20.0 + 4.0;
                }
                if show.shares_folder {
                    y = forms::note(ui, x, y, w, "This folder also holds other entries; this one has only its own files.", on_surface_variant());
                }
            }
            None => y = forms::note(ui, x, y, w, "No folder linked.", on_surface_variant()) + 4.0,
        }
        let mut bx = x;
        if let Some(f) = &show.folder {
            let (r, nx) = forms::button(ui, id("ss-open", 0), "Open folder", Some(Icon::ExternalLink), ButtonVariant::Tonal, true, bx, y);
            bx = nx;
            if r.clicked {
                out.push(Action::OpenFolder(f.containing_dir().to_path_buf()));
            }
        }
        if linkable {
            forms::pick_button(ui, st, out, id("ss-choose", 0), "Choose folder\u{2026}", Icon::Folder, Target::ShowFolder(key.clone()), ButtonVariant::Tonal, bx, y);
        }
        y += 40.0 + 12.0;
        y = forms::manual_path(ui, st, out, &Target::ShowFolder(key.clone()), x, y, w, Some(Action::CloseSheet));
        if linkable {
            let cur = folder.clone();
            let unlinked: Vec<_> = st.shelf.unlinked_folders.iter().filter(|p| Some(*p) != cur.as_ref()).take(40).cloned().collect();
            if !unlinked.is_empty() {
                y = forms::note(ui, x, y + 4.0, w, "Folders without an AniList entry", on_surface_variant());
                for (i, p) in unlinked.iter().enumerate() {
                    let name = p.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| p.to_string_lossy().into_owned());
                    if ui.list_item(Rect::new(x, y, w, ROW_H), ListItem::new(id("ss-unlinked", i as u32), &name).leading(Icon::Folder).connected(i, unlinked.len())).row.clicked {
                        out.push(Action::Engine(Command::LinkFolder { key: key.clone(), folder: p.clone() }));
                        out.push(Action::Toast("Folder linked".into(), ToastKind::Info));
                    }
                    y += ROW_H + forms::ROW_GAP;
                }
            }
        }
        y += 20.0;

        // ---- episode numbering (a folder of several entries numbers each by its place in the folder)
        if let Some(f) = folder.as_ref().filter(|_| !show.shares_folder) {
            y = forms::section(ui, x, y, w, "Episode numbering", None);
            let summary = numbering_summary(offset, show.offset_manual || st.settings_show.offset_local.is_some(), first_raw_number(&show));
            y = forms::note(ui, x, y, w, &summary, on_surface_variant());
            let mut v = offset;
            if ui.stepper(id("ss-offset", 0), x, y + 4.0, &mut v, -999, 999) {
                st.settings_show.offset_local = Some(v);
                out.push(Action::Engine(Command::SetOffset { folder: f.clone(), offset: Some(v) }));
            }
            let (r, _) = forms::button(ui, id("ss-offset-auto", 0), "Automatic", Some(Icon::Reset), ButtonVariant::Text, show.offset_manual || st.settings_show.offset_local.is_some(), x + 136.0, y);
            if r.clicked {
                st.settings_show.offset_local = None;
                out.push(Action::Engine(Command::SetOffset { folder: f.clone(), offset: None }));
            }
            y += 40.0 + 20.0;
        }

        // ---- progress
        y = forms::section(ui, x, y, w, "Progress", Some("The last episode you watched."));
        let max = mark_all_target(&show).max(progress.max(0) as u32).max(1) as i32;
        let mut v = progress;
        if ui.stepper(id("ss-progress", 0), x, y + 4.0, &mut v, 0, max) {
            st.settings_show.progress_local = Some(v);
            out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode: v as u32 }));
        }
        y += 48.0;
        let target = mark_all_target(&show);
        let (r, nx) = forms::button(ui, id("ss-all", 0), "Mark all watched", Some(Icon::CheckAll), ButtonVariant::Tonal, target > 0 && progress as u32 != target, x, y);
        if r.clicked {
            st.settings_show.progress_local = Some(target as i32);
            out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode: target }));
            out.push(Action::Toast(format!("Marked {target} episodes watched"), ToastKind::Info));
        }
        let (r, _) = forms::button(ui, id("ss-reset", 0), "Reset progress", Some(Icon::Reset), ButtonVariant::Text, progress > 0, nx, y);
        if r.clicked {
            st.settings_show.progress_local = Some(0);
            out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode: 0 }));
            out.push(Action::Toast("Progress reset".into(), ToastKind::Info));
        }
        y + 40.0 + 32.0 - y0
    });

    // Opened from "Link folder": the Folder section is what is wanted.
    if !st.settings_show.positioned {
        st.settings_show.positioned = true;
        if show.folder.is_none() && linkable {
            scroll.to(folder_top - 16.0);
            ui.request_redraw();
        }
    }
    st.settings_show.scroll = scroll;
    st.settings_show.search = Some(search);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn numbering_examples() {
        assert_eq!(numbering_example(Some(25), -24).as_deref(), Some("File 25 plays as episode 1"));
        assert_eq!(numbering_example(Some(3), 0).as_deref(), Some("File 3 plays as episode 3"));
        assert_eq!(numbering_example(Some(3), -5).as_deref(), Some("File 3 is before episode 1"));
        assert_eq!(numbering_example(None, 2), None);
    }

    #[test]
    fn mark_all_goes_to_the_episode_count() {
        assert_eq!(mark_all_number(Some(12), 5), 12);
        assert_eq!(mark_all_number(None, 5), 5);
        assert_eq!(mark_all_number(Some(0), 5), 5);
    }

    #[test]
    fn numbering_summaries() {
        assert_eq!(numbering_summary(0, false, Some(1)), "Automatic");
        assert_eq!(numbering_summary(-24, true, Some(25)), "File 25 plays as episode 1");
        assert_eq!(numbering_summary(3, true, None), "Offset +3");
        assert_eq!(numbering_summary(-2, true, None), "Offset -2");
        // a manual zero is still shown as the manual choice
        assert_eq!(numbering_summary(0, true, Some(4)), "File 4 plays as episode 4");
    }
}
