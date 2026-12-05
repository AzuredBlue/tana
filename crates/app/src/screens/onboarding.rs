//! First-run onboarding. STUB: heading and Back.

use tana_kit::{Align, Rect, Ui};

use crate::action::Action;
use crate::state::AppState;
use crate::theme::*;

#[derive(Default)]
pub struct State {}

pub fn ui(ui: &mut Ui, st: &mut AppState, _out: &mut Vec<Action>) {
    let c = st.content;
    let col = Rect::new(c.x + (c.w - 480.0) / 2.0, c.y + c.h * 0.25, 480.0, 36.0);
    ui.text(col, "Where is your anime?", &PAGE_TITLE.s, TEXT, Align::Left);
    ui.text(Rect::new(col.x, col.y + 48.0, 480.0, 24.0), "Onboarding: not built yet.", &BODY.s, TEXT_2, Align::Left);
}
