//! The shelf: sections (a heading with a quiet count) holding rows of poster cards, in one
//! virtualised scroll, plus the empty states.

use std::rc::Rc;
use std::sync::Arc;

use gpui::{
    AnyElement, Entity, IntoElement, ListState, ParentElement, Pixels, SharedString, Styled, div, list,
    px,
};
use tana_core::library::{Shelf, ShelfSection, ShowKey};

use crate::theme;
use crate::ui::card::{CAPTION_HEIGHT, CardHandlers, poster_card};
use crate::ui::image_cache::LruImageCache;
use crate::ui::smooth_scroll::{SmoothScroll, list_scroller};

const GAP_X: f32 = 24.0;
const GAP_Y: f32 = 20.0;
const WIDE_WINDOW: f32 = 1024.0;
const CARD_WIDE: f32 = 215.0;
const CARD_NARROW: f32 = 150.0;
const HEADING_HEIGHT: f32 = 44.0;

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct GridLayout {
    pub columns: usize,
    pub card_width: Pixels,
}

/// Columns that fit the window at about 215 px a card (150 px below 1024 px of width), with 32 px
/// gutters and 24 px gaps. The cards stretch a little so each row fills the width.
pub fn grid_layout(window_width: Pixels) -> GridLayout {
    let target = if f32::from(window_width) >= WIDE_WINDOW { CARD_WIDE } else { CARD_NARROW };
    let gutter: f32 = theme::GUTTER.into();
    let available = (f32::from(window_width) - 2.0 * gutter).max(target);
    let columns = (((available + GAP_X) / (target + GAP_X)).floor() as usize).max(1);
    let card_width = (available - GAP_X * (columns as f32 - 1.0)) / columns as f32;
    GridLayout { columns, card_width: px(card_width) }
}

/// How far past the viewport the list renders rows (so scrolling never shows blanks).
const LIST_OVERDRAW: f32 = 300.0;

/// Posters worth keeping decoded: the rows the list renders (viewport plus overdraw both sides)
/// plus one spare row. Never fewer than the rows drawn, or posters would be dropped and decoded
/// again every frame.
pub fn poster_cache_capacity(viewport: gpui::Size<Pixels>) -> usize {
    let layout = grid_layout(viewport.width);
    let row = f32::from(layout.card_width) * 1.5 + CAPTION_HEIGHT + GAP_Y;
    let rows = ((f32::from(viewport.height) + 2.0 * LIST_OVERDRAW) / row).ceil() as usize + 1;
    (layout.columns * (rows + 1)).max(24)
}

/// One list item: a section heading, or a row of cards (indices into `Shelf::shows`).
#[derive(Clone, Debug, PartialEq)]
pub enum ShelfItem {
    Heading { title: SharedString, count: usize },
    Cards(Vec<usize>),
}

/// Flattens sections (title, show indices) into list items, `columns` cards to a row. Empty
/// sections are dropped.
pub fn build_items(sections: Vec<(ShelfSection, Vec<usize>)>, columns: usize) -> Vec<ShelfItem> {
    let mut items = Vec::new();
    for (section, indices) in sections {
        if indices.is_empty() {
            continue;
        }
        items.push(ShelfItem::Heading { title: section.title().into(), count: indices.len() });
        items.extend(indices.chunks(columns).map(|row| ShelfItem::Cards(row.to_vec())));
    }
    items
}

/// A fresh list state sized for `items`. Call `reset` on it when the items change shape.
pub fn new_list_state(item_count: usize) -> ListState {
    ListState::new(item_count, gpui::ListAlignment::Top, px(LIST_OVERDRAW))
}

/// The scrolling list. `hovered` is the card showing its controls, `menu` the one with its menu
/// open.
pub fn shelf_list(
    state: ListState,
    items: Rc<Vec<ShelfItem>>,
    shelf: Arc<Shelf>,
    layout: GridLayout,
    hovered: Option<ShowKey>,
    menu: Option<ShowKey>,
    handlers: CardHandlers,
    images: Entity<LruImageCache>,
    smooth: &SmoothScroll,
) -> impl IntoElement {
    let card_width = layout.card_width;
    let card_height = card_width * 1.5 + px(CAPTION_HEIGHT);
    let wheel = smooth.element(list_scroller(&state));
    let list = list(state, move |ix, _window, _cx| match &items[ix] {
        ShelfItem::Heading { title, count } => div()
            .h(px(HEADING_HEIGHT))
            .px(theme::GUTTER)
            .flex()
            .items_end()
            .pb(px(8.))
            .gap(px(8.))
            .child(
                div()
                    .text_size(theme::TEXT_SECTION)
                    .line_height(px(26.))
                    .font_weight(gpui::FontWeight::SEMIBOLD)
                    .child(title.clone()),
            )
            .child(
                div()
                    .text_size(theme::TEXT_BODY)
                    .line_height(px(24.))
                    .text_color(theme::nezumi())
                    .child(count.to_string()),
            )
            .into_any_element(),
        ShelfItem::Cards(row) => div()
            .h(card_height + px(GAP_Y))
            .px(theme::GUTTER)
            .flex()
            .items_start()
            .gap(px(GAP_X))
            .children(row.iter().map(|&i| {
                let show = &shelf.shows[i];
                let is_hovered = hovered.as_ref() == Some(&show.key);
                let menu_open = menu.as_ref() == Some(&show.key);
                poster_card(show, card_width, is_hovered, menu_open, &handlers, &images)
            }))
            .into_any_element(),
    })
    .size_full();
    div().relative().size_full().child(wheel).child(list)
}

/// A message in the shelf area, with an optional action below it.
pub fn empty_state(message: impl IntoElement, action: Option<AnyElement>) -> impl IntoElement {
    div()
        .size_full()
        .flex()
        .flex_col()
        .items_center()
        .justify_center()
        .gap(px(16.))
        .child(
            div()
                .max_w(px(420.))
                .text_center()
                .text_size(theme::TEXT_SECTION)
                .line_height(px(28.))
                .text_color(theme::nezumi())
                .child(message),
        )
        .children(action)
}
