//! Show page: banner, poster, title and facts, the play button and the "more" menu, the episode
//! list with watched toggles and other files, and the synopsis.
//!
//! The banner is decoded here only (at the drawn size, the width in steps of 160 px so a window
//! drag does not decode on every frame) and dropped by `State::leave` when the page closes.

use std::collections::HashSet;
use std::sync::Arc;

use tana_core::engine::Command;
use tana_core::library::{Episode, Shelf, Show, ShowKey};
use crate::clock::now;
use tana_core::scan::VideoFile;
use tana_kit::ui::id;
use tana_kit::{
    Align, Button, ButtonSize, ButtonVariant, Color, Cursor, GroupButton, Icon, IconButton, Image, ImageCache, ListItem, MenuItem, MenuResult, Motion,
    Rect, Response, Scroll, Source, Ui, Weight, shape,
};

use super::card;
use crate::action::Action;
use crate::state::{AppState, Route, Sheet, ToastKind};
use crate::theme::*;

/// Cache keys of banners: poster keys are AniList ids, so this bit keeps them apart. The decode
/// width sits above it.
const BANNER_KEY: u64 = 1 << 40;
/// The band in place of a missing banner.
const BAND_H: f32 = 128.0;
/// From the pane's left edge to the text column right of the poster.
const TEXT_X: f32 = GUTTER + CARD_W + 24.0;
/// The narrowest pane with the synopsis in a column of its own, and that column's width.
const WIDE: f32 = 1080.0;
const ABOUT_W: f32 = 352.0;
/// A section heading and the space under it.
const HEADING_H: f32 = 40.0;
const ROW_H: f32 = 52.0;
/// The file size column of a row.
const SIZE_W: f32 = 56.0;
/// Widget key of the action group.
const GROUP: u32 = 0x5348_4752;
/// M3 shape `large increased`: the cover on the show page (posters in grids stay at 16).
pub const COVER_RADIUS: f32 = 20.0;
/// Gap between connected list rows.
const ROW_GAP: f32 = shape::CONNECTED_GAP;

#[derive(Default)]
pub struct State {
    scroll: Scroll,
    key: Option<ShowKey>,
    synopsis_open: bool,
    /// The wrapped synopsis and what it was wrapped for: the width and the text's length.
    synopsis: Option<((u32, usize), Vec<String>)>,
    /// The "more" menu, at its button, while open.
    menu: Option<Rect>,
    /// Episodes whose other files are listed.
    expanded: HashSet<u32>,
    /// Cache key of the banner last asked for, and of the one drawn until that is decoded.
    banner: Option<u64>,
    banner_old: Option<u64>,
    /// Where the poster was last drawn, while it was on screen (a flight back starts there).
    pub poster_rect: Option<Rect>,
    /// The page opened before the first scan: the episode list fades in when it arrives.
    opened_early: bool,
}

impl State {
    /// The page closed: forget it and free the banner.
    pub fn leave(&mut self, images: Option<&mut ImageCache>) {
        let keys = [self.banner.take(), self.banner_old.take()];
        if let Some(c) = images {
            keys.into_iter().flatten().for_each(|k| c.remove(k));
        }
        self.key = None;
        self.poster_rect = None;
        self.opened_early = false;
        self.menu = None;
        self.synopsis_open = false;
        self.synopsis = None;
        self.expanded.clear();
    }
}

// ---- what the page says (pure) ---------------------------------------------------------------

/// AniList descriptions carry `<br>`, `<i>` and HTML entities.
pub fn plain_text(html: &str) -> String {
    let spaced = html.replace("<br>", "\n").replace("<br/>", "\n").replace("<br />", "\n");
    let mut out = String::with_capacity(spaced.len());
    let mut in_tag = false;
    for c in spaced.chars() {
        match c {
            '<' => in_tag = true,
            '>' => in_tag = false,
            c if !in_tag => out.push(c),
            _ => {}
        }
    }
    let out = out
        .replace("&quot;", "\"")
        .replace("&#039;", "'")
        .replace("&#39;", "'")
        .replace("&nbsp;", " ")
        .replace("&lt;", "<")
        .replace("&gt;", ">")
        .replace("&amp;", "&");
    let mut result = String::with_capacity(out.len());
    let mut newlines = 0;
    for c in out.trim().chars() {
        if c == '\n' {
            newlines += 1;
            if newlines <= 1 {
                result.push(c);
            }
        } else {
            newlines = 0;
            result.push(c);
        }
    }
    result
}

fn title_case(s: &str) -> String {
    let lower = s.to_lowercase().replace('_', " ");
    let mut chars = lower.chars();
    chars.next().map(|c| c.to_uppercase().chain(chars).collect()).unwrap_or_default()
}

fn format_label(format: &str) -> String {
    match format {
        "TV" | "OVA" | "ONA" => format.into(),
        "TV_SHORT" => "TV short".into(),
        "MOVIE" => "Movie".into(),
        other => title_case(other),
    }
}

/// The facts under the titles as `(strong, rest)` pairs; missing ones are left out.
pub fn facts(show: &Show, now: i64) -> Vec<(String, String)> {
    let mut f = Vec::new();
    let mut push = |strong: &str, rest: &str| f.push((strong.to_string(), rest.to_string()));
    if let Some(l) = show.list_status {
        push(l.label(), "");
    }
    if let Some((ep, when)) = card::airing(show, now) {
        push(&format!("Ep {ep}"), &format!(" {when}"));
    }
    if let Some(m) = &show.media {
        if let Some(format) = &m.format {
            push("", &format_label(format));
        }
        if let Some(s) = m.average_score {
            push(&format!("{s}%"), " score");
        }
        if let Some(e) = m.episodes.filter(|_| !is_movie(show)) {
            push("", &format!("{e} episode{}", if e == 1 { "" } else { "s" }));
        }
    }
    f
}

fn is_movie(show: &Show) -> bool {
    show.media.as_ref().is_some_and(|m| m.format.as_deref() == Some("MOVIE"))
}

/// The other-language title, when it differs from the one shown, and the season it aired in.
fn subtitle(show: &Show) -> Option<String> {
    let m = show.media.as_ref()?;
    let alt = [Some(m.title_romaji.as_str()), m.title_english.as_deref(), m.title_native.as_deref()]
        .into_iter()
        .flatten()
        .find(|t| !t.is_empty() && !t.eq_ignore_ascii_case(&show.title));
    let aired = match (&m.season, m.season_year.or(m.start_year)) {
        (Some(s), Some(y)) => Some(format!("{} {y}", title_case(s))),
        (None, Some(y)) => Some(y.to_string()),
        _ => None,
    };
    let parts: Vec<&str> = alt.into_iter().chain(aired.as_deref()).collect();
    (!parts.is_empty()).then(|| parts.join(", "))
}

/// How far the user is: "4/12 watched" and the fraction for the bar. A film only says when it
/// is watched.
pub fn watched(show: &Show) -> Option<(String, Option<f32>)> {
    if is_movie(show) {
        return (show.progress > 0).then(|| ("Watched".into(), None));
    }
    let p = show.progress;
    match show.total_episodes {
        Some(t) if t > 0 => Some((format!("{p}/{t} watched"), Some((p as f32 / t as f32).min(1.0)))),
        _ => (p > 0).then(|| (format!("{p} watched"), None)),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum Primary {
    /// Episode to play and whether it is a film.
    Play(u32, bool),
    UpToDate(String),
    LinkFolder,
    None,
}

pub fn primary(show: &Show, now: i64) -> Primary {
    if show.folder.is_none() {
        return if show.media.is_some() { Primary::LinkFolder } else { Primary::None };
    }
    let movie = is_movie(show);
    if let Some(ep) = show.next_episode {
        return Primary::Play(ep, movie);
    }
    if movie && let Some(e) = show.episodes.iter().find(|e| !e.files.is_empty()) {
        return Primary::Play(e.number, true);
    }
    Primary::UpToDate(card::meta_left(show, now))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RowKind {
    Normal,
    Watched,
    UpNext,
    /// Aired, no file: dimmed, not playable.
    Missing,
}

pub fn row_kind(show: &Show, ep: &Episode) -> RowKind {
    if ep.files.is_empty() {
        RowKind::Missing
    } else if show.next_episode == Some(ep.number) {
        RowKind::UpNext
    } else if ep.number <= show.progress {
        RowKind::Watched
    } else {
        RowKind::Normal
    }
}

/// "Aired 3 days ago" for episode `n`. AniList only knows the next airing, so earlier episodes are
/// counted back from it a week apiece (right for a weekly show, and nothing is said without it).
pub fn aired_label(show: &Show, n: u32, now: i64) -> Option<String> {
    let (next, at) = show.media.as_ref()?.next_airing?;
    if n >= next {
        return None;
    }
    let secs = now - (at - i64::from(next - n) * 7 * 86_400);
    if secs < 0 {
        return None;
    }
    Some(match secs / 86_400 {
        0 => "Aired today".to_string(),
        1 => "Aired yesterday".to_string(),
        d => format!("Aired {d} days ago"),
    })
}

/// Episodes the list shows: those with files and the aired ones without.
pub fn listed(show: &Show) -> impl Iterator<Item = &Episode> + Clone {
    show.episodes.iter().filter(|e| e.aired || !e.files.is_empty())
}

/// The progress a click on episode `n`'s checkbox sets: marking `n` marks all up to `n`,
/// unmarking `n` unmarks it and the later ones.
pub fn toggle_target(progress: u32, n: u32) -> u32 {
    if n <= progress { n.saturating_sub(1) } else { n }
}

pub fn toggle_toast(progress: u32, n: u32) -> String {
    match toggle_target(progress, n) {
        0 => "Progress reset".into(),
        t if n <= progress => format!("Watched up to episode {t}"),
        1 => "Marked episode 1 watched".into(),
        t => format!("Marked episodes 1 to {t} watched"),
    }
}

pub fn human_size(bytes: u64) -> String {
    const UNITS: [&str; 4] = ["B", "KB", "MB", "GB"];
    let mut value = bytes as f64;
    let mut unit = 0;
    while value >= 1000.0 && unit < UNITS.len() - 1 {
        value /= 1000.0;
        unit += 1;
    }
    if unit == 0 {
        format!("{bytes} B")
    } else if value >= 100.0 {
        format!("{value:.0} {}", UNITS[unit])
    } else {
        format!("{value:.1} {}", UNITS[unit])
    }
}

/// `~` for the home folder.
pub fn tidy_path(p: &std::path::Path) -> String {
    let home = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")).filter(|h| !h.is_empty());
    match home.as_deref().map(std::path::Path::new).and_then(|h| p.strip_prefix(h).ok()) {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~{}{}", std::path::MAIN_SEPARATOR, rest.to_string_lossy()),
        None => p.to_string_lossy().into_owned(),
    }
}

// ---- the page --------------------------------------------------------------------------------

/// Pieces gathered before the scroll closure, so it only draws.
struct Page<'a> {
    show: &'a Show,
    key: &'a ShowKey,
    /// The banner once it is decoded; `has_banner` keeps its place before that.
    banner: Option<Arc<Image>>,
    has_banner: bool,
    poster: Option<Arc<Image>>,
    provisional: bool,
    lift: f32,
}

/// The height of the banner in a pane `w` wide.
fn banner_height(w: f32) -> f32 {
    (0.16 * w).clamp(144.0, 240.0).round()
}

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let Route::Show(key) = st.route.clone() else { return };
    let view = st.content;
    let shelf: Arc<Shelf> = st.shelf.clone();
    let Some(idx) = shelf.shows.iter().position(|s| s.key == key) else {
        ui.text(view, "Looking through your folders\u{2026}", &BODY.s, on_surface_variant(), Align::Center);
        return;
    };
    let show = &shelf.shows[idx];
    let media_id = show.media.as_ref().map(|m| m.id);

    if st.show.key.as_ref() != Some(&key) {
        st.show.leave(st.images.as_mut());
        st.show.key = Some(key.clone());
        st.show.scroll = Scroll::default();
        st.show.opened_early = shelf.provisional;
        if let Some(mid) = media_id
            && show.banner.is_none()
            && !st.banners.contains_key(&mid)
        {
            out.push(Action::Engine(Command::WantBanner { media_id: mid }));
        }
    }

    // images: the poster is the card's; the banner is decoded at the next width step (and the
    // height that goes with it), so a window drag does not decode on every frame
    let scale = st.scale;
    let (pw, ph) = st.poster_px();
    let banner_path = show.banner.as_ref().or_else(|| media_id.and_then(|m| st.banners.get(&m)));
    let has_banner = banner_path.is_some() || show.media.as_ref().is_some_and(|m| m.banner_url.is_some());
    let step = (view.w / 160.0).ceil() * 160.0;
    let size = ((step * scale).round() as u32, (banner_height(step) * scale).round() as u32);
    let poster_src = card::poster_key(show).zip(show.poster.as_ref());
    let (mut banner, mut poster) = (None, None);
    if let Some(cache) = st.images.as_mut() {
        if let (Some(mid), Some(path)) = (media_id, banner_path) {
            let k = BANNER_KEY | u64::from(size.0) << 44 | mid as u64;
            // the one on screen stays until the new size is decoded
            if st.show.banner != Some(k)
                && let Some(last) = st.show.banner.replace(k)
                && cache.contains(last)
                && let Some(older) = st.show.banner_old.replace(last).filter(|&o| o != k)
            {
                cache.remove(older);
            }
            banner = cache.get(k);
            if banner.is_some() {
                if let Some(old) = st.show.banner_old.take().filter(|&o| o != k) {
                    cache.remove(old);
                }
            } else {
                if !cache.knows(k) {
                    cache.request(k, Source::Thumbed(path.clone()), size.0, size.1);
                }
                banner = st.show.banner_old.and_then(|o| cache.get(o));
            }
        }
        if let Some((k, path)) = poster_src {
            poster = cache.get(k);
            if poster.is_none() && !cache.knows(k) {
                cache.request(k, Source::Thumbed(path.clone()), pw, ph);
            }
        }
        // the page needs the banner, its poster and a few for the way back
        cache.set_budget((size.0 * size.1 * 4) as usize + 8 * (pw * ph * 4) as usize);
        cache.trim();
    }

    let enter = ui.animate_from(id("show-enter", 0), 1.0, 0.0, Motion::EFFECTS_DEFAULT);
    let lift = ui.animate_from(id("show-lift", 0), 16.0, 0.0, Motion::SPATIAL_DEFAULT);
    let page = Page { show, key: &key, banner, has_banner, poster, provisional: shelf.provisional, lift };

    let mut scroll = std::mem::take(&mut st.show.scroll);
    ui.vscroll_inset(id("show-scroll", 0), view, PANE_RADIUS, &mut scroll, |ui, y0| draw(ui, st, out, &page, view, y0));
    st.show.scroll = scroll;
    if enter > 0.004 {
        ui.p.fill_rect(view, surface().fade(enter));
    }
}

/// The open "more" menu, drawn over everything else.
#[inline(never)]
pub fn menu_overlay(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let (Route::Show(key), Some(anchor)) = (&st.route, st.show.menu) else { return };
    let Some(show) = st.show(key) else { return };
    let ready = !st.shelf.provisional;
    let folder = show.folder.as_ref().map(|f| &f.path);
    let mut items = vec![
        MenuItem::new("Mark all watched").icon(Icon::CheckAll).enabled(ready),
        MenuItem::new("Reset progress").icon(Icon::Reset).enabled(ready),
    ];
    if folder.is_some() {
        items.push(MenuItem::new("Open folder").icon(Icon::Folder).group());
    }
    let settings = MenuItem::new("Show settings").icon(Icon::Sliders);
    items.push(if folder.is_some() { settings } else { settings.group() });
    let chosen = match ui.menu("show-menu", anchor, 240.0, &items) {
        MenuResult::Open => return,
        MenuResult::Dismissed => None,
        MenuResult::Chosen(i) => Some(i),
    };
    let progress = |episode: u32, msg: &str| [Action::Engine(Command::SetProgress { key: key.clone(), episode }), Action::Toast(msg.into(), ToastKind::Info)];
    match chosen {
        Some(0) => {
            let all = show.total_episodes.unwrap_or_else(|| show.episodes.iter().map(|e| e.number).max().unwrap_or(0));
            out.extend(progress(all, "Marked all episodes watched"));
        }
        Some(1) => out.extend(progress(0, "Progress reset")),
        Some(i) if i + 1 < items.len() => out.extend(folder.map(|p| Action::OpenFolder(p.clone()))),
        Some(_) => out.push(Action::OpenSheet(Sheet::ShowSettings(key.clone()))),
        None => {}
    }
    st.show.menu = None;
}

/// Draws the page from `y0` and returns its height.
fn draw(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, pg: &Page, view: Rect, y0: f32) -> f32 {
    let show = pg.show;
    let media = show.media.as_ref();

    // the banner, or a band of the show's colour, flush with the pane and rounded below
    let (bh, overlap) = if pg.has_banner { (banner_height(view.w), 96.0) } else { (BAND_H, 64.0) };
    let banner = Rect::new(view.x, y0, view.w, bh);
    let corners = [0.0, 0.0, PANE_RADIUS, PANE_RADIUS];
    if ui.visible(banner) {
        let fade = match &pg.banner {
            Some(_) => ui.animate_from(id("show-banner", media.map_or(0, |m| m.id as u32)), 0.0, 1.0, Motion::EFFECTS_DEFAULT).clamp(0.0, 1.0),
            None => 0.0,
        };
        if fade < 1.0 {
            ui.p.fill_rounded_rect4(banner, corners, secondary_container());
        }
        if let Some(img) = &pg.banner {
            ui.p.draw_image_cropped(img, banner, corners, fade);
        }
    }

    let poster = Rect::new(view.x + GUTTER, y0 + bh - overlap, CARD_W, CARD_H);
    draw_poster(ui, st, pg, view, poster);
    let header_end = header(ui, st, out, pg, view, y0 + bh + 20.0);
    let top = header_end.max(poster.bottom()) + 28.0;
    body(ui, st, out, pg, view, top) + 24.0 - y0
}

fn draw_poster(ui: &mut Ui, st: &mut AppState, pg: &Page, view: Rect, poster: Rect) {
    let show = pg.show;
    let greyed = show.folder.is_none();
    st.show.poster_rect = Some(poster).filter(|r| r.bottom() > view.y && r.y < view.bottom());
    // while the poster flies in from its card, the flight draws it
    if st.flight_target(pg.key, false, poster, COVER_RADIUS) || !ui.visible(poster) {
        return;
    }
    // a ground under it: a greyed poster must not let the banner through
    if greyed || pg.poster.is_none() {
        ui.p.fill_rounded_rect(poster, COVER_RADIUS, surface_container());
    }
    match &pg.poster {
        Some(img) => ui.p.draw_image(img, poster, COVER_RADIUS, if greyed { 0.45 } else { 1.0 }, greyed),
        None if show.media.is_none() => {
            // the folder name at the bottom left, as on its card
            let lines = ui.tx.wrap(&show.title, CARD_W - 28.0, 6, &POSTER_NAME.s).len();
            let top = poster.bottom() - 14.0 - lines as f32 * POSTER_NAME.lh;
            ui.text_wrapped(Rect::new(poster.x + 14.0, top, CARD_W - 28.0, 0.0), 6, POSTER_NAME.lh, &show.title, &POSTER_NAME.s, on_surface());
        }
        None => {}
    }
    ui.p.stroke_rounded_rect(poster, COVER_RADIUS, edge());
}

/// Title, subtitle, facts and actions, right of the poster from `top`; returns where they end.
/// The actions are drawn before the links above them, so Play is the page's first tab stop.
fn header(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, pg: &Page, view: Rect, top: f32) -> f32 {
    let (show, key) = (pg.show, pg.key);
    let media = show.media.as_ref();
    let x = view.x + TEXT_X;
    let w = (view.right() - GUTTER - x).max(100.0);
    // the text rises a little as the page comes in
    let mut y = top + pg.lift;

    // the title wraps downwards; room is kept after its last line for the AniList button
    let title_w = w - if media.is_some() { 40.0 } else { 0.0 };
    let lines = ui.tx.wrap(&show.title, title_w, 3, &SHOW_TITLE.s);
    let last_w = lines.last().map_or(0.0, |l| ui.measure(l, &SHOW_TITLE.s));
    ui.text_wrapped(Rect::new(x, y, title_w, 0.0), 3, SHOW_TITLE.lh, &show.title, &SHOW_TITLE.s, on_surface());
    y += lines.len().max(1) as f32 * SHOW_TITLE.lh;
    let link = Rect::new(x + last_w + 8.0, y - SHOW_TITLE.lh + (SHOW_TITLE.lh - 32.0) / 2.0, 32.0, 32.0);
    if let Some(sub) = subtitle(show) {
        ui.text(Rect::new(x, y, w, SHOW_ALT_TITLE.lh), &sub, &SHOW_ALT_TITLE.s, on_surface_variant(), Align::Left);
        y += SHOW_ALT_TITLE.lh;
    }
    y += 10.0;

    // a folder with no AniList entry says so where the facts would be, with the way to fix it
    let mut match_at = None;
    if media.is_none() && show.folder.is_some() {
        let note = "Not matched with an AniList entry.";
        let nw = ui.text(Rect::new(x, y, w, 32.0), note, &UI.s, on_surface_variant(), Align::Left);
        match_at = Some((x + nw + 4.0, y));
        y += 32.0;
    } else {
        let strong = UI.s.weighted(Weight::SemiBold);
        let mut fx = x;
        let facts = facts(show, now());
        for (bold, rest) in &facts {
            let bw = if bold.is_empty() { 0.0 } else { ui.measure(bold, &strong) };
            let rw = if rest.is_empty() { 0.0 } else { ui.measure(rest, &UI.s) };
            if fx > x && fx + bw + rw > x + w {
                (fx, y) = (x, y + UI.lh);
            }
            if bw > 0.0 {
                ui.text(Rect::new(fx, y, bw + 1.0, UI.lh), bold, &strong, on_surface(), Align::Left);
            }
            if rw > 0.0 {
                ui.text(Rect::new(fx + bw, y, rw + 1.0, UI.lh), rest, &UI.s, on_surface_variant(), Align::Left);
            }
            fx += bw + rw + 24.0;
        }
        if !facts.is_empty() {
            y += UI.lh;
        }
    }
    y += 16.0;
    let end = actions(ui, st, out, pg, Rect::new(x, y, w, 48.0));

    if let Some((mx, my)) = match_at {
        let b = Button::new(id("show-match", 0), "Find a match").variant(ButtonVariant::Text).size(ButtonSize::XS);
        if b.show_at(ui, mx, my).clicked {
            out.push(Action::OpenSheet(Sheet::ShowSettings(key.clone())));
        }
    }
    if let Some(m) = media {
        let b = IconButton::new(id("show-anilist", 0), Icon::ExternalLink).fit(32.0).show(ui, link);
        ui.tooltip(&b, "Open on AniList");
        if b.clicked {
            out.push(Action::OpenUrl(format!("https://anilist.co/anime/{}", m.id)));
        }
    }
    end
}

/// The connected action group in `r` (the text column's line) with the progress beside it, or
/// under it when it does not fit; returns where they end.
fn actions(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, pg: &Page, r: Rect) -> f32 {
    let (show, key) = (pg.show, pg.key);
    // Before the first scan the saved shelf still knows the next episode, so Play is there at
    // once (it plays as soon as the folders are read); "up to date" needs the episode list.
    let what = match primary(show, now()) {
        p @ (Primary::Play(..) | Primary::LinkFolder) => p,
        p if !pg.provisional => p,
        _ => Primary::None,
    };
    let label = match what {
        Primary::Play(_, true) => "Play movie".to_string(),
        Primary::Play(ep, false) => format!("Play episode {ep}"),
        _ => String::new(),
    };
    let more = GroupButton::new("", ButtonVariant::Tonal).icon(Icon::More);
    let (hit, group) = match what {
        Primary::Play(..) => {
            let items = [
                GroupButton::new(&label, ButtonVariant::Filled).icon(Icon::Play),
                GroupButton::new("Mark watched", ButtonVariant::Tonal).icon(Icon::Check),
                more,
            ];
            ui.connected_group(GROUP, r.x, r.y, &items)
        }
        Primary::LinkFolder => ui.connected_group(GROUP, r.x, r.y, &[GroupButton::new("Link folder", ButtonVariant::Filled).icon(Icon::Link), more]),
        _ => ui.connected_group(GROUP, r.x, r.y, &[more]),
    };
    let anchor = Rect::new(group.right() - 48.0, group.y, 48.0, 48.0);
    if st.show.menu.is_some() {
        st.show.menu = Some(anchor);
    }
    match (hit, &what) {
        (Some(0), Primary::Play(ep, _)) => out.push(Action::Play { key: key.clone(), episode: *ep }),
        (Some(1), Primary::Play(ep, _)) => {
            out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode: *ep }));
            out.push(Action::Toast(toggle_toast(show.progress, *ep), ToastKind::Info));
        }
        (Some(0), Primary::LinkFolder) => out.push(Action::OpenSheet(Sheet::ShowSettings(key.clone()))),
        (Some(_), _) => st.show.menu = Some(anchor),
        (None, _) => {}
    }

    let watched = watched(show);
    let bar = watched.as_ref().is_some_and(|(_, f)| f.is_some());
    let mut x = group.right() + 20.0;
    // why there is nothing to play, when the facts and the bar do not already say it
    if let Primary::UpToDate(text) = &what
        && show.media.is_some()
        && (show.next_missing().is_some() || !bar && card::airing(show, now()).is_none())
    {
        x += ui.text(Rect::new(x, r.y, (r.right() - x).max(0.0), r.h), text, &UI.s, on_surface_variant(), Align::Left) + 20.0;
    }
    let Some((label, fraction)) = watched else { return r.bottom() };
    let lw = ui.measure(&label, &HINT.s);
    let (mut y, mut h, mut end) = (r.y, r.h, r.bottom());
    let need = lw + if bar { 80.0 + 12.0 } else { 0.0 };
    if x + need > r.right() {
        (x, y, h) = (r.x, r.bottom() + 12.0, HINT.lh);
        end = y + h;
    }
    if let Some(f) = fraction {
        let track = Rect::new(x, y + (h - 4.0) / 2.0, (r.right() - x - lw - 12.0).clamp(0.0, 200.0), 4.0);
        let done = if f > 0.0 { ((track.w - 4.0) * f).max(4.0) } else { 0.0 };
        let gap = if f > 0.0 && f < 1.0 { 4.0 } else { 0.0 };
        if done > 0.0 {
            ui.p.fill_rounded_rect(Rect::new(track.x, track.y, if f < 1.0 { done } else { track.w }, 4.0), 2.0, ui.pal.primary);
        }
        if f < 1.0 {
            ui.p.fill_rounded_rect(Rect::new(track.x + done + gap, track.y, (track.w - done - gap).max(0.0), 4.0), 2.0, secondary_container());
        }
        x = track.right() + 12.0;
    }
    ui.text(Rect::new(x, y, lw + 1.0, h), &label, &HINT.s, on_surface_variant(), Align::Left);
    end
}

/// The episode list and the synopsis from `y`: two columns in a wide pane, else one under the
/// other. Returns where they end.
fn body(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, pg: &Page, view: Rect, mut y: f32) -> f32 {
    let media = pg.show.media.as_ref();
    let desc = media.and_then(|m| m.description.as_deref()).filter(|d| !d.is_empty());
    let (x, w) = (view.x + GUTTER, view.w - 2.0 * GUTTER);
    // the boot shelf has no descriptions: its column is kept, so nothing moves when they arrive
    let two = view.w >= WIDE && (desc.is_some() || pg.provisional && media.is_some());
    if two {
        let left = Rect::new(x, y, w - ABOUT_W - 24.0, 0.0);
        let end = episodes(ui, st, out, pg, view, left);
        let side = Rect::new(left.right() + 24.0, y, ABOUT_W, 0.0);
        return end.max(about(ui, st, desc, side));
    }
    if let Some(d) = desc {
        y = synopsis(ui, st, d, x, y, w.min(720.0), 4) + 28.0;
    }
    episodes(ui, st, out, pg, view, Rect::new(x, y, w, 0.0))
}

/// The "About" heading and card at the top left of `r`; returns where it ends.
fn about(ui: &mut Ui, st: &mut AppState, desc: Option<&str>, r: Rect) -> f32 {
    heading(ui, "About", r.x, r.y);
    let y = r.y + HEADING_H;
    let lines = desc.map_or(7, |d| wrapped(ui, st, d, r.w - 40.0).len());
    let open = st.show.synopsis_open;
    let shown = if open { lines } else { lines.min(10) };
    let more = lines > 10;
    let h = 20.0 + shown as f32 * UI.lh + if more { 8.0 + 32.0 + 12.0 } else { 20.0 };
    ui.p.fill_rounded_rect(Rect::new(r.x, y, r.w, h), 20.0, surface_container());
    match desc {
        Some(d) => {
            synopsis(ui, st, d, r.x + 20.0, y + 20.0, r.w - 40.0, 10);
        }
        None => {
            for i in 0..shown {
                let bw = (r.w - 40.0) * if i + 1 == shown { 0.5 } else { 0.95 };
                ui.p.fill_rounded_rect(Rect::new(r.x + 20.0, y + 25.0 + i as f32 * UI.lh, bw, 10.0), 5.0, surface_container_high());
            }
        }
    }
    y + h
}

/// The synopsis wrapped at `w`, worked out once per width and text.
fn wrapped<'a>(ui: &mut Ui, st: &'a mut AppState, desc: &str, w: f32) -> &'a [String] {
    let of = (w.to_bits(), desc.len());
    if st.show.synopsis.as_ref().is_none_or(|(k, _)| *k != of) {
        st.show.synopsis = Some((of, ui.tx.wrap(&plain_text(desc), w, 400, &UI.s)));
    }
    st.show.synopsis.as_ref().map_or(&[], |(_, lines)| lines)
}

/// The synopsis, `clamp` lines of it until "More"; returns where it ends.
fn synopsis(ui: &mut Ui, st: &mut AppState, desc: &str, x: f32, y: f32, w: f32, clamp: usize) -> f32 {
    let open = st.show.synopsis_open;
    let lines = wrapped(ui, st, desc, w);
    let more = lines.len() > clamp;
    let shown = if open { lines.len() } else { lines.len().min(clamp) };
    for (i, line) in lines.iter().take(shown).enumerate() {
        let r = Rect::new(x, y + i as f32 * UI.lh, w + 12.0, UI.lh);
        if !ui.visible(r) {
            continue;
        }
        if more && !open && i + 1 == shown {
            ui.text(r, &format!("{}\u{2026}", line.trim_end()), &UI.s, on_surface_variant(), Align::Left);
        } else {
            ui.text(r, line, &UI.s, on_surface_variant(), Align::Left);
        }
    }
    let mut end = y + shown as f32 * UI.lh;
    if more {
        let b = Button::new(id("synopsis-more", 0), if open { "Less" } else { "More" }).variant(ButtonVariant::Text).size(ButtonSize::XS);
        // the label starts at the text edge
        if b.show_at(ui, x - 12.0, end + 8.0).clicked {
            st.show.synopsis_open = !open;
        }
        end += 40.0;
    }
    end
}

/// A section heading at `(x, y)`; returns its width.
fn heading(ui: &mut Ui, title: &str, x: f32, y: f32) -> f32 {
    let b = ui.tx.baseline_in(y, ROW_HEADING.lh, &ROW_HEADING.s);
    ui.tx.draw(ui.p, title, x, b, &ROW_HEADING.s, ui.pal.primary)
}

/// The "Episodes" section (or its replacement) in the column `col`; returns the y below it.
fn episodes(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, pg: &Page, view: Rect, col: Rect) -> f32 {
    let (show, key) = (pg.show, pg.key);
    let (x, w) = (col.x, col.w);
    let mut y = col.y;
    if show.folder.is_none() && show.media.is_none() {
        return y;
    }
    // a film lists its files, not the parts AniList may count for it
    let movie = is_movie(show);
    let rows = listed(show).filter(|e| !movie || !e.files.is_empty());
    let count = rows.clone().count();
    let tw = heading(ui, if movie { "Files" } else { "Episodes" }, x, y);
    if show.folder.is_some() && !pg.provisional && !movie {
        let b = ui.tx.baseline_in(y, ROW_HEADING.lh, &ROW_HEADING.s);
        ui.tx.draw(ui.p, &count.to_string(), x + tw + 12.0, b, &ROW_COUNT.s, on_surface_variant());
    }
    y += HEADING_H;
    let list_top = y;
    if show.folder.is_none() {
        let lines = ui.text_wrapped(Rect::new(x, y, w, 0.0), 3, BODY.lh, "No folder linked. Choose the folder this show is saved in.", &BODY.s, on_surface_variant());
        return y + lines as f32 * BODY.lh;
    }

    if pg.provisional {
        // Placeholder rows where the episodes will be, about as many as the saved shelf
        // expects, so the list fills in place instead of pushing the page about.
        let expect = if movie { 1 } else { (show.progress + show.unwatched_downloaded).clamp(1, 12) as usize };
        for i in 0..expect {
            let r = Rect::new(x, y + i as f32 * (ROW_H + ROW_GAP), w, ROW_H);
            if ui.visible(r) {
                ui.p.fill_rounded_rect4(r, shape::connected(i, expect, 16.0, 4.0), surface_container());
                let c = surface_container_highest();
                ui.p.fill_rounded_rect(Rect::new(r.x + 16.0, r.y + 17.0, 18.0, 18.0), 4.0, c);
                // films have no episode number
                let name_x = if movie { 50.0 } else { 118.0 };
                if !movie {
                    ui.p.fill_rounded_rect(Rect::new(r.x + 50.0, r.y + 21.0, 36.0, 10.0), 5.0, c);
                }
                ui.p.fill_rounded_rect(Rect::new(r.x + name_x, r.y + 21.0, (w - 118.0) * 0.5, 10.0), 5.0, c);
                ui.p.fill_rounded_rect(Rect::new(r.right() - 56.0, r.y + 21.0, 40.0, 10.0), 5.0, c);
            }
        }
        return y + expect as f32 * (ROW_H + ROW_GAP);
    }
    if count == 0 {
        ui.text(Rect::new(x, y, w, 24.0), "No video files in this folder yet.", &BODY.s, on_surface_variant(), Align::Left);
        y += 40.0;
    }

    // the number column fits the longest number
    let number_w = if movie {
        0.0
    } else {
        let last = show.episodes.last().map_or(0, |e| e.number);
        (ui.measure(&format!("Ep {last}"), &CARD_TITLE.s) + 4.0).max(52.0) + 16.0
    };
    let name_x = 50.0 + number_w;
    let mut toggled = Vec::new();
    for (ri, ep) in rows.enumerate() {
        if y >= view.bottom() && st.show.expanded.is_empty() {
            y += (count - ri) as f32 * (ROW_H + ROW_GAP);
            break;
        }
        let rect = Rect::new(x, y, w, ROW_H);
        let expanded = st.show.expanded.contains(&ep.number);
        if ui.visible(rect) {
            episode_row(ui, out, pg, ep, rect, (ri, count), name_x, expanded, &mut toggled);
        }
        y += ROW_H + ROW_GAP;
        if expanded {
            for (i, f) in ep.files.iter().enumerate().skip(1) {
                let r = Rect::new(x, y, w, 48.0);
                if ui.visible(r) {
                    let rid = id("ep-alt", ep.number << 8 | i as u32);
                    let resp = ui.control(rid, r);
                    // the last file of the last episode closes the list with round corners
                    let last = ri + 1 == count && i + 1 == ep.files.len();
                    let radii = if last { [4.0, 4.0, 16.0, 16.0] } else { [4.0; 4] };
                    ui.p.fill_rounded_rect4(r, radii, surface_container_low());
                    ui.state_layer4(&resp, r, radii, on_surface());
                    ui.focus_ring_inset(rid, r, 4.0);
                    file_cells(ui, f, Rect::new(r.x + name_x, r.y, r.w - name_x - 16.0, r.h), on_surface_variant());
                    if resp.hovered {
                        ui.set_cursor(Cursor::Pointer);
                    }
                    if resp.clicked {
                        out.push(Action::Engine(Command::PlayFile { key: key.clone(), path: f.path.clone(), episode: Some(ep.number) }));
                    }
                }
                y += 48.0 + ROW_GAP;
            }
        }
    }
    for n in toggled {
        if !st.show.expanded.remove(&n) {
            st.show.expanded.insert(n);
        }
    }

    if !show.extras.is_empty() {
        y += 28.0;
        heading(ui, "Other files", x, y);
        y += HEADING_H;
        let n = show.extras.len();
        for (i, f) in show.extras.iter().enumerate() {
            let r = Rect::new(x, y, w, 72.0);
            if ui.visible(r) {
                let size = human_size(f.size);
                let item = ListItem::new(id("extra", i as u32), &f.file_name).supporting(&size).middle_ellipsis().connected(i, n);
                if ui.list_item(r, item).row.clicked {
                    out.push(Action::OpenFile(f.path.clone()));
                }
            }
            y += 72.0 + ROW_GAP;
        }
    }
    // the list read after the page opened fades in over the placeholders' place
    if st.show.opened_early {
        let a = ui.animate_from(id("episodes-arrive", 0), 1.0, 0.0, Motion::EFFECTS_DEFAULT);
        if a > 0.004 {
            ui.p.fill_rect(Rect::new(x, list_top, w, y - list_top), surface().fade(a));
        }
    }
    y
}

/// A file's name (middle ellipsis) and its size at the right.
fn file_cells(ui: &mut Ui, f: &VideoFile, r: Rect, color: Color) {
    ui.text(Rect::new(r.right() - SIZE_W, r.y, SIZE_W, r.h), &human_size(f.size), &HINT.s, on_surface_variant(), Align::Right);
    let b = ui.tx.baseline_in(r.y, r.h, &HINT.s);
    ui.tx.draw_middle_ellipsis(ui.p, &f.file_name, r.x, b, (r.w - SIZE_W - 12.0).max(0.0), &HINT.s, color);
}

#[allow(clippy::too_many_arguments)]
fn episode_row(ui: &mut Ui, out: &mut Vec<Action>, pg: &Page, ep: &Episode, r: Rect, (i, count): (usize, usize), name_x: f32, expanded: bool, toggled: &mut Vec<u32>) {
    let (show, key) = (pg.show, pg.key);
    let n = ep.number;
    let kind = row_kind(show, ep);
    let playable = kind != RowKind::Missing;
    let resp = if playable { ui.control(id("ep", n), r) } else { Response { id: id("ep", n), rect: r, ..Default::default() } };
    // connected rows on `surface-container`; the next one to watch is a round `secondary-container`
    let up = kind == RowKind::UpNext;
    let mut radii = ui.connected_radii(resp.id, i, count, resp.hovered && playable);
    // an expanded row is followed by its other files, so its bottom corners are small
    if expanded && ep.files.len() > 1 {
        (radii[2], radii[3]) = (4.0, 4.0);
    }
    let radii = if up { [ROW_H / 2.0; 4] } else { radii };
    let pal = ui.pal;
    ui.p.fill_rounded_rect4(r, radii, if up { pal.secondary_container } else { pal.surface_container });
    if playable {
        if resp.hovered {
            ui.set_cursor(Cursor::Pointer);
        }
        ui.state_layer4(&resp, r, radii, if up { pal.on_secondary_container } else { on_surface() });
        ui.focus_ring_inset(resp.id, r, radii[0]);
    }
    let a = if matches!(kind, RowKind::Watched | RowKind::Missing) { 0.6 } else { 1.0 };
    let ink = if up { pal.on_secondary_container } else { on_surface() };
    let sub = if up { pal.on_secondary_container } else { on_surface_variant() };
    if !is_movie(show) {
        ui.text(Rect::new(r.x + 50.0, r.y, name_x - 50.0, r.h), &format!("Ep {n}"), &CARD_TITLE.s, ink.fade(a), Align::Left);
    }

    // right side, from the edge inwards: size, play icon, files toggle, "Up next"
    let mut right = r.right() - 16.0;
    if let Some(f) = ep.files.first() {
        ui.text(Rect::new(right - SIZE_W, r.y, SIZE_W, r.h), &human_size(f.size), &HINT.s, sub.fade(a), Align::Right);
        right -= SIZE_W + 12.0;
        if up || resp.hovered {
            ui.icon(Rect::new(right - 16.0, r.y, 16.0, r.h), Icon::Play, ink, false);
        }
        right -= 16.0 + 16.0;
    } else if let Some(t) = aired_label(show, n, now()) {
        // an aired episode without a file says when it aired, in the size column
        ui.text(Rect::new(right - 132.0, r.y, 132.0, r.h), &t, &HINT.s, sub.fade(a), Align::Right);
        right -= 132.0 + 12.0;
    }
    if ep.files.len() > 1 {
        let label = format!("{} files", ep.files.len());
        let b = Button::new(id("ep-files", n), &label)
            .variant(ButtonVariant::Text)
            .size(ButtonSize::XS)
            .trailing_icon(if expanded { Icon::ChevronUp } else { Icon::ChevronDown });
        let bw = b.width(ui);
        if b.show(ui, Rect::new(right - bw, r.y + (r.h - 32.0) / 2.0, bw, 32.0)).clicked {
            toggled.push(n);
        }
        right -= bw + 8.0;
    }
    if up && !is_movie(show) {
        let strong = UI.s.weighted(Weight::SemiBold);
        let uw = ui.text(Rect::new(right - 80.0, r.y, 80.0, r.h), "Up next", &strong, pal.on_secondary_container, Align::Right);
        right -= uw + 16.0;
    }

    // file name
    let name = Rect::new(r.x + name_x, r.y, (right - r.x - name_x).max(0.0), r.h);
    match ep.files.first() {
        Some(f) => {
            let b = ui.tx.baseline_in(name.y, name.h, &HINT.s);
            ui.tx.draw_middle_ellipsis(ui.p, &f.file_name, name.x, b, name.w, &HINT.s, sub.fade(a));
        }
        None => {
            ui.text(name, "Not downloaded", &HINT.s, sub.fade(a), Align::Left);
        }
    }

    // the checkbox sits on top of the row
    let watched = ep.number <= show.progress;
    let cb = ui.checkbox(id("ep-check", n), Rect::new(r.x + 5.0, r.y + (r.h - 40.0) / 2.0, 40.0, 40.0), watched);
    if cb.clicked {
        out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode: toggle_target(show.progress, n) }));
        out.push(Action::Toast(toggle_toast(show.progress, n), ToastKind::Info));
    } else if resp.clicked && playable {
        out.push(Action::Play { key: key.clone(), episode: n });
    }
}

/// A made-up shelf entry with episodes, for `TANA_BOOT=show-demo` screenshots (no engine runs
/// in headless mode, so the boot shelf has no episodes).
pub fn demo_shelf(base: &Shelf) -> Shelf {
    use tana_core::parse::ParsedName;
    let Some(mut show) = base.shows.iter().find(|s| s.folder.is_some()).cloned() else { return Shelf::default() };
    let file = |n: u32, size: u64| VideoFile {
        path: format!("/demo/Show - {n:02}.mkv").into(),
        file_name: format!("[SubsPlease] Demo Show - {n:02} (1080p) [3C1F9A{n:02}].mkv"),
        size,
        modified: 0,
        parsed: ParsedName { episode: Some(n), ..Default::default() },
        in_subfolder: false,
    };
    show.episodes = (1..=8)
        .map(|n| Episode {
            number: n,
            files: match n {
                3 => Vec::new(),
                6 => vec![file(n, 1_300_000_000).into(), file(n, 700_000_000).into()],
                _ => vec![file(n, 1_400_000_000).into()],
            },
            aired: true,
        })
        .collect();
    show.extras = vec![file(0, 90_000_000).into()];
    show.progress = 5;
    show.next_episode = Some(6);
    show.unwatched_downloaded = 3;
    show.total_episodes = Some(12);
    show.title = "Blue Box Season 2".into();
    show.list_status = Some(tana_core::model::ListStatus::Current);
    {
        let m = std::sync::Arc::make_mut(show.media.get_or_insert_with(Default::default));
        m.id = 178_680;
        m.title_romaji = "Ao no Hako 2nd Season".into();
        m.format = Some("TV".into());
        m.season = Some("FALL".into());
        m.season_year = Some(2025);
        m.episodes = Some(12);
        m.average_score = Some(82);
        m.cover_color.get_or_insert_with(|| "#e4a15d".into());
        m.next_airing = Some((9, tana_core::model::now() + 2 * 86_400));
        m.description = Some(
            "Taiki Inomata is a first-year student who spends his mornings practising badminton, and Chinatsu Kano is the senior he has quietly admired from the gym next door.<br><br>When circumstances put them under one roof, the distance between a boy chasing a goal and a girl chasing her own begins to shrink, one practice and one quiet walk home at a time. It&#039;s a slow burn."
                .into(),
        );
    }
    Shelf { shows: vec![show], provisional: false, ..base.clone() }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tana_core::library::ProgressSource;
    use tana_core::model::{ListStatus, Media};
    use tana_core::scan::FolderScan;

    fn ep(n: u32, files: usize) -> Episode {
        let f = VideoFile {
            path: "/x.mkv".into(),
            file_name: "x.mkv".into(),
            size: 1,
            modified: 0,
            parsed: Default::default(),
            in_subfolder: false,
        };
        Episode { number: n, files: vec![f.into(); files], aired: true }
    }

    fn show() -> Show {
        Show {
            key: ShowKey::Media(1),
            title: "Blue Box".into(),
            media: Some(std::sync::Arc::new(Media {
                id: 1,
                title_romaji: "Ao no Hako".into(),
                format: Some("TV".into()),
                season: Some("FALL".into()),
                season_year: Some(2025),
                episodes: Some(12),
                average_score: Some(82),
                ..Default::default()
            })),
            folder: Some(FolderScan { path: "/x".into(), name: "x".into(), files: vec![], modified: 0, category: String::new() }),
            list_status: Some(ListStatus::Current),
            episodes: vec![ep(4, 1), ep(5, 1), ep(6, 2), ep(7, 1), ep(8, 0)],
            extras: vec![],
            offset: 0,
            offset_manual: false,
            progress: 5,
            progress_source: ProgressSource::Local,
            next_episode: Some(6),
            unwatched_downloaded: 2,
            total_episodes: Some(12),
            last_file_at: 0,
            last_watched_at: 0,
            poster: None,
            banner: None,
            category: String::new(),
            more_folders: Vec::new(),
            shares_folder: false,
        }
    }

    #[test]
    fn row_states() {
        let s = show();
        let kinds: Vec<_> = s.episodes.iter().map(|e| row_kind(&s, e)).collect();
        assert_eq!(kinds, [RowKind::Watched, RowKind::Watched, RowKind::UpNext, RowKind::Normal, RowKind::Missing]);
        assert_eq!(listed(&s).count(), 5);
    }

    #[test]
    fn aired_label_counts_back_weekly_from_the_next_airing() {
        let mut s = show();
        let now = 1_000_000_000;
        let day = 86_400;
        std::sync::Arc::make_mut(s.media.as_mut().unwrap()).next_airing = Some((9, now + 2 * day));
        assert_eq!(aired_label(&s, 8, now).as_deref(), Some("Aired 5 days ago"));
        assert_eq!(aired_label(&s, 7, now).as_deref(), Some("Aired 12 days ago"));
        assert_eq!(aired_label(&s, 9, now), None, "the next one has not aired");
        std::sync::Arc::make_mut(s.media.as_mut().unwrap()).next_airing = Some((9, now + 6 * day));
        assert_eq!(aired_label(&s, 8, now).as_deref(), Some("Aired yesterday"));
        std::sync::Arc::make_mut(s.media.as_mut().unwrap()).next_airing = None;
        assert_eq!(aired_label(&s, 8, now), None);
    }

    #[test]
    fn checkbox_marks_up_to_and_unmarks_from() {
        assert_eq!(toggle_target(5, 8), 8);
        assert_eq!(toggle_target(5, 5), 4);
        assert_eq!(toggle_target(5, 1), 0);
        assert_eq!(toggle_toast(5, 8), "Marked episodes 1 to 8 watched");
        assert_eq!(toggle_toast(0, 1), "Marked episode 1 watched");
        assert_eq!(toggle_toast(5, 3), "Watched up to episode 2");
        assert_eq!(toggle_toast(1, 1), "Progress reset");
    }

    #[test]
    fn facts_and_text() {
        let mut s = show();
        let text = |s: &Show| facts(s, 0).into_iter().map(|(a, b)| a + &b).collect::<Vec<_>>();
        assert_eq!(text(&s), ["Watching", "TV", "82% score", "12 episodes"]);
        std::sync::Arc::make_mut(s.media.as_mut().unwrap()).next_airing = Some((9, 2 * 86_400));
        assert_eq!(text(&s)[1], "Ep 9 airs in 2 days");
        assert_eq!(subtitle(&s).as_deref(), Some("Ao no Hako, Fall 2025"));
        assert_eq!(watched(&s).map(|w| w.0).as_deref(), Some("5/12 watched"));
        assert_eq!(primary(&s, 0), Primary::Play(6, false));
        let mut no_folder = s.clone();
        no_folder.folder = None;
        assert_eq!(primary(&no_folder, 0), Primary::LinkFolder);
        let mut done = s;
        done.next_episode = None;
        done.unwatched_downloaded = 0;
        assert!(matches!(primary(&done, 0), Primary::UpToDate(_)));
    }

    #[test]
    fn description_and_sizes() {
        assert_eq!(plain_text("A <i>quiet</i> story.<br><br>It&#039;s &quot;good&quot;.<br>"), "A quiet story.\nIt's \"good\".");
        assert_eq!(human_size(1_400_000_000), "1.4 GB");
        assert_eq!(human_size(512), "512 B");
        assert_eq!(human_size(250_000_000), "250 MB");
    }
}
