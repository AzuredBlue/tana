//! Show settings sheet. STUB: the sheet frame with a heading.

use tana_kit::{Align, Ui};

use super::sheet_frame;
use crate::action::Action;
use crate::state::AppState;
use crate::theme::*;

#[derive(Default)]
pub struct State {}

pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let body = sheet_frame(ui, st, out, "Show settings");
    ui.text(body.inset_xy(24.0, 24.0).split_top(24.0).0, "Not built yet.", &BODY.s, TEXT_2, Align::Left);
}
