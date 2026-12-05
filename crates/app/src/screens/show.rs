//! Show page. STUB: heading and Back.

use tana_kit::Ui;

use super::stub_page;
use crate::action::Action;
use crate::state::{AppState, Route};

#[derive(Default)]
pub struct State {}

pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let Route::Show(key) = st.route.clone() else { return };
    let title = st.show(&key).map(|s| s.title.clone()).unwrap_or_default();
    stub_page(ui, st, out, &title, "Show page: not built yet.");
}
