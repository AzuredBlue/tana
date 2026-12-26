//! Show settings sheet: the AniList entry, the folder, the episode
//! numbering offset and the progress, each as connected rows.

use tana_core::engine::Command;
use tana_core::library::{Show, ShowKey};
use tana_core::model::{Media, TitleLanguage};
use tana_kit::ui::id;
use tana_kit::{Align, ButtonVariant, Color, FieldAction, Icon, IconButton, IconVariant, ListItem, Rect, Scroll, Source, TextField, Ui, shape};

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

/// Between a section and the next heading.
const SECTION_GAP: f32 = 24.0;

/// "File 25 plays as episode 1": what the offset does to the first file's number.
pub fn numbering_example(raw: Option<u32>, offset: i32) -> Option<String> {
    let raw = raw?;
    let ep = raw as i64 + offset as i64;
    Some(if ep >= 0 { format!("File {raw} plays as episode {ep}") } else { format!("File {raw} is before episode 1") })
}

/// The one-line summary beside the stepper.
pub fn numbering_summary(offset: i32, manual: bool, raw: Option<u32>) -> String {
    if offset == 0 && !manual {
        return "Automatic".into();
    }
    numbering_example(raw, offset).unwrap_or_else(|| if offset > 0 { format!("Offset +{offset}") } else { format!("Offset {offset}") })
}

/// The episode "Mark all watched" moves to: the show's episode count, else the highest known.
pub fn mark_all_target(show: &Show) -> u32 {
    let known = show.episodes.iter().map(|e| e.number).max().unwrap_or(0);
    mark_all_number(show.total_episodes, known)
}

fn mark_all_number(total: Option<u32>, known: u32) -> u32 {
    total.filter(|n| *n > 0).unwrap_or(known)
}

fn first_raw_number(show: &Show) -> Option<u32> {
    show.episodes.iter().find_map(|e| e.files.first()).and_then(|f| f.parsed.episode)
}

/// AniList's format in words ("TV", "Movie").
pub fn format_name(format: &str) -> &str {
    match format {
        "TV_SHORT" => "TV short",
        "MOVIE" => "Movie",
        "SPECIAL" => "Special",
        "MUSIC" => "Music video",
        other => other,
    }
}

/// "TV, 2026, 12 episodes"; a film of one part needs no count.
fn details(m: &Media) -> String {
    let mut parts = Vec::new();
    if let Some(f) = &m.format {
        parts.push(format_name(f).to_string());
    }
    if let Some(y) = m.season_year.or(m.start_year) {
        parts.push(y.to_string());
    }
    match m.episodes {
        Some(1) if m.format.as_deref() == Some("MOVIE") => {}
        Some(1) => parts.push("1 episode".into()),
        Some(n) => parts.push(format!("{n} episodes")),
        None => {}
    }
    parts.join(", ")
}

fn ground() -> Color {
    surface_container_high()
}

/// A small poster from the cache (decoded at 40x60, dropped when the sheet closes).
fn thumb(ui: &mut Ui, st: &mut AppState, r: Rect, show: &Show) {
    ui.p.fill_rounded_rect(r, shape::SMALL, surface_container_highest());
    let (Some(m), Some(path)) = (&show.media, &show.poster) else { return };
    let key = THUMB_KEY | m.id as u64;
    let (w, h) = ((40.0 * ui.scale).round() as u32, (60.0 * ui.scale).round() as u32);
    let Some(cache) = st.images.as_mut() else { return };
    cache.request(key, Source::File(path.clone()), w, h);
    if !st.settings_show.thumbs.contains(&key) {
        st.settings_show.thumbs.push(key);
    }
    if let Some(img) = cache.get(key) {
        ui.p.draw_image(&img, r, shape::SMALL, 1.0, false);
    }
}

/// The row naming the AniList entry: poster, title and what kind of entry it is.
fn entry_row(ui: &mut Ui, st: &mut AppState, show: &Show, r: (f32, f32, f32), n: usize) -> f32 {
    let (x, y, w) = r;
    let lang = st.settings.title_language;
    let Some(m) = &show.media else { return forms::hint_row(ui, x, y, w, (0, n), ground(), "Not matched to an AniList entry.") };
    let (tx, tw) = (x + forms::PAD + 56.0, w - 2.0 * forms::PAD - 56.0);
    let title = m.title(lang);
    let lines = ui.tx.wrap(title, tw, 2, &BODY.s).len().max(1);
    let text_h = lines as f32 * BODY.lh + HINT.lh;
    let h = text_h.max(60.0) + 2.0 * forms::PAD;
    forms::surface_row(ui, Rect::new(x, y, w, h), (0, n), ground());
    thumb(ui, st, Rect::new(x + forms::PAD, y + (h - 60.0) / 2.0, 40.0, 60.0), show);
    let ty = y + (h - text_h) / 2.0;
    ui.text_wrapped(Rect::new(tx, ty, tw, 0.0), 2, BODY.lh, title, &BODY.s, on_surface());
    ui.text(Rect::new(tx, ty + lines as f32 * BODY.lh, tw, HINT.lh), &details(m), &HINT.s, on_surface_variant(), Align::Left);
    y + h + forms::ROW_GAP
}

/// The AniList entry: what it is, unlink or rematch, and the search with its results.
#[allow(clippy::too_many_arguments)]
fn entry_section(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, show: &Show, search: &mut TextField, (x, y, w): (f32, f32, f32)) -> f32 {
    // only a show with a folder can be linked to another entry
    let Some(folder) = show.folder.as_ref().map(|f| f.path.clone()) else { return entry_row(ui, st, show, (x, y, w), 1) };
    let results = match (&st.settings_show.searched, &st.search_results) {
        (Some(q), Some((rq, r))) if rq == q => Some(r.iter().take(8).cloned().collect::<Vec<_>>()),
        _ => None,
    };
    let below = match (&st.settings_show.searched, &results) {
        (None, _) => 0,
        (Some(_), Some(r)) => r.len().max(1),
        (Some(_), None) => 1,
    };
    let n = 3 + below;
    let mut y = entry_row(ui, st, show, (x, y, w), n);
    let lang: TitleLanguage = st.settings.title_language;

    let folders: Vec<_> = std::iter::once(folder.clone()).chain(show.more_folders.iter().map(|f| f.path.clone())).collect();
    forms::surface_row(ui, Rect::new(x, y, w, ROW_H), (1, n), ground());
    let (mut bx, by) = (x + forms::PAD, y + 16.0);
    if show.media.is_some() {
        let (r, nx) = forms::button(ui, id("ss-unlink", 0), "Unlink", Some(Icon::Unlink), ButtonVariant::Tonal, true, bx, by);
        bx = nx;
        if r.clicked {
            out.extend(folders.iter().map(|folder| Action::Engine(Command::Unlink { folder: folder.clone() })));
        }
    }
    if forms::button(ui, id("ss-auto", 0), "Match automatically", Some(Icon::Reset), ButtonVariant::Text, true, bx, by).0.clicked {
        out.extend(folders.iter().map(|folder| Action::Engine(Command::ResetLink { folder: folder.clone() })));
    }
    y += ROW_H + forms::ROW_GAP;

    // search
    let h = FIELD_H + 2.0 * forms::PAD;
    forms::surface_row(ui, Rect::new(x, y, w, h), (2, n), ground());
    let fr = Rect::new(x + forms::PAD, y + forms::PAD, w - 2.0 * forms::PAD - 48.0, FIELD_H);
    let mut go = false;
    match ui.labeled_field(id("ss-search", 0), fr, "Search AniList", search, None) {
        FieldAction::Submit => go = true,
        FieldAction::Escape => out.push(Action::CloseSheet),
        _ => {}
    }
    let button = IconButton::new(id("ss-search-go", 0), Icon::Search).variant(IconVariant::Tonal).fit(40.0).enabled(!search.text().trim().is_empty());
    if button.show(ui, Rect::new(fr.right() + 8.0, fr.y + 8.0, 40.0, 40.0)).clicked {
        go = true;
    }
    y += h + forms::ROW_GAP;
    let q = search.text().trim().to_string();
    if go && !q.is_empty() {
        st.settings_show.searched = Some(q.clone());
        st.search_results = None;
        out.push(Action::Engine(Command::Search { query: q }));
        // the rows below were laid out for the last search
        ui.request_redraw();
        return y;
    }
    if below == 0 {
        return y;
    }
    let Some(results) = results else { return forms::hint_row(ui, x, y, w, (3, n), ground(), "Searching AniList\u{2026}") };
    if results.is_empty() {
        return forms::hint_row(ui, x, y, w, (3, n), ground(), "No results.");
    }
    for (i, m) in results.iter().enumerate() {
        let d = details(m);
        let title = m.title(lang);
        let item = ListItem::new(id("ss-result", m.id as u32), title).supporting(&d).connected(3 + i, n).ground(ground());
        if ui.list_item(Rect::new(x, y, w, ROW_H), item).row.clicked {
            out.push(Action::Engine(Command::LinkMedia { folder: folder.clone(), media_id: m.id }));
            out.push(Action::Toast(format!("Linked to {title}"), ToastKind::Info));
            st.settings_show.searched = None;
            st.search_results = None;
            search.clear();
        }
        y += ROW_H + forms::ROW_GAP;
    }
    y
}

/// A row for one folder: its name over where it is.
fn path_row(ui: &mut Ui, i: usize, at: (usize, usize), path: &std::path::Path, r: Rect) {
    let name = path.file_name().unwrap_or(path.as_os_str()).to_string_lossy();
    let full = super::show::tidy_path(path);
    let item = ListItem::new(id("ss-path", i as u32), &name).supporting(&full).leading(Icon::Folder).middle_ellipsis().connected(at.0, at.1).ground(ground()).passive();
    ui.list_item(r, item);
}

/// The show's folders, the buttons that open or pick one, and the folders still without an
/// entry. Returns the y below.
#[allow(clippy::too_many_arguments)]
fn folder_section(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, key: &ShowKey, show: &Show, (x, mut y, w): (f32, f32, f32)) -> f32 {
    let linkable = matches!(key, ShowKey::Media(_));
    let target = Target::ShowFolder(key.clone());
    let paths: Vec<_> = show.folder.iter().chain(&show.more_folders).map(|f| f.containing_dir().to_path_buf()).collect();
    let buttons = show.folder.is_some() || linkable;
    let manual = st.picker.manual.as_ref() == Some(&target);
    let n = paths.len().max(1) + usize::from(show.shares_folder) + usize::from(buttons) + usize::from(manual);
    let mut at = 0;
    for (i, p) in paths.iter().enumerate() {
        path_row(ui, i, (at, n), p, Rect::new(x, y, w, ROW_H));
        (at, y) = (at + 1, y + ROW_H + forms::ROW_GAP);
    }
    if paths.is_empty() {
        y = forms::hint_row(ui, x, y, w, (at, n), ground(), "No folder linked.");
        at += 1;
    }
    if show.shares_folder {
        y = forms::hint_row(ui, x, y, w, (at, n), ground(), "This folder also holds other entries; this one has only its own files.");
        at += 1;
    }
    if buttons {
        forms::surface_row(ui, Rect::new(x, y, w, ROW_H), (at, n), ground());
        at += 1;
        let (mut bx, by) = (x + forms::PAD, y + 16.0);
        if let Some(dir) = paths.first() {
            let (r, nx) = forms::button(ui, id("ss-open", 0), "Open folder", None, ButtonVariant::Tonal, true, bx, by);
            bx = nx;
            if r.clicked {
                out.push(Action::OpenFolder(dir.clone()));
            }
        }
        if linkable {
            let (label, enabled) = forms::pick_label(st, &target, "Choose folder\u{2026}");
            if forms::button(ui, id("ss-choose", 0), label, None, ButtonVariant::Tonal, enabled, bx, by).0.clicked {
                out.push(Action::Pick(target.clone()));
            }
        }
        y += ROW_H + forms::ROW_GAP;
    }
    if manual {
        y = forms::manual_row(ui, st, out, &target, x, y, w, (at, n), ground(), Some(Action::CloseSheet));
    }
    if !linkable {
        return y;
    }
    let cur = show.folder.as_ref().map(|f| &f.path);
    let unlinked: Vec<_> = st.shelf.unlinked_folders.iter().filter(|p| Some(*p) != cur).take(40).cloned().collect();
    if unlinked.is_empty() {
        return y;
    }
    ui.text(Rect::new(x, y + 8.0, w, HINT.lh), "Folders without an AniList entry", &HINT.s, on_surface_variant(), Align::Left);
    y += 8.0 + HINT.lh + 8.0;
    for (i, p) in unlinked.iter().enumerate() {
        let name = p.file_name().unwrap_or(p.as_os_str()).to_string_lossy();
        let item = ListItem::new(id("ss-unlinked", i as u32), &name).leading(Icon::Folder).connected(i, unlinked.len()).ground(ground());
        if ui.list_item(Rect::new(x, y, w, ROW_H), item).row.clicked {
            out.push(Action::Engine(Command::LinkFolder { key: key.clone(), folder: p.clone() }));
            out.push(Action::Toast("Folder linked".into(), ToastKind::Info));
        }
        y += ROW_H + forms::ROW_GAP;
    }
    y
}

/// A row holding a name, what it means and a stepper.
#[allow(clippy::too_many_arguments)]
fn stepper_row(ui: &mut Ui, name: &'static str, title: &str, about: &str, value: &mut i32, (min, max): (i32, i32), r: Rect, at: (usize, usize)) -> bool {
    let item = ListItem::new(id(name, 0), title).supporting(about).reserve(128.0).connected(at.0, at.1).ground(ground()).passive();
    ui.list_item(r, item);
    let ids = (tana_kit::ui::id(name, 1), tana_kit::ui::id(name, 2));
    ui.stepper(ids, r.right() - forms::PAD - 120.0, r.y + (r.h - 32.0) / 2.0, value, min, max)
}

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let body = sheet_frame(ui, st, out, "Show settings");
    let Some(Sheet::ShowSettings(key)) = st.sheet_shown().cloned() else { return };
    let Some(show) = st.show(&key).cloned() else {
        ui.text(Rect::new(body.x + 24.0, body.y + 24.0, body.w - 48.0, 24.0), "This show is no longer on your shelf.", &BODY.s, on_surface_variant(), Align::Left);
        return;
    };
    let mut scroll = std::mem::take(&mut st.settings_show.scroll);
    let mut search = st.settings_show.search.take().unwrap_or_else(|| TextField::new(""));
    let (x, w) = (body.x + 24.0, body.w - 48.0);
    let folder = show.folder.as_ref().map(|f| f.path.clone());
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
        let mut y = y0 + 8.0;

        y = forms::section(ui, x, y, w, "AniList entry");
        y = entry_section(ui, st, out, &show, &mut search, (x, y, w)) + SECTION_GAP;

        folder_top = y - y0;
        y = forms::section(ui, x, y, w, "Folder");
        y = folder_section(ui, st, out, &key, &show, (x, y, w)) + SECTION_GAP;

        // a folder of several entries numbers each by its place in the folder
        if let Some(f) = folder.as_ref().filter(|_| !show.shares_folder) {
            y = forms::section(ui, x, y, w, "Episode numbering");
            let manual = show.offset_manual || st.settings_show.offset_local.is_some();
            let summary = numbering_summary(offset, manual, first_raw_number(&show));
            let mut v = offset;
            if stepper_row(ui, "ss-offset", "Offset", &summary, &mut v, (-999, 999), Rect::new(x, y, w, ROW_H), (0, 2)) {
                st.settings_show.offset_local = Some(v);
                out.push(Action::Engine(Command::SetOffset { folder: f.clone(), offset: Some(v) }));
            }
            y += ROW_H + forms::ROW_GAP;
            forms::surface_row(ui, Rect::new(x, y, w, ROW_H), (1, 2), ground());
            if forms::button(ui, id("ss-offset-auto", 0), "Automatic", Some(Icon::Reset), ButtonVariant::Tonal, manual, x + forms::PAD, y + 16.0).0.clicked {
                st.settings_show.offset_local = None;
                out.push(Action::Engine(Command::SetOffset { folder: f.clone(), offset: None }));
            }
            y += ROW_H + SECTION_GAP;
        }

        y = forms::section(ui, x, y, w, "Progress");
        let target = mark_all_target(&show);
        let max = target.max(progress.max(0) as u32).max(1) as i32;
        let mut v = progress;
        let about = match target {
            0 => "No episodes yet".to_string(),
            1 => "Of 1 episode".to_string(),
            n => format!("Of {n} episodes"),
        };
        if stepper_row(ui, "ss-progress", "Last watched episode", &about, &mut v, (0, max), Rect::new(x, y, w, ROW_H), (0, 2)) {
            st.settings_show.progress_local = Some(v);
            out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode: v as u32 }));
        }
        y += ROW_H + forms::ROW_GAP;
        forms::surface_row(ui, Rect::new(x, y, w, ROW_H), (1, 2), ground());
        let (r, nx) = forms::button(ui, id("ss-all", 0), "Mark all watched", Some(Icon::CheckAll), ButtonVariant::Tonal, target > 0 && progress as u32 != target, x + forms::PAD, y + 16.0);
        if r.clicked {
            st.settings_show.progress_local = Some(target as i32);
            out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode: target }));
            out.push(Action::Toast(format!("Marked {target} episodes watched"), ToastKind::Info));
        }
        let (r, _) = forms::button(ui, id("ss-reset", 0), "Reset progress", Some(Icon::Reset), ButtonVariant::Text, progress > 0, nx, y + 16.0);
        if r.clicked {
            st.settings_show.progress_local = Some(0);
            out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode: 0 }));
            out.push(Action::Toast("Progress reset".into(), ToastKind::Info));
        }
        y + ROW_H + SECTION_GAP - y0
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

    #[test]
    fn entry_details_read_as_words() {
        let m = |format: &str, episodes| Media { format: Some(format.into()), season_year: Some(2020), episodes, ..Default::default() };
        assert_eq!(details(&m("MOVIE", Some(1))), "Movie, 2020");
        assert_eq!(details(&m("TV_SHORT", Some(12))), "TV short, 2020, 12 episodes");
        assert_eq!(details(&m("SPECIAL", Some(1))), "Special, 2020, 1 episode");
    }
}
