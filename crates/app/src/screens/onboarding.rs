//! First-run onboarding: step 1 the library folders, step 2 the AniList
//! username. Shown while there is no library folder or no username.

use tana_core::engine::{Command, SyncStatus};
use tana_core::model::Settings;
use tana_kit::ui::id;
use tana_kit::{Align, ButtonVariant, FieldAction, FieldOpts, Rect, TextField, Ui, ty};

use super::forms::{self, FIELD_H};
use crate::action::Action;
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

/// Starts waiting for a check. What the status says about the last one is cleared, so the same
/// answer again (a second unknown name) is seen as an answer; the engine does the same with a
/// new name.
fn begin_check(st: &mut AppState, new_name: bool) {
    let last_synced = st.status.last_synced.filter(|_| !new_name);
    st.status = SyncStatus { last_synced, ..Default::default() };
    st.onboarding.waiting = Some(st.status.clone());
}

/// Ends the wait once the check answered. True when onboarding is done.
fn check_done(st: &mut AppState) -> bool {
    let Some(base) = &st.onboarding.waiting else { return false };
    // an unknown name stays here, with the error shown
    let unknown = st.status.unknown_user && !st.status.syncing;
    let answered = check_answered(base, &st.status);
    if unknown || answered {
        st.onboarding.waiting = None;
    }
    answered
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
    if check_done(st) {
        out.push(Action::Nav(Route::Home));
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
    let heading = ty::HEADLINE_MEDIUM;
    ui.text(Rect::new(x, y, w, heading.lh), title, &heading.s, on_surface(), Align::Left);
    y += heading.lh + 12.0;
    let copy = if step == 0 {
        "Add every folder that holds shows."
    } else {
        "tana matches your downloads with your AniList list, so it needs very few AniList requests. There is no login, and nothing is written to your account."
    };
    let lines = ui.text_wrapped(Rect::new(x, y, w, 0.0), 4, BODY.lh, copy, &BODY.s, on_surface_variant());
    y += lines as f32 * BODY.lh + 24.0;

    if step == 0 {
        y = forms::folder_rows(ui, st, out, x, y, w, id("ob-add", 0), None) + 22.0;
        let can = !st.settings.library_dirs.is_empty();
        if forms::button_right(ui, id("ob-continue", 0), "Continue", None, ButtonVariant::Filled, can, x + w, y).clicked {
            st.onboarding.step = 1;
        }
    } else {
        let saved = st.settings.anilist_user.clone();
        let typed = field.text().trim().to_string();
        let checking = st.onboarding.waiting.is_some();
        let (status, tone) = forms::status_line(st);
        let shown_for_this_name = !saved.is_empty() && saved == typed;
        let failed = shown_for_this_name && tone == forms::Tone::Error;
        let mut finish = false;
        // arriving at this step puts the caret in the field
        if !st.onboarding.user_focused {
            st.onboarding.user_focused = true;
            ui.set_focus(Some(id("ob-user", 0)));
        }
        let line = if checking && !failed {
            "Checking your list\u{2026}"
        } else if shown_for_this_name {
            status.as_str()
        } else {
            "Checked when you press Enter or Finish."
        };
        let (ix, iw) = (x + forms::PAD, w - 2.0 * forms::PAD);
        let lines = ui.tx.wrap(line, iw - 16.0, 3, &HINT.s).len().max(1);
        let bar = if checking { 12.0 } else { 0.0 };
        let h = forms::PAD + FIELD_H + bar + 4.0 + lines as f32 * HINT.lh + forms::PAD;
        forms::surface_row(ui, Rect::new(x, y, w, h), (0, 1), surface_container());
        let fr = Rect::new(ix, y + forms::PAD, iw, FIELD_H);
        let opts = FieldOpts::new("AniList username").error(failed.then_some(""));
        if ui.text_field_m3(id("ob-user", 0), fr, &mut field, &opts) == FieldAction::Submit {
            finish = true;
        }
        if checking {
            // the check is under way: an indeterminate bar under the field
            ui.linear_progress(ix, fr.bottom() + 4.0, iw, None, false);
        }
        let col = if shown_for_this_name && !checking { tone.color() } else { on_surface_variant() };
        ui.text_wrapped(Rect::new(ix + 16.0, fr.bottom() + 4.0 + bar, iw - 16.0, 0.0), 3, HINT.lh, line, &HINT.s, col);
        y += h + 24.0;
        let (back, _) = forms::button(ui, id("ob-back", 0), "Back", None, ButtonVariant::Text, !checking, x, y);
        if back.clicked {
            st.onboarding.step = 0;
            st.onboarding.user_focused = false;
        }
        let can = !typed.is_empty() && !checking;
        let fin = forms::button_right(ui, id("ob-finish", 0), "Finish", None, ButtonVariant::Filled, can, x + w, y);
        if (fin.clicked || finish) && can {
            if name_checked(&saved, &typed, &st.status) {
                out.push(Action::Nav(Route::Home));
            } else {
                begin_check(st, saved != typed);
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
    fn a_second_unknown_name_ends_the_wait_too() {
        let mut st = AppState::new(None);
        let unknown = SyncStatus { unknown_user: true, error: Some("not found".into()), ..Default::default() };
        st.status = unknown.clone();
        // another name, then the same one again
        for new_name in [true, false] {
            begin_check(&mut st, new_name);
            assert!(!check_done(&mut st) && st.onboarding.waiting.is_some());
            st.status = SyncStatus { syncing: true, ..unknown.clone() };
            assert!(!check_done(&mut st) && st.onboarding.waiting.is_some(), "still asking");
            st.status = unknown.clone();
            assert!(!check_done(&mut st) && st.onboarding.waiting.is_none(), "the error shows");
        }
        // a name that exists: onboarding is done
        begin_check(&mut st, true);
        st.status = SyncStatus { last_synced: Some(9), ..Default::default() };
        assert!(check_done(&mut st) && st.onboarding.waiting.is_none());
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
