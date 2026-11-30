//! The poster card for one show. A plain function: the caller owns the hover state and decides
//! what the four actions do.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, AnyElement, App, BoxShadow, Div, ElementId, Entity,
    InteractiveElement, IntoElement, MouseButton, ObjectFit, ParentElement, Pixels, SharedString,
    StatefulInteractiveElement, Styled, StyledImage, Window, div, ease_out_quint, img, point, px,
    svg,
};
use gpui::prelude::FluentBuilder as _;
use tana_core::library::{Show, ShowKey};

use crate::assets::{
    ICON_CHECK, ICON_FOLDER, ICON_GEAR, ICON_LINK, ICON_LIST, ICON_PLAY, ICON_SLIDERS,
};
use crate::theme;
use crate::ui::image_cache::LruImageCache;
use crate::ui::widgets::{button_primary, tip};

pub type CardAction = Rc<dyn Fn(&ShowKey, &mut Window, &mut App)>;

/// What the card can ask for. Cheap to clone.
#[derive(Clone)]
pub struct CardHandlers {
    /// Click on the poster or caption: open the show page.
    pub on_open: CardAction,
    /// Play button: play the next episode (never opens the page).
    pub on_play: CardAction,
    /// Menu entry "Show settings": open the show's settings sheet.
    pub on_settings: CardAction,
    /// Gear button: open the card's menu.
    pub on_menu: CardAction,
    /// Click outside the menu, or any entry: close it.
    pub on_menu_close: CardAction,
    /// Menu entry "Open folder": the show's folder in the file manager.
    pub on_open_folder: CardAction,
    /// Menu entry "Mark episode N watched".
    pub on_mark_next: CardAction,
    /// "Link folder" on a greyed card: open settings at the folder section.
    pub on_link_folder: CardAction,
    /// Pointer entered (`true`) or left (`false`) the card.
    pub on_hover: HoverAction,
}

pub type HoverAction = Rc<dyn Fn(&ShowKey, bool, &mut Window, &mut App)>;

/// Height of the caption under the poster: padding, one meta line, two title lines, padding.
pub const CAPTION_HEIGHT: f32 = 10.0 + 16.0 + 2.0 + 40.0 + 8.0;

/// Hover controls fade in over this long; the title colour eases over the same time.
const HOVER_FADE: Duration = Duration::from_millis(120);

/// The poster file for a show, if it exists on disk.
pub fn poster_path(show: &Show) -> Option<PathBuf> {
    show.poster.clone().filter(|p| p.exists())
}

/// The left caption line.
fn next_action(show: &Show) -> String {
    if show.is_greyed() {
        return "No folder linked".into();
    }
    if show.media.is_none() {
        return "Not matched".into();
    }
    if let Some(ep) = show.next_episode {
        // The downloaded count rides in the caption (kisetsu has no badge on the poster).
        return match show.unwatched_downloaded {
            0 | 1 => format!("Episode {ep} next"),
            n => format!("Episode {ep} next, {n} ready"),
        };
    }
    if let Some(ep) = show.next_missing() {
        return format!("Episode {ep} not downloaded");
    }
    if let Some((ep, at)) = show.media.as_ref().and_then(|m| m.next_airing) {
        let secs = at - tana_core::model::now();
        if secs > 0 {
            return match secs / 3600 {
                0..=23 => format!("Episode {ep} airs in {} h", (secs / 3600).max(1)),
                24..=47 => format!("Episode {ep} airs tomorrow"),
                h => format!("Episode {ep} airs in {} days", h / 24),
            };
        }
    }
    "Up to date".into()
}

fn progress_text(show: &Show) -> String {
    if show.is_greyed() {
        return String::new();
    }
    match show.total_episodes {
        Some(total) => format!("{}/{}", show.progress, total),
        None if show.progress > 0 => show.progress.to_string(),
        None => String::new(),
    }
}

/// Typographic poster, as kisetsu's: the accent over a dark ground, the name centred in the
/// accent's soft tone.
pub fn placeholder(title: SharedString) -> Div {
    div()
        .size_full()
        .bg(theme::placeholder_ground())
        .rounded(theme::RADIUS_POSTER)
        .p(px(12.))
        .flex()
        .items_center()
        .justify_center()
        .overflow_hidden()
        .child(
            div()
                .w_full()
                .text_center()
                .font_weight(gpui::FontWeight::SEMIBOLD)
                .text_size(px(22.))
                .line_height(px(27.))
                .text_color(theme::fuji_soft())
                .child(title),
        )
}

/// One round button of the card's menu: no text, the label is its tooltip. Runs `action` after
/// closing the menu.
fn menu_button(
    id: &'static str,
    icon: &'static str,
    label: impl Into<SharedString>,
    key: &ShowKey,
    handlers: &CardHandlers,
    action: &CardAction,
) -> AnyElement {
    let (key, action, close) = (key.clone(), action.clone(), handlers.on_menu_close.clone());
    div()
        .id(id)
        .size(px(34.))
        .flex()
        .flex_none()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(theme::button_on_art())
        .shadow(on_art_shadow())
        .cursor_pointer()
        .hover(|s| s.bg(theme::button_on_art_hover()))
        .tooltip(tip(label))
        .child(svg().path(icon).size(px(16.)).text_color(theme::washi()))
        .on_click(move |_, window, cx| {
            cx.stop_propagation();
            close(&key, window, cx);
            action(&key, window, cx);
        })
        .into_any_element()
}

/// Soft lift under the round buttons drawn over the art (`0 2px 8px` at 45% black).
fn on_art_shadow() -> Vec<BoxShadow> {
    vec![BoxShadow {
        color: gpui::black().opacity(0.45),
        offset: point(px(0.), px(2.)),
        blur_radius: px(8.),
        spread_radius: px(0.),
    }]
}

/// The menu opened by the gear: round icon buttons stacked under it along the poster's right
/// edge, the way AniList stacks its card buttons. Icons only; each has its label as a tooltip.
fn menu_stack(show: &Show, handlers: &CardHandlers) -> AnyElement {
    let key = &show.key;
    let mut buttons: Vec<AnyElement> = Vec::new();
    if show.is_greyed() {
        buttons.push(menu_button("m-link", ICON_LINK, "Link folder", key, handlers, &handlers.on_link_folder));
    } else {
        buttons.push(menu_button("m-page", ICON_LIST, "Folder view", key, handlers, &handlers.on_open));
    }
    buttons.push(menu_button("m-settings", ICON_SLIDERS, "Show settings", key, handlers, &handlers.on_settings));
    if show.folder.is_some() {
        buttons.push(menu_button("m-folder", ICON_FOLDER, "Open folder", key, handlers, &handlers.on_open_folder));
    }
    if let Some(ep) = show.next_episode {
        buttons.push(menu_button(
            "m-watched",
            ICON_CHECK,
            format!("Mark episode {ep} watched"),
            key,
            handlers,
            &handlers.on_mark_next,
        ));
    }
    div()
        .flex()
        .flex_col()
        .items_center()
        .gap(px(8.))
        .children(buttons)
        .with_animation("menu-fade", Animation::new(HOVER_FADE), |el, delta| el.opacity(delta))
        .into_any_element()
}

pub fn poster_card(
    show: &Show,
    width: Pixels,
    hovered: bool,
    menu_open: bool,
    handlers: &CardHandlers,
    images: &Entity<LruImageCache>,
) -> impl IntoElement {
    // The controls stay while the menu is open, even with the pointer over the menu.
    let hovered = hovered || menu_open;
    let key = show.key.clone();
    let greyed = show.is_greyed();
    let title: SharedString = show.title.clone().into();
    let poster_h = width * 1.5;

    let mut hasher = std::hash::DefaultHasher::new();
    std::hash::Hash::hash(&key, &mut hasher);
    let id = ElementId::from(("card", std::hash::Hasher::finish(&hasher) as usize));

    // Art: the poster file, else the typographic placeholder.
    let art: gpui::AnyElement = match poster_path(show) {
        Some(path) => {
            let fallback_title = title.clone();
            img(path)
                .image_cache(images)
                .size_full()
                .object_fit(ObjectFit::Cover)
                .rounded(theme::RADIUS_POSTER)
                .grayscale(greyed)
                .with_fallback(move || placeholder(fallback_title.clone()).into_any_element())
                .into_any_element()
        }
        None => placeholder(title.clone()).into_any_element(),
    };

    let mut poster = div()
        .id("poster")
        .relative()
        .size_full()
        .child(
            div()
                .absolute()
                .inset_0()
                .bg(theme::kon())
                .rounded(theme::RADIUS_POSTER)
                // `cover` paints the image past its box; the clip keeps the 2:3 frame.
                .overflow_hidden()
                // Kisetsu's resting shadow in place of a border.
                .shadow(vec![
                    BoxShadow {
                        color: gpui::black().opacity(0.4),
                        offset: point(px(0.), px(10.)),
                        blur_radius: px(24.),
                        spread_radius: px(0.),
                    },
                    BoxShadow {
                        color: gpui::black().opacity(0.25),
                        offset: point(px(0.), px(2.)),
                        blur_radius: px(4.),
                        spread_radius: px(0.),
                    },
                ])
                // Greyed: 45% opacity (the image itself is drawn in grayscale).
                .when(greyed, |d| d.opacity(0.45))
                .child(art),
        );

    if hovered {
        // The controls are only built while hovered, so the fade starts each time the pointer
        // enters and costs nothing once it has finished.
        let mut controls = div().absolute().inset_0();
        let menu_key = key.clone();
        let on_menu = handlers.on_menu.clone();
        let on_menu_close = handlers.on_menu_close.clone();
        let gear = div()
            .id("settings")
            .size(px(34.))
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .rounded_full()
            .bg(theme::button_on_art())
            .shadow(on_art_shadow())
            .cursor_pointer()
            .hover(|s| s.bg(theme::button_on_art_hover()))
            .child(svg().path(ICON_GEAR).size(px(16.)).text_color(theme::washi()))
            .on_click(move |_, window, cx| {
                cx.stop_propagation();
                if menu_open {
                    on_menu_close(&menu_key, window, cx);
                } else {
                    on_menu(&menu_key, window, cx);
                }
            });
        // The gear and, when open, its menu stacked under it. A press anywhere else closes it.
        let close_key = key.clone();
        let close = handlers.on_menu_close.clone();
        controls = controls.child(
            div()
                .id("card-actions")
                .absolute()
                .top(px(8.))
                .right(px(8.))
                .flex()
                .flex_col()
                .items_center()
                .gap(px(8.))
                .when(menu_open, |d| {
                    d.on_mouse_down_out(move |_, window, cx| close(&close_key, window, cx))
                })
                // A press on the gear or the menu must not reach the poster and the card. Both
                // would take it as the start of their own click, and the card's hover listener
                // reports "not hovered" while one is pending: the first mouse move during the
                // press then hid these controls, and the release landed on the poster (play).
                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                .child(gear)
                .children(menu_open.then(|| menu_stack(show, handlers))),
        );

        if greyed {
            let link_key = key.clone();
            let on_link = handlers.on_link_folder.clone();
            controls = controls.child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    button_primary("link-folder", "Link folder", None)
                        // Same as the gear: the press stays off the card.
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .on_click(move |_, window, cx| {
                            cx.stop_propagation();
                            on_link(&link_key, window, cx);
                        }),
                ),
            );
        } else if show.next_episode.is_some() {
            // A big translucent circle in the middle of the poster; the caption says which
            // episode it plays. It only shows the target: a click anywhere on the poster plays
            // (the poster's own handler below).
            controls = controls.child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    div()
                        .id("play")
                        .size(px(56.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded_full()
                        .bg(theme::button_on_art())
                        .shadow(on_art_shadow())
                        .cursor_pointer()
                        .hover(|s| s.bg(theme::button_on_art_hover()))
                        // Nudged right 2 px: a triangle's weight sits left of its box centre.
                        .child(
                            div().pl(px(4.)).child(
                                svg().path(ICON_PLAY).size(px(24.)).text_color(theme::washi()),
                            ),
                        ),
                ),
            );
        }
        poster = poster.child(controls.with_animation(
            "controls-fade",
            Animation::new(HOVER_FADE),
            |el, delta| el.opacity(delta),
        ));
    }

    // Caption: meta line first, title below. On hover only the title takes a tint of the show's
    // colour (AniList style) and the meta line brightens one step; nothing moves. Both colours
    // ease in; leaving snaps back.
    let cover = show.media.as_ref().and_then(|m| m.cover_color.as_deref());
    let title_rest = if greyed { theme::nezumi() } else { theme::washi() };
    let title_tint = theme::show_tint(cover);
    let title_el = div()
        .h(px(40.))
        .overflow_hidden()
        .line_clamp(2)
        .text_size(theme::TEXT_CARD_TITLE)
        .line_height(px(20.))
        .font_weight(gpui::FontWeight::MEDIUM)
        .text_color(title_rest)
        .child(title);
    let title_el: gpui::AnyElement = if hovered {
        title_el
            .with_animation(
                "title-tint",
                Animation::new(HOVER_FADE).with_easing(ease_out_quint()),
                move |el, delta| el.text_color(theme::mix(title_rest, title_tint, delta)),
            )
            .into_any_element()
    } else {
        title_el.into_any_element()
    };
    let meta = div()
        .h(px(16.))
        .flex()
        .items_center()
        .justify_between()
        .gap(px(8.))
        .text_size(theme::TEXT_META)
        .line_height(px(16.))
        .text_color(theme::nezumi())
        .child(div().min_w_0().truncate().child(next_action(show)))
        .child(
            div()
                .flex_none()
                .font(theme::tabular(gpui::FontWeight::NORMAL))
                .child(progress_text(show)),
        );
    let meta: gpui::AnyElement = if hovered {
        meta.with_animation(
            "meta-brighten",
            Animation::new(HOVER_FADE).with_easing(ease_out_quint()),
            |el, delta| el.text_color(theme::mix(theme::nezumi(), theme::nezumi_light(), delta)),
        )
        .into_any_element()
    } else {
        meta.into_any_element()
    };
    let caption = div()
        .h(px(CAPTION_HEIGHT))
        .px(px(2.))
        .pt(px(10.))
        .pb(px(8.))
        .flex()
        .flex_col()
        .gap(px(2.))
        .child(meta)
        .child(title_el);

    let open_key = key.clone();
    let on_open = handlers.on_open.clone();
    // A click anywhere on the poster plays the next episode. Without one to play (greyed, or up
    // to date) it falls through to the card and opens the show page, as the caption does.
    let poster = if !greyed && show.next_episode.is_some() {
        let play_key = key.clone();
        let on_play = handlers.on_play.clone();
        poster.on_click(move |_, window, cx| {
            cx.stop_propagation();
            on_play(&play_key, window, cx);
        })
    } else {
        poster
    };
    let hover_key = key;
    let on_hover = handlers.on_hover.clone();
    div()
        .id(id)
        .w(width)
        .flex_none()
        .cursor_pointer()
        .child(
            div()
                .relative()
                .w(width)
                .h(poster_h)
                .child(poster),
        )
        .child(caption)
        .on_hover(move |hovered, window, cx| on_hover(&hover_key, *hovered, window, cx))
        .on_click(move |_, window, cx| on_open(&open_key, window, cx))
}
