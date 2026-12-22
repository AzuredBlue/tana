//! Pieces shared by the settings page, the sheet and onboarding: section headings, connected
//! rows, folder rows, the AniList status line, and the app-state glue the pickers and the
//! settings need.

use std::path::{Path, PathBuf};

use tana_core::engine::{Command, SyncStatus};
use tana_core::model::{PlayerChoice, Settings};
use crate::clock::now;
use tana_kit::ui::id;
use tana_kit::widgets::Id;
use tana_kit::{Align, Button, ButtonSize, ButtonVariant, Color, FieldAction, FieldOpts, Icon, ListItem, Rect, Response, Ui, shape};

use super::{settings_app, settings_show};
use crate::action::Action;
use crate::picker::Target;
use crate::state::{AppState, Sheet, ToastKind};
use crate::theme::*;

pub const FIELD_H: f32 = 56.0;
/// The least height of a row.
pub const ROW_H: f32 = 72.0;
/// Between a row's edge and what is in it.
pub const PAD: f32 = 16.0;
/// Between the rows of a connected group.
pub const ROW_GAP: f32 = shape::CONNECTED_GAP;

// ---- app state glue ------------------------------------------------------------------------

impl AppState {
    /// Closes the sheet: it slides out (`sheet_exit`) and then `finish_sheet_exit` drops
    /// everything it held.
    pub fn close_sheet(&mut self) {
        if self.sheet.is_none() {
            return;
        }
        self.sheet_exit = self.sheet.take();
    }

    /// What every way of leaving the settings page does: a name typed but not entered is saved,
    /// and the typed fields are dropped.
    pub fn leave_settings(&mut self) {
        settings_app::commit_user(self);
        if self.settings_app.user.take().is_some() {
            self.picker.manual = None;
            self.picker.field = None;
        }
    }

    /// The sheet that is drawn now: the open one, or the one sliding out.
    pub fn sheet_shown(&self) -> Option<&Sheet> {
        self.sheet.as_ref().or(self.sheet_exit.as_ref())
    }

    /// Ends the exit animation (or skips it): typed text, results and thumbnails are dropped.
    pub fn finish_sheet_exit(&mut self) {
        if self.sheet_exit.take().is_none() {
            return;
        }
        let thumbs = std::mem::take(&mut self.settings_show.thumbs);
        if let Some(c) = &mut self.images {
            for k in thumbs {
                c.remove(k);
            }
        }
        self.settings_show = settings_show::State::default();
        self.search_results = None;
        self.picker.manual = None;
        self.picker.field = None;
    }

    /// Saves settings: shown at once, sent to the engine, which rescans or syncs as needed.
    pub fn set_settings(&mut self, s: Settings) {
        if !self.settings_loaded {
            self.toast("tana is still starting. Try again in a moment.", ToastKind::Info);
            return;
        }
        if s == self.settings {
            return;
        }
        self.settings = s.clone();
        self.rebuild();
        self.link.send(Command::UpdateSettings(s));
    }

    /// A path came back from a dialog or the typed fallback.
    pub fn chosen(&mut self, target: Target, path: PathBuf) {
        self.picker.manual = None;
        self.picker.field = None;
        if target.is_folder() && !path.is_dir() {
            self.toast("That folder doesn't exist.", ToastKind::Error);
            return;
        }
        match target {
            Target::Library => match add_library_dir(&self.settings.library_dirs, path) {
                Ok(dirs) => {
                    let mut s = self.settings.clone();
                    s.library_dirs = dirs;
                    self.set_settings(s);
                }
                Err(why) => self.toast(why, ToastKind::Info),
            },
            Target::ShowFolder(key) => {
                self.link.send(Command::LinkFolder { key, folder: path });
                self.toast("Folder linked", ToastKind::Info);
            }
            Target::Program => {
                if !path.is_file() {
                    self.toast("That program doesn't exist.", ToastKind::Error);
                    return;
                }
                let name = path.file_stem().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Player".into());
                let mut s = self.settings.clone();
                s.player = PlayerChoice::Command { name, program: path.to_string_lossy().into_owned(), args: vec!["{file}".into()] };
                self.set_settings(s);
            }
        }
    }
}

/// The library folders with `new` added, or why not. Subfolders of a library are categories by
/// themselves, so a folder inside an existing one adds nothing; a parent replaces its children.
pub fn add_library_dir(dirs: &[PathBuf], new: PathBuf) -> Result<Vec<PathBuf>, &'static str> {
    use tana_core::scan::path_within;
    if dirs.iter().any(|d| path_within(d, &new) && path_within(&new, d)) {
        return Err("That folder is already added.");
    }
    if dirs.iter().any(|d| path_within(&new, d)) {
        return Err("That folder is already inside one you added.");
    }
    let mut out: Vec<PathBuf> = dirs.iter().filter(|d| !path_within(d, &new)).cloned().collect();
    out.push(new);
    Ok(out)
}

// ---- text ----------------------------------------------------------------------------------

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Normal,
    Warn,
    Error,
}

impl Tone {
    pub fn color(self) -> Color {
        match self {
            Tone::Normal => on_surface_variant(),
            Tone::Warn => tertiary(),
            Tone::Error => error(),
        }
    }
}

/// "2 min ago".
pub fn ago(at: i64, now: i64) -> String {
    crate::clock::since(at, now);
    let secs = (now - at).max(0);
    match secs {
        0..=59 => "just now".into(),
        60..=3599 => format!("{} min ago", secs / 60),
        3600..=86399 => format!("{} h ago", secs / 3600),
        _ => format!("{} days ago", secs / 86400),
    }
}

/// The line under the username: what became of the name.
pub fn anilist_line(status: &SyncStatus, user_set: bool, listed: usize, now: i64) -> (String, Tone) {
    if !user_set {
        return ("Your list is matched by this name.".into(), Tone::Normal);
    }
    if status.unknown_user {
        return ("No AniList user with that name".into(), Tone::Error);
    }
    if status.syncing {
        return ("Checking your list\u{2026}".into(), Tone::Normal);
    }
    if let Some(at) = status.retry_at
        && at > now
    {
        let left = at - now;
        let wait = if left >= 120 { format!("{} min", left / 60) } else { format!("{left} s") };
        return (format!("AniList is busy. Trying again in {wait}."), Tone::Warn);
    }
    if let Some(e) = &status.error {
        return (e.clone(), Tone::Error);
    }
    if let Some(at) = status.last_synced {
        let shows = if listed == 1 { "show" } else { "shows" };
        return (format!("Found {listed} {shows}, updated {}", ago(at, now)), Tone::Normal);
    }
    ("Checking your list\u{2026}".into(), Tone::Normal)
}

/// `anilist_line` for the live state.
pub fn status_line(st: &AppState) -> (String, Tone) {
    let listed = st.shelf.shows.iter().filter(|s| s.list_status.is_some()).count();
    anilist_line(&st.status, !st.settings.anilist_user.trim().is_empty(), listed, now())
}

// ---- layout pieces -------------------------------------------------------------------------

/// A section heading; returns the y of its rows.
pub fn section(ui: &mut Ui, x: f32, y: f32, w: f32, title: &str) -> f32 {
    ui.text(Rect::new(x, y, w, ROW_HEADING.lh), title, &ROW_HEADING.s, primary(), Align::Left);
    y + ROW_HEADING.lh + 12.0
}

/// The surface of row `i` of `n` of a connected group.
pub fn surface_row(ui: &mut Ui, r: Rect, (i, n): (usize, usize), ground: Color) {
    ui.p.fill_rounded_rect4(r, shape::connected(i, n, shape::LARGE, shape::EXTRA_SMALL), ground);
}

/// Wrapped body-small text centred on `mid`, at most three lines.
pub fn hint(ui: &mut Ui, x: f32, mid: f32, w: f32, s: &str, c: Color) {
    let lines = ui.tx.wrap(s, w, 3, &HINT.s).len().max(1);
    ui.text_wrapped(Rect::new(x, mid - lines as f32 * HINT.lh / 2.0, w, 0.0), 3, HINT.lh, s, &HINT.s, c);
}

/// How high a row holding `s` as its only text is, with `end` px of its width taken by controls.
pub fn hint_row_h(ui: &mut Ui, w: f32, end: f32, s: &str) -> f32 {
    let lines = ui.tx.wrap(s, w - 2.0 * PAD - end, 3, &HINT.s).len().max(1);
    (lines as f32 * HINT.lh + 2.0 * PAD).max(ROW_H)
}

/// A row that only says something; returns the y below it and its gap.
pub fn hint_row(ui: &mut Ui, x: f32, y: f32, w: f32, at: (usize, usize), ground: Color, s: &str) -> f32 {
    let h = hint_row_h(ui, w, 0.0, s);
    surface_row(ui, Rect::new(x, y, w, h), at, ground);
    hint(ui, x + PAD, y + h / 2.0, w - 2.0 * PAD, s, on_surface_variant());
    y + h + ROW_GAP
}

/// A folder in a connected list (leading folder icon, path, trailing remove button). A missing
/// folder says "Folder not found" as supporting text. Returns true when remove was pressed.
pub fn folder_row(ui: &mut Ui, n: u32, count: usize, r: Rect, path: &Path, missing: bool) -> bool {
    // `~` for the home folder leaves room for the part that tells folders apart
    let text = super::show::tidy_path(path);
    let mut it = ListItem::new(id("folder-row", n), &text).leading(Icon::Folder).middle_ellipsis().action(Icon::Close, "Remove folder").connected(n as usize, count).passive();
    if missing {
        it = it.supporting("Folder not found").supporting_color(tertiary()).leading_color(tertiary());
    }
    ui.list_item(r, it).action.clicked
}

/// The library folders as rows, then a row that says what they are and adds another. Returns
/// the y below.
#[allow(clippy::too_many_arguments)]
pub fn folder_rows(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, x: f32, mut y: f32, w: f32, add: Id, escape: Option<Action>) -> f32 {
    let dirs = &st.settings.library_dirs;
    let manual = st.picker.manual == Some(Target::Library);
    let count = dirs.len() + 1 + usize::from(manual);
    let mut remove = None;
    for (i, dir) in dirs.iter().enumerate() {
        let missing = st.shelf.missing_dirs.contains(dir);
        if folder_row(ui, i as u32, count, Rect::new(x, y, w, ROW_H), dir, missing) {
            remove = Some(i);
        }
        y += ROW_H + ROW_GAP;
    }
    if let Some(i) = remove {
        let mut s = st.settings.clone();
        s.library_dirs.remove(i);
        out.push(Action::SetSettings(Box::new(s)));
    }
    let (label, enabled) = pick_label(st, &Target::Library, "Add folder");
    let bw = button_width(ui, label, Some(Icon::Plus));
    let text = "Subfolders such as Seasonal or Movies become libraries.";
    let h = hint_row_h(ui, w, bw + PAD, text);
    let at = st.settings.library_dirs.len();
    surface_row(ui, Rect::new(x, y, w, h), (at, count), surface_container());
    hint(ui, x + PAD, y + h / 2.0, w - 3.0 * PAD - bw, text, on_surface_variant());
    if button_right(ui, add, label, Some(Icon::Plus), ButtonVariant::Tonal, enabled, x + w - PAD, y + (h - 40.0) / 2.0).clicked {
        out.push(Action::Pick(Target::Library));
    }
    y += h + ROW_GAP;
    if manual {
        y = manual_row(ui, st, out, &Target::Library, x, y, w, (at + 1, count), surface_container(), escape);
    }
    y
}

fn button_of(key: Id, label: &str, icon: Option<Icon>, variant: ButtonVariant) -> Button<'_> {
    let b = Button::new(key, label).variant(variant).size(ButtonSize::S);
    match icon {
        Some(i) => b.icon(i),
        None => b,
    }
}

pub fn button_width(ui: &mut Ui, label: &str, icon: Option<Icon>) -> f32 {
    button_of(id("measure", 0), label, icon, ButtonVariant::Filled).width(ui)
}

/// A button of the given M3 variant at `(x, y)`, size S; returns the response and the x after it.
#[allow(clippy::too_many_arguments)]
pub fn button(ui: &mut Ui, key: Id, label: &str, icon: Option<Icon>, variant: ButtonVariant, enabled: bool, x: f32, y: f32) -> (Response, f32) {
    let w = button_width(ui, label, icon);
    (button_of(key, label, icon, variant).enabled(enabled).show(ui, Rect::new(x, y, w, 40.0)), x + w + 8.0)
}

/// `button` ending at `right`.
#[allow(clippy::too_many_arguments)]
pub fn button_right(ui: &mut Ui, key: Id, label: &str, icon: Option<Icon>, variant: ButtonVariant, enabled: bool, right: f32, y: f32) -> Response {
    let w = button_width(ui, label, icon);
    button(ui, key, label, icon, variant, enabled, right - w, y).0
}

/// What the button that opens the dialog for `target` says, and whether it can be pressed: it
/// waits while a dialog is open.
pub fn pick_label<'a>(st: &AppState, target: &Target, label: &'a str) -> (&'a str, bool) {
    let label = if st.picker.busy.as_ref() == Some(target) { "Waiting for the dialog\u{2026}" } else { label };
    (label, st.picker.busy.is_none())
}

/// With no dialog tool on the system: a row with a field to type the path into. Draws nothing
/// otherwise; returns the y below it. `escape` is what Escape in the field asks for.
#[allow(clippy::too_many_arguments)]
pub fn manual_row(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, target: &Target, x: f32, y: f32, w: f32, at: (usize, usize), ground: Color, mut escape: Option<Action>) -> f32 {
    if st.picker.manual.as_ref() != Some(target) {
        return y;
    }
    let note = "No file dialog found on this system. Type the path instead.";
    let (ix, iw) = (x + PAD, w - 2.0 * PAD);
    let lines = ui.tx.wrap(note, iw, 3, &HINT.s).len().max(1);
    let nh = lines as f32 * HINT.lh;
    let h = PAD + nh + 8.0 + FIELD_H + PAD;
    surface_row(ui, Rect::new(x, y, w, h), at, ground);
    ui.text_wrapped(Rect::new(ix, y + PAD, iw, 0.0), 3, HINT.lh, note, &HINT.s, on_surface_variant());
    let fy = y + PAD + nh + 8.0;
    let aw = button_width(ui, "Add", None);
    let fr = Rect::new(ix, fy, iw - aw - 8.0, FIELD_H);
    let mut submit = false;
    let opts = FieldOpts::new(if target.is_folder() { "Folder path" } else { "Program path" });
    match ui.text_field_m3(id("manual-path", 0), fr, st.picker.manual_field(), &opts) {
        FieldAction::Submit => submit = true,
        FieldAction::Escape => out.extend(escape.take()),
        _ => {}
    }
    if button(ui, id("manual-add", 0), "Add", None, ButtonVariant::Filled, true, fr.right() + 8.0, fy + 8.0).0.clicked {
        submit = true;
    }
    if submit && let Some(p) = crate::picker::clean_typed(st.picker.manual_field().text()) {
        out.push(Action::Chosen(target.clone(), p));
    }
    y + h + ROW_GAP
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(v: &[&str]) -> Vec<PathBuf> {
        v.iter().map(PathBuf::from).collect()
    }

    #[test]
    fn add_library_dir_rules() {
        let have = dirs(&["/mnt/anime", "/data/movies"]);
        assert_eq!(add_library_dir(&have, "/mnt/anime".into()), Err("That folder is already added."));
        assert!(add_library_dir(&have, "/mnt/anime/Seasonal".into()).is_err());
        assert_eq!(add_library_dir(&have, "/mnt/other".into()).unwrap(), dirs(&["/mnt/anime", "/data/movies", "/mnt/other"]));
        // a parent swallows its children
        assert_eq!(add_library_dir(&have, "/mnt".into()).unwrap(), dirs(&["/data/movies", "/mnt"]));
        // "/mnt/animex" is not inside "/mnt/anime"
        assert!(add_library_dir(&have, "/mnt/animex".into()).is_ok());
    }

    #[test]
    fn ago_wording() {
        assert_eq!(ago(100, 130), "just now");
        assert_eq!(ago(0, 120), "2 min ago");
        assert_eq!(ago(0, 7300), "2 h ago");
        assert_eq!(ago(0, 3 * 86400), "3 days ago");
    }

    #[test]
    fn anilist_status_lines() {
        let mut s = SyncStatus::default();
        assert_eq!(anilist_line(&s, false, 0, 1000).1, Tone::Normal);
        s.syncing = true;
        assert_eq!(anilist_line(&s, true, 0, 1000).0, "Checking your list\u{2026}");
        s.unknown_user = true;
        assert_eq!(anilist_line(&s, true, 0, 1000), ("No AniList user with that name".to_string(), Tone::Error));
        s = SyncStatus { error: Some("boom".into()), retry_at: Some(1040), ..Default::default() };
        assert_eq!(anilist_line(&s, true, 0, 1000), ("AniList is busy. Trying again in 40 s.".to_string(), Tone::Warn));
        s.retry_at = Some(1600);
        assert_eq!(anilist_line(&s, true, 0, 1000).0, "AniList is busy. Trying again in 10 min.");
        s.retry_at = None;
        assert_eq!(anilist_line(&s, true, 0, 1000), ("boom".to_string(), Tone::Error));
        s = SyncStatus { last_synced: Some(5), ..Default::default() };
        assert_eq!(anilist_line(&s, true, 142, 1000).0, "Found 142 shows, updated 16 min ago");
        assert_eq!(anilist_line(&s, true, 1, 30).0, "Found 1 show, updated just now");
    }
}
