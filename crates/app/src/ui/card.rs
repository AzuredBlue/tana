//! The poster card for one show. A plain function: the caller owns the hover state and decides
//! what the four actions do.

use std::path::PathBuf;
use std::rc::Rc;
use std::time::Duration;

use gpui::{
    Animation, AnimationExt, App, BoxShadow, Div, ElementId, InteractiveElement, IntoElement,
    ObjectFit, ParentElement, Pixels, SharedString, StatefulInteractiveElement, Styled,
    StyledImage, Window, div, ease_out_quint, img, point, px, svg,
};
use gpui::prelude::FluentBuilder as _;
use tana_core::library::{Show, ShowKey};

use crate::assets::{ICON_GEAR, ICON_PLAY};
use crate::theme;
use crate::ui::widgets::button_primary;

pub type CardAction = Rc<dyn Fn(&ShowKey, &mut Window, &mut App)>;

/// What the card can ask for. Cheap to clone.
#[derive(Clone)]
pub struct CardHandlers {
    /// Click on the poster or caption: open the show page.
    pub on_open: CardAction,
    /// Play button: play the next episode (never opens the page).
    pub on_play: CardAction,
    /// Gear button: open the show's settings.
    pub on_settings: CardAction,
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
        return format!("Episode {ep} next");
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

pub fn poster_card(show: &Show, width: Pixels, hovered: bool, handlers: &CardHandlers) -> impl IntoElement {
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

    if show.unwatched_downloaded > 0 {
        poster = poster.child(
            div()
                .absolute()
                .top_0()
                .left_0()
                .min_w(px(26.))
                .h(px(26.))
                .px(px(8.))
                .flex()
                .items_center()
                .justify_center()
                .rounded_tl(theme::RADIUS_POSTER)
                .rounded_br(theme::RADIUS_POSTER)
                .bg(theme::fuji())
                .text_color(theme::ink())
                .text_size(theme::TEXT_SECONDARY)
                .font(theme::tabular(gpui::FontWeight::SEMIBOLD))
                .child(show.unwatched_downloaded.to_string()),
        );
    }

    if hovered {
        // The controls are only built while hovered, so the fade starts each time the pointer
        // enters and costs nothing once it has finished.
        let mut controls = div().absolute().inset_0();
        let settings_key = key.clone();
        let on_settings = handlers.on_settings.clone();
        controls = controls.child(
            div()
                .id("settings")
                .absolute()
                .top(px(8.))
                .right(px(8.))
                .size(px(32.))
                .flex()
                .items_center()
                .justify_center()
                .rounded(theme::RADIUS_CONTROL)
                .bg(theme::ai().opacity(0.72))
                .cursor_pointer()
                .hover(|s| s.bg(theme::ai().opacity(0.94)))
                .child(svg().path(ICON_GEAR).size(px(16.)).text_color(theme::washi()))
                .on_click(move |_, window, cx| {
                    cx.stop_propagation();
                    on_settings(&settings_key, window, cx);
                }),
        );

        if greyed {
            let link_key = key.clone();
            let on_link = handlers.on_link_folder.clone();
            controls = controls.child(
                div().absolute().inset_0().flex().items_center().justify_center().child(
                    button_primary("link-folder", "Link folder", None).on_click(
                        move |_, window, cx| {
                            cx.stop_propagation();
                            on_link(&link_key, window, cx);
                        },
                    ),
                ),
            );
        } else if let Some(ep) = show.next_episode {
            let play_key = key.clone();
            let on_play = handlers.on_play.clone();
            controls = controls.child(
                div()
                    .id("play")
                    .absolute()
                    .bottom(px(8.))
                    .right(px(8.))
                    .h(px(32.))
                    .pl(px(10.))
                    .pr(px(12.))
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .rounded(theme::RADIUS_CONTROL)
                    .bg(theme::fuji())
                    .text_color(theme::ink())
                    .text_size(theme::TEXT_BODY)
                    .font(theme::tabular(gpui::FontWeight::SEMIBOLD))
                    .cursor_pointer()
                    .hover(|s| s.bg(theme::fuji_soft()))
                    .child(svg().path(ICON_PLAY).size(px(12.)).text_color(theme::ink()))
                    .child(ep.to_string())
                    .on_click(move |_, window, cx| {
                        cx.stop_propagation();
                        on_play(&play_key, window, cx);
                    }),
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
    let hover_key = key;
    let on_hover = handlers.on_hover.clone();
    div()
        .id(id)
        .w(width)
        .flex_none()
        .cursor_pointer()
        .child(div().relative().w(width).h(poster_h).child(poster))
        .child(caption)
        .on_hover(move |hovered, window, cx| on_hover(&hover_key, *hovered, window, cx))
        .on_click(move |_, window, cx| on_open(&open_key, window, cx))
}
