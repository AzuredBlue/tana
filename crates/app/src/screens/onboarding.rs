//! First-run onboarding: step 1 the library folders, step 2 the AniList
//! username. Shown while there is no library folder or no username.

use tana_core::engine::{Command, SyncStatus};
use tana_core::model::Settings;
use tana_kit::ui::id;
use tana_kit::{Align, ButtonVariant, FieldAction, FieldKind, FieldOpts, Icon, Rect, TextField, Ui};

use super::forms::{self, FIELD_H};
use crate::action::Action;
use crate::picker::Target;
use crate::state::{AppState, Route};
use crate::theme::*;

#[derive(Default)]
pub struct State {
    /// 0: folders, 1: username.
    pub step: u8,
    pub started: bool,
    /// The username field was focused on arriving at step 2 (reset when going back).
    pub user_focused: bool,
    pub user: Option<TextField>,
    /// Finish was pressed: the status when it was, to tell when the check answered.
    pub waiting: Option<SyncStatus>,
}

/// Both a library folder and an AniList username are set.
pub fn complete(s: &Settings) -> bool {
    !s.library_dirs.is_empty() && !s.anilist_user.trim().is_empty()
}

/// Whether the sync status says `name` (already saved) was found.
pub fn name_checked(saved: &str, name: &str, s: &SyncStatus) -> bool {
    saved == name && !name.is_empty() && !s.unknown_user && !s.syncing && s.last_synced.is_some()
}

/// Whether the check that began at `base` has answered: found (the sync finished) or AniList
/// being unreachable (the app goes on and retries); an unknown name is no answer to leave on.
pub fn check_answered(base: &SyncStatus, now: &SyncStatus) -> bool {
    now != base && !now.unknown_user && !now.syncing && (now.last_synced != base.last_synced || now.error.is_some())
}

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    if !st.onboarding.started {
        st.onboarding.started = true;
        st.onboarding.step = if st.settings.library_dirs.is_empty() { 0 } else { 1 };
    }
    let mut field = st.onboarding.user.take().unwrap_or_else(|| {
        let mut f = TextField::new("");
        f.set_text(&st.settings.anilist_user);
        f
    });
    // the check began earlier: leave once it answered, show the error when the name is unknown
    if let Some(base) = &st.onboarding.waiting {
        if st.status.unknown_user && st.status != *base {
            st.onboarding.waiting = None;
        } else if check_answered(base, &st.status) {
            st.onboarding.waiting = None;
            out.push(Action::Nav(Route::Home));
        }
    }

    let c = st.content;
    let w = 480.0_f32.min(c.w - 48.0);
    let x = c.x + (c.w - w) / 2.0;
    let mut y = c.y + (c.h * 0.25).min(c.h - 420.0).max(24.0);
    let step = st.onboarding.step;

    // the step sequence: two dots, `primary` once reached (they move to the next, no text)
    for i in 0..2u8 {
        let dot = Rect::new(x + 4.0 + f32::from(i) * 16.0, y + 5.0, 8.0, 8.0);
        ui.p.fill_rounded_rect(dot, 4.0, if i <= step { primary() } else { outline_variant() });
    }
    y += 26.0;
    let title = if step == 0 { "Where is your anime?" } else { "Your AniList username" };
    ui.text(Rect::new(x, y, w, PAGE_TITLE.lh), title, &PAGE_TITLE.s, on_surface(), Align::Left);
    y += PAGE_TITLE.lh + 12.0;
    let copy = if step == 0 {
        "Add every folder that holds shows. Subfolders such as Seasonal or Movies become libraries by themselves."
    } else {
        "tana matches your downloads with your AniList list, so it needs very few AniList requests. There is no login, and nothing is written to your account."
    };
    let lines = ui.text_wrapped(Rect::new(x, y, w, 0.0), 4, BODY.lh, copy, &BODY.s, on_surface_variant());
    y += lines as f32 * BODY.lh + 24.0;

    if step == 0 {
        let dirs = st.settings.library_dirs.clone();
        if dirs.is_empty() {
            let r = Rect::new(x, y, w, 96.0);
            ui.p.fill_rounded_rect(r, 20.0, surface_container());
            ui.text(r, "No folders yet", &BODY.s, on_surface_variant(), Align::Center);
            y += 96.0 + 16.0;
        }
        let mut remove = None;
        for (i, d) in dirs.iter().enumerate() {
            let missing = st.shelf.missing_dirs.contains(d);
            let h = forms::folder_row_h(missing);
            if forms::folder_row(ui, i as u32, dirs.len(), Rect::new(x, y, w, h), d, missing) {
                remove = Some(i);
            }
            y += h + forms::ROW_GAP;
        }
        if let Some(i) = remove {
            let mut s = st.settings.clone();
            s.library_dirs.remove(i);
            out.push(Action::SetSettings(Box::new(s)));
        }
        if !dirs.is_empty() {
            y += 12.0;
        }
        let nx = forms::pick_button(ui, st, out, id("ob-add", 0), "Add folder\u{2026}", Icon::Plus, Target::Library, ButtonVariant::Tonal, x, y);
        let _ = nx;
        let cx = forms::right_aligned(ui, "Continue", x + w);
        let (cont, _) = forms::button(ui, id("ob-continue", 0), "Continue", None, ButtonVariant::Filled, !dirs.is_empty(), cx, y);
        if cont.clicked {
            st.onboarding.step = 1;
        }
        y += 40.0 + 16.0;
        forms::manual_path(ui, st, out, &Target::Library, x, y, w, false);
    } else {
        y += 12.0;
        let saved = st.settings.anilist_user.clone();
        let typed = field.text().trim().to_string();
        let checking = st.onboarding.waiting.is_some();
        let (status, tone) = forms::status_line(st);
        let shown_for_this_name = !saved.is_empty() && saved == typed;
        let error = (shown_for_this_name && tone == forms::Tone::Error).then_some(status.as_str());
        let mut finish = false;
        // arriving at this step puts the caret in the field
        if !st.onboarding.user_focused {
            st.onboarding.user_focused = true;
            ui.set_focus(Some(id("ob-user", 0)));
        }
        let opts = FieldOpts::new(FieldKind::Outlined, "AniList username").error(error).ground(surface());
        if ui.text_field_m3(id("ob-user", 0), Rect::new(x, y, w, FIELD_H), &mut field, &opts) == FieldAction::Submit {
            finish = true;
        }
        y += FIELD_H + if error.is_some() { 26.0 } else { 8.0 };
        if checking {
            // the check is under way: an indeterminate bar under the field
            ui.linear_progress(x, y - 4.0, w, None, false);
            y += 8.0;
        }
        if error.is_none() {
            let line = if checking {
                "Checking your list\u{2026}".to_string()
            } else if shown_for_this_name {
                status
            } else {
                "Checked when you press Enter or Finish.".to_string()
            };
            let col = if shown_for_this_name && !checking { tone.color() } else { on_surface_variant() };
            y = forms::note(ui, x + 16.0, y, w - 16.0, &line, col);
        }
        y += 16.0;
        let (back, _) = forms::button(ui, id("ob-back", 0), "Back", None, ButtonVariant::Text, !checking, x, y);
        if back.clicked {
            st.onboarding.step = 0;
            st.onboarding.user_focused = false;
        }
        let can = !typed.is_empty() && !checking;
        let fx = forms::right_aligned(ui, "Finish", x + w);
        let (fin, _) = forms::button(ui, id("ob-finish", 0), "Finish", None, ButtonVariant::Filled, can, fx, y);
        if (fin.clicked || finish) && can {
            if name_checked(&saved, &typed, &st.status) {
                out.push(Action::Nav(Route::Home));
            } else {
                st.onboarding.waiting = Some(st.status.clone());
                if saved == typed {
                    out.push(Action::Engine(Command::SyncNow));
                } else {
                    let mut s = st.settings.clone();
                    s.anilist_user = typed;
                    out.push(Action::SetSettings(Box::new(s)));
                }
            }
        }
    }
    st.onboarding.user = Some(field);
}

#[cfg(test)]
mod tests {
    use super::*;

    fn dirs(n: usize) -> Vec<std::path::PathBuf> {
        (0..n).map(|i| format!("/a{i}").into()).collect()
    }

    #[test]
    fn complete_needs_folder_and_name() {
        let mut s = Settings::default();
        assert!(!complete(&s));
        s.library_dirs = dirs(1);
        assert!(!complete(&s));
        s.anilist_user = "  ".into();
        assert!(!complete(&s));
        s.anilist_user = "me".into();
        assert!(complete(&s));
    }

    #[test]
    fn the_check_answers_when_the_sync_finishes_or_fails_to_reach() {
        let base = SyncStatus::default();
        assert!(!check_answered(&base, &base));
        assert!(!check_answered(&base, &SyncStatus { syncing: true, ..Default::default() }));
        assert!(!check_answered(&base, &SyncStatus { unknown_user: true, ..Default::default() }));
        assert!(check_answered(&base, &SyncStatus { last_synced: Some(9), ..Default::default() }));
        assert!(check_answered(&base, &SyncStatus { error: Some("offline".into()), ..Default::default() }));
    }

    #[test]
    fn a_name_is_checked_once_saved_and_synced() {
        let ok = SyncStatus { last_synced: Some(1), ..Default::default() };
        assert!(name_checked("me", "me", &ok));
        assert!(!name_checked("me", "you", &ok));
        assert!(!name_checked("", "", &ok));
        assert!(!name_checked("me", "me", &SyncStatus { unknown_user: true, ..ok.clone() }));
    }
}
