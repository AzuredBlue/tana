//! Library grid. STUB: heading and Back. `card::grid` already draws a
//! justified grid of cards; the sort menu, sections and filtering are still to do.

use tana_kit::Ui;

use super::stub_page;
use crate::action::Action;
use crate::state::{AppState, Route};

#[derive(Default)]
pub struct State {}

pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let Route::Library(name) = st.route.clone() else { return };
    stub_page(ui, st, out, &name, "Library grid: not built yet.");
}
