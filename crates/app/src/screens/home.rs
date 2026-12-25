//! Home, built around its purpose: the show to continue first, as a hero
//! with one obvious Play, then rows to switch to another show. Or the filter's results grid.

use std::collections::HashMap;

use tana_core::library::{Shelf, Show};
use crate::clock::now;
use tana_kit::hct::{scheme_dark, tinted};
use tana_kit::ui::id;
use tana_kit::{Align, Button, ButtonSize, ButtonVariant, Color, Cursor, HScroll, Icon, IconButton, IconVariant, ImageCache, Motion, Palette, Rect, Scroll, Source, Ui, Variant, ty};

use super::card;
use crate::action::Action;
use crate::libraries::CONTINUE;
use crate::state::{AppState, CardMenu, Route};
use crate::theme::*;

#[derive(Default)]
pub struct State {
    pub scroll: Scroll,
    /// Row scroll positions by row key; kept while the app runs.
    pub rows: HashMap<u32, HScroll>,
    search: Option<Search>,
    /// The hero's decoded banner: its cache key and the size it was decoded at.
    banner: Option<(u64, (u32, u32))>,
    /// The hero was drawn without its banner: the picture fades in when it arrives.
    banner_late: bool,
}

impl State {
    /// Home was left: free the hero's banner.
    pub fn drop_banner(&mut self, images: Option<&mut ImageCache>) {
        if let (Some((key, _)), Some(c)) = (self.banner.take(), images) {
            c.remove(key);
        }
    }
}

struct Search {
    generation: u64,
    query: String,
    hits: Vec<usize>,
}

thread_local! {
    static HERO_FADE: std::cell::Cell<Option<SeedFade>> = const { std::cell::Cell::new(None) };
}

const STEP: f32 = CARD_W + CARD_GAP;
/// The continue hero: poster 270 plus 16 above and below.
const HERO_H: f32 = 302.0;
const HERO_PAD: f32 = 16.0;
/// From the hero's poster to its text, and from the text to the picture.
const TEXT_GAP: f32 = 28.0;
const PICTURE_GAP: f32 = 24.0;
/// The narrowest text column beside which the hero still shows the banner.
const TEXT_MIN_W: f32 = 420.0;
/// Cache keys of the hero's banner: apart from posters (AniList ids), the show page's banners
/// (bit 40) and the show settings' thumbnails (bit 41).
const HERO_BANNER_KEY: u64 = 1 << 42;

/// Asks for the banner of the hero that shows `show` in a page `page_w` wide, before the first
/// frame, so that it is there with the posters instead of fading in after them.
pub fn prefetch_banner(home: &mut State, cache: &mut ImageCache, show: &Show, page_w: f32, scale: f32) {
    let (Some(media), Some(path), Some(width)) = (&show.media, &show.banner, banner_width(page_w - 2.0 * GUTTER)) else { return };
    let size = banner_px(width, scale);
    let key = HERO_BANNER_KEY | media.id as u64;
    home.banner = Some((key, size));
    cache.request(key, Source::Thumbed(path.clone()), size.0, size.1);
}

/// The size in device pixels the hero's banner is decoded at.
fn banner_px(width: f32, scale: f32) -> (u32, u32) {
    ((width * scale).round() as u32, (CARD_H * scale).round() as u32)
}

/// The width of the banner picture in a hero `hero_w` wide, or none when the text column would
/// be left too narrow. In steps of 8, so a window drag does not decode on every frame.
fn banner_width(hero_w: f32) -> Option<f32> {
    let w = (hero_w * 0.38 / 8.0).floor() * 8.0;
    (hero_w - 2.0 * HERO_PAD - CARD_W - TEXT_GAP - PICTURE_GAP - w >= TEXT_MIN_W).then_some(w)
}

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let view = st.content;
    let shelf = st.shelf.clone();
    let filter = st.filter.text().trim();
    let search = match st.home.search.take() {
        _ if filter.is_empty() => None,
        Some(s) if s.generation == st.shelf_gen && s.query == filter => Some(s),
        _ => {
            let matches = AppState::title_filter(filter);
            let hits = (0..shelf.shows.len()).filter(|&i| matches(&shelf.shows[i])).collect();
            Some(Search { generation: st.shelf_gen, query: filter.to_owned(), hits })
        }
    };
    if shelf.shows.is_empty() {
        if shelf.provisional || st.status.syncing {
            card::skeleton_rows(ui, view, 2);
        } else {
            empty_state(ui, st, out, view);
        }
        return;
    }
    let all_rows = std::mem::take(&mut st.rows);
    let hero = all_rows.iter().find(|r| r.key == CONTINUE).and_then(|r| r.shows.first().copied());
    let rows: Vec<&crate::libraries::HomeRow> = all_rows.iter().filter(|r| r.key != CONTINUE).collect();
    let mut scroll = std::mem::take(&mut st.home.scroll);
    let mut hs = std::mem::take(&mut st.home.rows);
    let page = ((view.w - 2.0 * GUTTER) / STEP).floor().max(1.0) * STEP;
    let cols = (view.w / STEP).ceil() as usize + 2;
    let rows_in_view = ((view.h + CARD_TOTAL_H) / (CARD_TOTAL_H + 80.0)).ceil() as usize;
    if search.is_none() {
        let picture = hero.and(banner_width(view.w - 2.0 * GUTTER)).map_or(0.0, |w| w * CARD_H * st.scale * st.scale * 4.0);
        card::set_budget(st, cols * rows_in_view + 1, picture as usize);
    }

    ui.vscroll_inset(id("home-scroll", 0), view, PANE_RADIUS, &mut scroll, |ui, y0| {
        let w = view.w;
        let mut y = y0 + 20.0;
        if let Some(Search { query: filter, hits, .. }) = &search {
            let b = ui.tx.baseline_in(y, PAGE_TITLE.lh, &PAGE_TITLE.s);
            let tw = ui.tx.draw_ellipsis(ui.p, &format!("Results for \u{201c}{filter}\u{201d}"), GUTTER, b, w - 160.0, &PAGE_TITLE.s, on_surface());
            let count = if hits.len() == shelf.shows.len() { hits.len().to_string() } else { format!("{} of {}", hits.len(), shelf.shows.len()) };
            ui.tx.draw(ui.p, &count, GUTTER + tw + 12.0, b, &ROW_COUNT.s, on_surface_variant());
            y += PAGE_TITLE.lh + 20.0;
            if hits.is_empty() {
                let msg = Rect::new(0.0, y + 80.0, w, 24.0);
                ui.text(msg, &format!("No shows match \u{201c}{filter}\u{201d}."), &BODY.s, on_surface_variant(), Align::Center);
                let btn = Button::new(id("clear-filter", 0), "Clear filter").variant(ButtonVariant::Filled).size(ButtonSize::S);
                let bw = btn.width(ui);
                if btn.show(ui, Rect::new((w - bw) / 2.0, y + 124.0, bw, 40.0)).clicked {
                    st.filter.clear();
                }
                return y + 200.0 - y0;
            }
            return y + card::grid(ui, st, out, &shelf, hits, 0, (y, w)) + 32.0 - y0;
        }

        y = missing_notice(ui, st, out, y, w);
        if let Some(idx) = hero {
            hero_slot(ui, st, out, &shelf, idx, Rect::new(GUTTER, y, w - 2.0 * GUTTER, HERO_H));
            y += HERO_H + 16.0;
        } else if !rows.iter().any(|r| r.key == 1 || r.key == 2) {
            ui.text(Rect::new(GUTTER, y, w - 2.0 * GUTTER, 24.0), "You're all caught up.", &BODY.s, on_surface_variant(), Align::Left);
            y += 24.0 + 24.0;
        }
        let mut row_ys: Vec<f32> = Vec::new();
        for (ri, row) in rows.iter().enumerate() {
            let n = row.shows.len();
            let content_w = 2.0 * GUTTER + n as f32 * STEP - CARD_GAP;
            let overflow = content_w > w + 0.5;
            let s = hs.entry(row.key).or_default();
            s.content = content_w;
            s.view = w;

            // header: heading and count share a baseline; See all and the arrows sit at the right
            let b = ui.tx.baseline_in(y, 40.0, &ROW_HEADING.s);
            let tw = ui.tx.draw_ellipsis(ui.p, &row.title, GUTTER, b, w - 2.0 * GUTTER - 260.0, &ROW_HEADING.s, primary());
            ui.tx.draw(ui.p, &n.to_string(), GUTTER + tw + 10.0, b, &ROW_COUNT.s, on_surface_variant());
            let mut right = w - GUTTER;
            if overflow {
                ui.arrows(row.key, right, y + 4.0, s, page);
                right -= 72.0 + 8.0;
            }
            if let Some(lib) = &row.see_all {
                let btn = Button::new(id("see-all", row.key), "See all").variant(ButtonVariant::Text).size(ButtonSize::XS);
                let bw = btn.width(ui);
                if btn.show(ui, Rect::new(right - bw, y + 4.0, bw, 32.0)).clicked {
                    out.push(Action::Nav(Route::Library(lib.clone())));
                }
            }
            y += 40.0 + 8.0;

            let cards_y = y;
            row_ys.push(cards_y);
            // a little taller than the cards, so the focus ring is not cut off
            ui.hscroll(id("row-scroll", row.key), Rect::new(0.0, cards_y - 8.0, w, CARD_TOTAL_H + 16.0), s, content_w, |ui, origin| {
                let first = ((-origin.x - GUTTER - CARD_W - STEP) / STEP).ceil() as usize;
                let end = ((w - origin.x - GUTTER + STEP) / STEP).ceil() as usize;
                for (i, &idx) in row.shows.iter().enumerate().take(end).skip(first) {
                    let x = origin.x + GUTTER + i as f32 * STEP;
                    if card::near(ui, Rect::new(x, cards_y, CARD_W, CARD_TOTAL_H), STEP, 0.0) {
                        card::card(ui, st, out, &shelf, idx, ri as u32, (x, cards_y));
                    }
                }
            });
            y += CARD_TOTAL_H + 24.0;
        }
        // arrows move the focus between the cards of the rows
        if ui.arrow_pending() && let Some(at) = rows.iter().enumerate().find_map(|(ri, row)| {
            row.shows.iter().position(|&idx| ui.is_focused(card::card_id(ri as u32, idx))).map(|pos| (ri, pos))
        }) {
            let lens: Vec<usize> = rows.iter().map(|r| r.shows.len()).collect();
            if let Some((tr, tpos)) = card::arrow_move(ui, at, &lens) {
                ui.focus_by_key(card::card_id(tr as u32, rows[tr].shows[tpos]));
                // the target row scrolls so the card is inside the gutters
                let s = hs.entry(rows[tr].key).or_default();
                let left = GUTTER + tpos as f32 * STEP;
                if left < s.target + GUTTER {
                    s.to(left - GUTTER);
                } else if left + CARD_W > s.target + w - GUTTER {
                    s.to(left + CARD_W + GUTTER - w);
                }
                ui.scroll_into_view(Rect::new(0.0, row_ys[tr] - 16.0, w, CARD_TOTAL_H + 32.0));
            }
        }
        y - y0
    });

    st.rows = all_rows;
    st.home.scroll = scroll;
    st.home.rows = hs;
    st.home.search = search;
}

/// Home with no shows at all: say why and what to do. Either the library folders are not there
/// (an unplugged drive), or they hold nothing tana reads as a show.
fn empty_state(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, view: Rect) {
    let dirs = &st.settings.library_dirs;
    let all_missing = !dirs.is_empty() && dirs.iter().all(|d| st.shelf.missing_dirs.contains(d));
    let (title, body) = if all_missing {
        let first = dirs.first().map(|d| super::show::tidy_path(d)).unwrap_or_default();
        ("Your anime folder isn't there", format!("{first} can't be found. Connect the drive it is on, or choose another folder in Settings."))
    } else {
        ("No shows found yet", "tana reads one folder per show inside your library folders. Add the folder your anime is saved in, or check the one you chose.".to_string())
    };
    let w = 520.0_f32.min(view.w - 2.0 * GUTTER);
    let x = view.x + (view.w - w) / 2.0;
    let mut y = view.y + view.h * 0.3;
    ui.text(Rect::new(x, y, w, PAGE_TITLE.lh), title, &PAGE_TITLE.s, on_surface(), Align::Left);
    y += PAGE_TITLE.lh + 12.0;
    let lines = ui.text_wrapped(Rect::new(x, y, w, 0.0), 4, BODY.lh, &body, &BODY.s, on_surface_variant());
    y += lines.max(1) as f32 * BODY.lh + 24.0;
    let open = Button::new(id("empty-settings", 0), "Open settings").icon(Icon::Gear).variant(ButtonVariant::Filled).size(ButtonSize::S);
    if open.show_at(ui, x, y).clicked {
        out.push(Action::Open(Route::Settings));
    }
}

/// A line over the rows while a library folder is missing (its shows are not listed).
fn missing_notice(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, y: f32, w: f32) -> f32 {
    let Some(dir) = st.shelf.missing_dirs.first() else { return y };
    let more = st.shelf.missing_dirs.len() - 1;
    let path = super::show::tidy_path(dir);
    let text = if more == 0 { format!("{path} can't be found, so its shows are not listed.") } else { format!("{path} and {more} more can't be found, so their shows are not listed.") };
    let bw = 140.0;
    let tw = ui.tx.draw_ellipsis(ui.p, &text, GUTTER, ui.tx.baseline_in(y, 32.0, &BODY.s), (w - 2.0 * GUTTER - bw).max(80.0), &BODY.s, tertiary());
    let b = Button::new(id("missing-settings", 0), "Open settings").variant(ButtonVariant::Text).size(ButtonSize::XS);
    if b.show_at(ui, GUTTER + tw + 8.0, y).clicked {
        out.push(Action::Open(Route::Settings));
    }
    y + 32.0 + 16.0
}

/// "5 hours ago", "yesterday", "3 weeks ago".
pub fn ago(secs: i64) -> String {
    let plural = |n: i64, unit: &str| format!("{n} {unit}{} ago", if n == 1 { "" } else { "s" });
    match secs.max(0) {
        0..=59 => "just now".into(),
        s @ 60..=3599 => plural(s / 60, "minute"),
        s @ 3600..=86_399 => plural(s / 3600, "hour"),
        86_400..=172_799 => "yesterday".into(),
        s @ 172_800..=1_209_599 => plural(s / 86_400, "day"),
        s @ 1_209_600..=5_183_999 => plural(s / 604_800, "week"),
        s => plural(s / 2_592_000, "month"),
    }
}

/// The hero's scheme: the show's accents over the app scheme, with a dark container tinted with
/// the show's hue as `surface_container_high` and the text roles over it. The show's colour is
/// first harmonized with the app seed, so the hero keeps the artwork's colour while sharing the
/// user's. Worked out once per seed pair (the HCT solves), then laid over the app scheme of the
/// frame.
fn hero_colours(seed: Option<u32>, base: &Palette) -> Palette {
    #[derive(Clone, Copy)]
    struct Own {
        ground: Color,
        on: Color,
        variant: Color,
        track: Color,
    }
    thread_local! {
        static LAST: std::cell::Cell<Option<((u32, u32), Own)>> = const { std::cell::Cell::new(None) };
    }
    let Some((seed, accents)) = seed.and_then(|s| cached_accents(s).map(|a| (s, a))) else {
        return *base;
    };
    let key = (seed, app_seed());
    let own = match LAST.get() {
        Some((k, o)) if k == key => o,
        _ => {
            let colour = harmonized(seed);
            let scheme = scheme_dark(colour, Variant::Expressive);
            let o = Own {
                ground: tinted(colour, 16.0, 15.0),
                on: scheme.on_surface,
                variant: scheme.on_surface_variant,
                track: tinted(colour, 20.0, 26.0),
            };
            LAST.set(Some((key, o)));
            o
        }
    };
    Palette {
        surface_container_high: own.ground,
        on_surface: own.on,
        on_surface_variant: own.variant,
        secondary_container: own.track,
        ..accents.blend_into(base, 1.0)
    }
}

/// The show's banner at the right of the hero `r`, cropped to the poster's height. The slot is
/// there as soon as the show is known to have a banner, so nothing moves when it arrives; the
/// picture fades in. Returns the slot.
fn hero_banner(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, shelf: &Shelf, show: &Show, r: Rect) -> Option<Rect> {
    let width = banner_width(r.w)?;
    let media = show.media.as_ref()?;
    let path = show.banner.as_ref().or_else(|| st.banners.get(&media.id)).cloned();
    if path.is_none() && media.banner_url.is_none() {
        return None;
    }
    let slot = Rect::new(r.right() - HERO_PAD - width, r.y + HERO_PAD, width, CARD_H);
    let Some(path) = path else {
        // the boot shelf has no addresses, so this is after the first scan
        if !shelf.provisional {
            card::want_banner(st, out, show);
        }
        return Some(slot);
    };
    let size = banner_px(slot.w, st.scale);
    let key = HERO_BANNER_KEY | media.id as u64;
    let cache = st.images.as_mut()?;
    if st.home.banner != Some((key, size))
        && let Some((old, _)) = st.home.banner.replace((key, size))
    {
        cache.remove(old);
    }
    let image = cache.get(key);
    let image_missing = image.is_none();
    if image_missing && !cache.knows(key) {
        cache.request(key, Source::Thumbed(path), size.0, size.1);
    }
    if let Some(img) = image {
        let from = if st.home.banner_late { 0.0 } else { 1.0 };
        let a = ui.animate_from(id("hero-banner", media.id as u32), from, 1.0, Motion::EFFECTS_DEFAULT).clamp(0.0, 1.0);
        ui.p.draw_image_cropped(&img, slot, [16.0; 4], a);
    }
    st.home.banner_late = image_missing;
    Some(slot)
}

/// The continue slot: the show's poster and title, where the user is, and Play for the next
/// episode as the one big action, on a container in the show's own colour.
fn hero_slot(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, shelf: &Shelf, idx: usize, r: Rect) {
    let show: &Show = &shelf.shows[idx];
    let Some(ep) = show.next_episode else { return };
    let base = ui.pal;
    // the show's colours, crossfading if they are read while home is open (no fade when the
    // hero first appears or changes show)
    let seed = card::show_seed(show);
    let target = hero_colours(seed, &base);
    let owner = card::poster_key(show).unwrap_or(idx as u64 | 1 << 40);
    let mut fade = HERO_FADE.take();
    let hc = SeedFade::step(&mut fade, ui, "hero-colours", owner, fade_key(seed), target, target);
    HERO_FADE.set(fade);
    ui.p.fill_rounded_rect(r, 28.0, hc.surface_container_high);
    let banner = hero_banner(ui, st, out, shelf, show, r);

    // the poster (the card's decoded image: nothing extra is held for the hero)
    let poster = Rect::new(r.x + HERO_PAD, r.y + HERO_PAD, CARD_W, CARD_H);
    let (pw, ph) = st.poster_px();
    let image = match (card::poster_key(show), &show.poster, st.images.as_mut()) {
        (Some(k), Some(path), Some(cache)) => {
            if !cache.knows(k) {
                cache.request(k, Source::Thumbed(path.clone()), pw, ph);
            }
            cache.get(k)
        }
        _ => None,
    };
    if !st.flight_target(&show.key, true, poster, 16.0) {
        match &image {
            Some(img) => ui.p.draw_image(img, poster, 16.0, 1.0, false),
            None => ui.p.fill_rounded_rect(poster, 16.0, surface_container_low()),
        }
        ui.p.stroke_rounded_rect(poster, 16.0, edge());
    }
    let tx = poster.right() + TEXT_GAP;
    let tw = (banner.map_or(r.right() - HERO_PAD, |b| b.x - PICTURE_GAP) - tx).max(80.0);
    // the title takes two lines; one that does not fit is set smaller, on three
    let (style, max) = if ui.tx.wrap(&show.title, tw, 3, &HERO_TITLE.s).len() <= 2 { (HERO_TITLE, 2) } else { (ty::HEADLINE_MEDIUM, 3) };
    let top = poster.y + 8.0;
    let lines = ui.text_wrapped(Rect::new(tx, top, tw, 0.0), max, style.lh, &show.title, &style.s, hc.on_surface);
    let title_r = Rect::new(tx, top, tw, lines.max(1) as f32 * style.lh);
    // poster and title open the show
    for (k, hit) in [poster, title_r].into_iter().enumerate() {
        let resp = ui.interact(id("hero-open", k as u32 + 1), hit);
        if resp.hovered {
            ui.set_cursor(Cursor::Pointer);
        }
        if resp.clicked {
            out.push(Action::Open(Route::Show(show.key.clone())));
            st.flight = Some(crate::state::Flight::new(show.key.clone(), poster, 16.0, false));
        }
    }

    // where the user is
    let meta = Rect::new(tx, title_r.bottom() + 8.0, tw, SHOW_ALT_TITLE.lh);
    card::meta_line(ui, meta, &card::meta_left(show, now()), &SHOW_ALT_TITLE.s, hc.on_surface_variant, hc.on_surface);
    // progress: an M3 linear progress indicator (track and indicator 4 px, 4 px apart) with the
    // count beside it, or under it in a narrow column
    if let Some(total) = show.total_episodes.filter(|&t| t > 1) {
        let mut line = format!("{} of {total} watched", show.progress);
        if show.last_watched_at > 0 {
            crate::clock::since(show.last_watched_at, now());
            let secs = now() - show.last_watched_at;
            let last = if secs < 60 { "" } else { "last " };
            line = format!("{line}, {last}{}", ago(secs));
        }
        let y = meta.bottom() + 12.0;
        let track = Rect::new(tx, y + (HINT.lh - 4.0) / 2.0, tw.min(240.0), 4.0);
        let beside = track.w + 16.0 + ui.measure(&line, &HINT.s) <= tw;
        let count = if beside { Rect::new(track.right() + 16.0, y, tw - track.w - 16.0, HINT.lh) } else { Rect::new(tx, track.bottom() + 8.0, tw, HINT.lh) };
        ui.text(count, &line, &HINT.s, hc.on_surface_variant, Align::Left);
        let done = (show.progress as f32 / total as f32).clamp(0.0, 1.0);
        let iw = ((track.w - 4.0) * done).max(4.0);
        ui.p.fill_rounded_rect(Rect::new(track.x, track.y, iw, 4.0), 2.0, hc.primary);
        ui.p.fill_rounded_rect(Rect::new(track.x + iw + 4.0, track.y, (track.w - iw - 4.0).max(0.0), 4.0), 2.0, hc.secondary_container);
    }

    // actions: Play (filled, 56), Show details (tonal), more (tonal icon button)
    ui.pal = hc;
    let by = poster.bottom() - 8.0 - 56.0;
    let label = if card::is_movie(show) { "Play movie".to_string() } else { format!("Play episode {ep}") };
    let play = Button::new(id("hero-play", 0), &label).icon(Icon::Play).variant(ButtonVariant::Filled).size(ButtonSize::M);
    let pw = play.width(ui);
    if play.show(ui, Rect::new(tx, by, pw, 56.0)).clicked {
        out.push(Action::Play { key: show.key.clone(), episode: ep });
    }
    let details = Button::new(id("hero-details", 0), "Show details").variant(ButtonVariant::Tonal).size(ButtonSize::M);
    let dw = details.width(ui);
    if details.show(ui, Rect::new(tx + pw + 8.0, by, dw, 56.0)).clicked {
        out.push(Action::Open(Route::Show(show.key.clone())));
        st.flight = Some(crate::state::Flight::new(show.key.clone(), poster, 16.0, false));
    }
    let more_r = Rect::new(tx + pw + 8.0 + dw + 8.0, by, 56.0, 56.0);
    if IconButton::new(id("hero-more", 0), Icon::More).variant(IconVariant::Tonal).size(ButtonSize::M).show(ui, more_r).clicked {
        out.push(Action::CardMenu(Some(CardMenu { key: show.key.clone(), anchor: more_r })));
    }
    ui.pal = base;
}

#[cfg(test)]
mod tests {
    use tana_kit::hct::contrast_ratio as cr;

    use super::{ago, banner_width, hero_colours};
    use crate::theme::{SEEDS, scheme_for, set_app_seed_for_test};

    #[test]
    fn the_hero_shows_the_banner_only_beside_a_wide_enough_text_column() {
        assert_eq!(banner_width(1232.0), Some(464.0));
        assert_eq!(banner_width(1392.0), Some(528.0));
        assert_eq!(banner_width(952.0), None);
    }

    #[test]
    fn ago_reads_naturally() {
        assert_eq!(ago(10), "just now");
        assert_eq!(ago(60), "1 minute ago");
        assert_eq!(ago(5 * 3600 + 20), "5 hours ago");
        assert_eq!(ago(90_000), "yesterday");
        assert_eq!(ago(3 * 86_400), "3 days ago");
        assert_eq!(ago(15 * 86_400), "2 weeks ago");
        assert_eq!(ago(70 * 86_400), "2 months ago");
    }

    /// The hero is text and buttons on a container tinted by the poster: whatever the poster and
    /// the user's seed, its title, details, progress, Play and tonal buttons stay legible.
    #[test]
    fn the_hero_stays_readable_for_every_seed_and_poster() {
        let art = [0xE4A15D, 0xD32F2F, 0x2E9E3E, 0x1E66F5, 0xF2D43A, 0xC9568F, 0x2A3A5E, 0xF0E8D8];
        for (name, seed) in SEEDS.into_iter().chain([("Blue", 0x1E66F5), ("Red", 0xD32F2F), ("Purple", 0x7B2FBE), ("Green", 0x2E9E3E)]) {
            set_app_seed_for_test(seed);
            let base = scheme_for(seed);
            for a in art {
                let h = hero_colours(Some(a), &base);
                let ground = h.surface_container_high;
                for (what, fg, bg, want) in [
                    ("title on the hero", h.on_surface, ground, 7.0),
                    ("details on the hero", h.on_surface_variant, ground, 4.5),
                    ("progress in primary", h.primary, ground, 4.5),
                    ("Play: on_primary on primary", h.on_primary, h.primary, 4.5),
                    ("tonal buttons: on_secondary_container on the track colour", h.on_secondary_container, h.secondary_container, 4.5),
                    ("the progress track against the hero", h.secondary_container, ground, 1.3),
                    ("the hero against the page", ground, h.surface, 1.1),
                ] {
                    let got = cr(fg, bg);
                    assert!(got >= want, "{name} with poster {a:06x}: {what} is {got:.2}, needs {want}");
                }
            }
        }
    }
}
