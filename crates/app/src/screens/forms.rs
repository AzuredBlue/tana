//! Pieces shared by the sheets and onboarding: section headings, M3 text
//! fields, selectable list rows, folder rows, the AniList status line, and the app-state glue the
//! pickers and the settings need.

use std::path::{Path, PathBuf};

use tana_core::engine::{Command, SyncStatus};
use tana_core::model::{PlayerChoice, Settings};
use crate::clock::now;
use tana_kit::ui::id;
use tana_kit::widgets::Id;
use tana_kit::{Align, Button, ButtonSize, ButtonVariant, Color, FieldAction, FieldOpts, Icon, ListItem, Rect, Response, Trailing, Ui, shape, ty};

use super::{settings_app, settings_show};
use crate::action::Action;
use crate::picker::Target;
use crate::state::{AppState, Sheet, ToastKind};
use crate::theme::*;

/// Group heading in a sheet or onboarding: M3 title-small, drawn in `primary`.
pub const SECTION: Ty = ty::TITLE_SMALL;
pub const FIELD_H: f32 = 56.0;
/// One-line connected list row.
pub const ROW_H: f32 = 64.0;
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
    if status.last_synced.is_some() {
        return (format!("Found {listed} {}", if listed == 1 { "show" } else { "shows" }), Tone::Normal);
    }
    ("Checking your list\u{2026}".into(), Tone::Normal)
}

/// `anilist_line` for the live state.
pub fn status_line(st: &AppState) -> (String, Tone) {
    let listed = st.shelf.shows.iter().filter(|s| s.list_status.is_some()).count();
    anilist_line(&st.status, !st.settings.anilist_user.trim().is_empty(), listed, now())
}

// ---- layout pieces -------------------------------------------------------------------------

/// A section heading with an optional hint under it; returns the y below both.
pub fn section(ui: &mut Ui, x: f32, y: f32, w: f32, title: &str, hint: Option<&str>) -> f32 {
    ui.text(Rect::new(x + 4.0, y, w, SECTION.lh), title, &SECTION.s, primary(), Align::Left);
    let mut y = y + SECTION.lh;
    if let Some(h) = hint {
        let lines = ui.tx.wrap(h, w - 4.0, 3, &HINT.s).len().max(1);
        ui.text_wrapped(Rect::new(x + 4.0, y + 2.0, w - 4.0, 0.0), 3, HINT.lh, h, &HINT.s, on_surface_variant());
        y += 2.0 + lines as f32 * HINT.lh;
    }
    y + 12.0
}

/// One line of quiet text; returns the y below.
pub fn note(ui: &mut Ui, x: f32, y: f32, w: f32, s: &str, c: Color) -> f32 {
    let lines = ui.tx.wrap(s, w, 3, &HINT.s).len().max(1);
    ui.text_wrapped(Rect::new(x, y, w, 0.0), 3, HINT.lh, s, &HINT.s, c);
    y + lines as f32 * HINT.lh + 8.0
}

/// An exclusive choice: row `i` of `n` in a connected group, checked and tonal when selected.
/// Returns the click.
pub fn choice(ui: &mut Ui, key: Id, r: Rect, label: &str, selected: bool, (i, n): (usize, usize)) -> bool {
    ui.list_item(r, ListItem::new(key, label).selected(selected).trailing(Trailing::Check).connected(i, n)).row.clicked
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

pub fn folder_row_h(missing: bool) -> f32 {
    if missing { 72.0 } else { ROW_H }
}

/// A button of the given M3 variant at `(x, y)`, size S; returns the response and the x after it.
#[allow(clippy::too_many_arguments)]
pub fn button(ui: &mut Ui, key: Id, label: &str, icon: Option<Icon>, variant: ButtonVariant, enabled: bool, x: f32, y: f32) -> (Response, f32) {
    let mut b = Button::new(key, label).variant(variant).size(ButtonSize::S).enabled(enabled);
    if let Some(i) = icon {
        b = b.icon(i);
    }
    let w = b.width(ui);
    (b.show(ui, Rect::new(x, y, w, 40.0)), x + w + 8.0)
}

/// The x at which a filled button labelled `label` ends at `right`.
pub fn right_aligned(ui: &mut Ui, label: &str, right: f32) -> f32 {
    right - Button::new(id("measure", 0), label).variant(ButtonVariant::Filled).size(ButtonSize::S).width(ui)
}

/// The "Add folder…" style button for a picker target; waits while its dialog is open.
#[allow(clippy::too_many_arguments)]
pub fn pick_button(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, key: Id, label: &str, icon: Icon, target: Target, variant: ButtonVariant, x: f32, y: f32) -> f32 {
    let busy = st.picker.busy.is_some();
    let shown = if st.picker.busy.as_ref() == Some(&target) { "Waiting for the dialog\u{2026}" } else { label };
    let (r, nx) = button(ui, key, shown, Some(icon), variant, !busy, x, y);
    if r.clicked {
        out.push(Action::Pick(target));
    }
    nx
}

/// With no dialog tool on the system: a field to type the path into. Draws nothing otherwise;
/// returns the y below it. `escape` is what Escape in the field asks for.
#[allow(clippy::too_many_arguments)]
pub fn manual_path(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, target: &Target, x: f32, y: f32, w: f32, mut escape: Option<Action>) -> f32 {
    if st.picker.manual.as_ref() != Some(target) {
        return y;
    }
    let y = note(ui, x, y, w, "No file dialog found on this system. Type the path instead.", on_surface_variant()) + 16.0;
    let fid = id("manual-path", 0);
    let add = Button::new(id("manual-add", 0), "Add").variant(ButtonVariant::Filled).size(ButtonSize::M);
    let aw = add.width(ui);
    let fr = Rect::new(x, y, w - aw - 8.0, FIELD_H);
    let mut submit = false;
    let opts = FieldOpts::new(if target.is_folder() { "Folder path" } else { "Program path" });
    match ui.text_field_m3(fid, fr, st.picker.manual_field(), &opts) {
        FieldAction::Submit => submit = true,
        FieldAction::Escape => out.extend(escape.take()),
        _ => {}
    }
    if add.show(ui, Rect::new(fr.right() + 8.0, y, aw, FIELD_H)).clicked {
        submit = true;
    }
    if submit && let Some(p) = crate::picker::clean_typed(st.picker.manual_field().text()) {
        out.push(Action::Chosen(target.clone(), p));
    }
    y + FIELD_H + 12.0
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
        assert_eq!(anilist_line(&s, true, 142, 1000).0, "Found 142 shows");
        assert_eq!(anilist_line(&s, true, 1, 1000).0, "Found 1 show");
    }
}
