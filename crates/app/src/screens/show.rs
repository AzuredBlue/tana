//! Show page: banner, poster, title and facts, the play button, synopsis,
//! the episode list with watched toggles, other files and the folder controls.
//!
//! The banner is decoded here only (at the drawn width, in steps of 160 px so a window drag does
//! not decode on every frame) and dropped by `State::leave` when the page closes.

use std::collections::HashSet;
use std::sync::Arc;

use tana_core::engine::Command;
use tana_core::library::{Episode, Shelf, Show, ShowKey};
use crate::clock::now;
use tana_core::scan::VideoFile;
use tana_kit::ui::id;
use tana_kit::{
    Align, Button, ButtonSize, ButtonVariant, Color, Cursor, GroupButton, Icon, IconButton, Image, ImageCache, ListItem, MenuItem, MenuResult, Motion,
    Palette, Rect, Response, Scroll, Source, Ui, shape,
};

use super::card;
use crate::action::Action;
use crate::state::{AppState, Route, Sheet, ToastKind};
use crate::theme::*;

thread_local! {
    /// The page's accent scheme while it changes (page enter, colours read later).
    static ACCENT_FADE: std::cell::Cell<Option<SeedFade>> = const { std::cell::Cell::new(None) };
}

/// Cache keys of banners: poster keys are AniList ids, so this bit keeps them apart.
const BANNER_KEY: u64 = 1 << 40;
const BANNER_H: f32 = 240.0;
const ROW_H: f32 = 56.0;
const TEXT_X: f32 = 240.0;
/// M3 shape `large increased`: the cover on the show page (posters in grids stay at 16).
pub const COVER_RADIUS: f32 = 20.0;
/// Gap between connected list rows.
const ROW_GAP: f32 = shape::CONNECTED_GAP;

#[derive(Default)]
pub struct State {
    scroll: Scroll,
    key: Option<ShowKey>,
    synopsis_open: bool,
    menu: bool,
    /// Episodes whose other files are listed.
    expanded: HashSet<u32>,
    /// Logical width the banner was last requested at (0: none).
    banner_w: u32,
    banner_key: Option<u64>,
    /// Where the poster was last drawn, while it was on screen (a flight back starts there).
    pub poster_rect: Option<Rect>,
    /// The page opened before the first scan: the episode list fades in when it arrives.
    opened_early: bool,
}

impl State {
    /// The page closed: forget it and free the banner.
    pub fn leave(&mut self, images: Option<&mut ImageCache>) {
        if let (Some(k), Some(c)) = (self.banner_key.take(), images) {
            c.remove(k);
        }
        self.key = None;
        self.poster_rect = None;
        self.opened_early = false;
        self.banner_w = 0;
        self.menu = false;
        self.synopsis_open = false;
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

/// The fact columns, label and value; missing ones are left out.
pub fn facts(show: &Show) -> Vec<(&'static str, String)> {
    let mut f = Vec::new();
    if let Some(m) = &show.media {
        if let Some(format) = &m.format {
            f.push(("Format", format_label(format)));
        }
        let aired = match (&m.season, m.season_year.or(m.start_year)) {
            (Some(s), Some(y)) => Some(format!("{} {y}", title_case(s))),
            (None, Some(y)) => Some(y.to_string()),
            _ => None,
        };
        if let Some(a) = aired {
            f.push(("Aired", a));
        }
        if let Some(e) = m.episodes.filter(|_| !is_movie(show)) {
            f.push(("Episodes", e.to_string()));
        }
        if let Some(s) = m.average_score {
            f.push(("Score", format!("{s}%")));
        }
    }
    if let Some(l) = show.list_status {
        f.push(("List", l.label().to_string()));
    }
    f
}

fn is_movie(show: &Show) -> bool {
    show.media.as_ref().is_some_and(|m| m.format.as_deref() == Some("MOVIE"))
}

/// The other-language title, when it differs from the one shown.
fn alt_title(show: &Show) -> Option<String> {
    let m = show.media.as_ref()?;
    [Some(m.title_romaji.as_str()), m.title_english.as_deref(), m.title_native.as_deref()]
        .into_iter()
        .flatten()
        .find(|t| !t.is_empty() && !t.eq_ignore_ascii_case(&show.title))
        .map(String::from)
}

/// "5 of 12 watched", "5 watched" or nothing.
pub fn watched_text(show: &Show) -> Option<String> {
    if is_movie(show) {
        return None;
    }
    match (show.progress, show.total_episodes) {
        (p, Some(t)) => Some(format!("{p} of {t} watched")),
        (p, None) if p > 0 => Some(format!("{p} watched")),
        _ => None,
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
    /// The app scheme: controls that are not the show's own (back, settings, open folder).
    base: Palette,
    /// The banner-fade tint read from the banner, and how far it has faded in.
    tint: Option<(Color, f32)>,
    banner: Option<Arc<Image>>,
    poster: Option<Arc<Image>>,
    provisional: bool,
    lift: f32,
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

    // images: the poster is the card's, the banner is decoded at the width drawn
    let scale = st.scale;
    let (pw, ph) = st.poster_px();
    let banner_path = show.banner.as_ref().or_else(|| media_id.and_then(|m| st.banners.get(&m)));
    let want_w = (((view.w / 160.0).ceil() * 160.0).min(1600.0)) as u32;
    let poster_src = card::poster_key(show).zip(show.poster.as_ref());
    let (mut banner, mut poster) = (None, None);
    if let Some(cache) = st.images.as_mut() {
        if let (Some(mid), Some(path)) = (media_id, banner_path) {
            let k = BANNER_KEY | mid as u64;
            if st.show.banner_w < want_w {
                cache.remove(k);
                st.show.banner_w = want_w;
            }
            st.show.banner_key = Some(k);
            banner = cache.get(k);
            if banner.is_none() && !cache.knows(k) {
                cache.request(k, Source::Thumbed(path.clone()), (want_w as f32 * scale).round() as u32, (BANNER_H * scale).round() as u32);
            }
        }
        if let Some((k, path)) = poster_src {
            poster = cache.get(k);
            if poster.is_none() && !cache.knows(k) {
                cache.request(k, Source::Thumbed(path.clone()), pw, ph);
            }
        }
        // the page needs the banner, its poster and a few for the way back
        let banner_bytes = (st.show.banner_w as f32 * scale * BANNER_H * scale * 4.0) as usize;
        cache.set_budget(banner_bytes + 8 * (pw * ph * 4) as usize);
        cache.trim();
    }

    let enter = ui.animate_from(id("show-enter", 0), 1.0, 0.0, Motion::EFFECTS_DEFAULT);
    let lift = ui.animate_from(id("show-lift", 0), 16.0, 0.0, Motion::SPATIAL_DEFAULT);
    // per-show accent roles: from the colours read from the show's images (else AniList's
    // cover colour), harmonized with the app seed; the surfaces stay on the app scheme. The page fades its accents
    // in from the app's, and fades again if the colours are read while it is open.
    let base = ui.pal;
    let seed = show.accent_seed().map(rgb_u32);
    let target = match seed.and_then(cached_accents) {
        Some(a) => a.blend_into(&base, 1.0),
        None => base,
    };
    let owner = media_id.map_or(u64::MAX, |m| m as u64);
    let mut fade = ACCENT_FADE.take();
    ui.pal = SeedFade::step(&mut fade, ui, "show-accent", owner, fade_key(seed), base, target);
    ACCENT_FADE.set(fade);
    // the banner fades into the page through the show's tint, so the page carries on from it
    let tint_c = show.tint_seed().map(|c| harmonized(rgb_u32(c)));
    let tint_t = ui.animate(id("show-tint", owner as u32), f32::from(tint_c.is_some()), Motion::EFFECTS_DEFAULT).clamp(0.0, 1.0);
    let tint = tint_c.map(|c| (c, tint_t));
    let page = Page {
        show,
        key: &key,
        tint,
        base,
        banner,
        poster,
        provisional: shelf.provisional,
        lift,
    };

    let mut scroll = std::mem::take(&mut st.show.scroll);
    let mut menu_anchor = None;
    ui.vscroll(id("show-scroll", 0), view, &mut scroll, |ui, y0| draw(ui, st, out, &page, view, y0, &mut menu_anchor));
    st.show.scroll = scroll;
    if enter > 0.004 {
        ui.p.fill_rect(view, surface().fade(enter));
    }
    ui.pal = base;

    if st.show.menu
        && let Some(anchor) = menu_anchor
    {
        let items = [
            MenuItem::new("Mark all watched").icon(Icon::CheckAll).enabled(!shelf.provisional),
            MenuItem::new("Reset progress").icon(Icon::Reset).enabled(!shelf.provisional),
        ];
        match ui.menu("episodes-menu", anchor, 240.0, &items) {
            MenuResult::Open => {}
            MenuResult::Dismissed => st.show.menu = false,
            MenuResult::Chosen(i) => {
                st.show.menu = false;
                let all = show.total_episodes.unwrap_or_else(|| show.episodes.iter().map(|e| e.number).max().unwrap_or(0));
                let (episode, msg) = if i == 0 { (all, "Marked all episodes watched") } else { (0, "Progress reset") };
                out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode }));
                out.push(Action::Toast(msg.into(), ToastKind::Info));
            }
        }
    }
}

/// Draws the page from `y0` and returns its height.
fn draw(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, pg: &Page, view: Rect, y0: f32, menu_anchor: &mut Option<Rect>) -> f32 {
    let (show, key) = (pg.show, pg.key);
    let w = view.w;
    let media = show.media.as_ref();

    // banner: dimmed, with the page's one gradient fading it into the ground
    if let Some(img) = &pg.banner {
        let iw = img.w as f32 / st.scale;
        ui.p.draw_image(img, Rect::new((w - iw) / 2.0, y0, iw, BANNER_H), 0.0, 1.0, false);
        // dimmed with, then faded through, a dark shade of the banner's own tint (when read),
        // ending on the page ground: one fade in two stops
        let ground = surface();
        let shade = match pg.tint {
            Some((c, t)) => ground.lerp(c, 0.35 * t),
            None => ground,
        };
        ui.p.fill_rect(Rect::new(0.0, y0, w, BANNER_H), shade.fade(0.35));
        let mid = y0 + 40.0 + (BANNER_H - 40.0) * 0.55;
        ui.p.fill_gradient_v(Rect::new(0.0, y0 + 40.0, w, mid - y0 - 40.0), shade.fade(0.0), shade.fade(0.85));
        ui.p.fill_gradient_v(Rect::new(0.0, mid, w, y0 + BANNER_H - mid), shade.fade(0.85), ground);
    }
    let accent = ui.pal;
    ui.pal = pg.base;
    let back = Rect::new(GUTTER, y0 + 16.0, 40.0, 40.0);
    ui.p.fill_rounded_rect(back, 20.0, hud());
    if IconButton::new(id("show-back", 0), Icon::ChevronLeft).fit(40.0).show(ui, back).clicked {
        out.push(Action::Back);
    }
    let settings = Button::new(id("show-settings", 0), "Show settings").icon(Icon::Sliders).variant(ButtonVariant::Tonal).size(ButtonSize::S);
    let sw = settings.width(ui);
    if settings.show(ui, Rect::new(w - GUTTER - sw, y0 + 16.0, sw, 40.0)).clicked {
        out.push(Action::OpenSheet(Sheet::ShowSettings(key.clone())));
    }
    ui.pal = accent;

    // poster
    let poster = Rect::new(GUTTER, y0 + 120.0, CARD_W, CARD_H);
    let greyed = show.folder.is_none();
    st.show.poster_rect = Some(poster).filter(|r| r.bottom() > view.y && r.y < view.bottom());
    // while the poster flies in from its card, the flight draws it
    let flying = st.flight_target(key, false, poster, COVER_RADIUS);
    match &pg.poster {
        _ if flying => {}
        Some(img) => ui.p.draw_image(img, poster, COVER_RADIUS, if greyed { 0.45 } else { 1.0 }, greyed),
        None => {
            ui.p.fill_rounded_rect(poster, COVER_RADIUS, surface_container());
            if media.is_none() {
                // the folder name at the bottom left, as on its card
                let lines = ui.tx.wrap(&show.title, CARD_W - 28.0, 6, &POSTER_NAME.s).len();
                let top = poster.bottom() - 14.0 - lines as f32 * POSTER_NAME.lh;
                ui.text_wrapped(Rect::new(poster.x + 14.0, top, CARD_W - 28.0, 0.0), 6, POSTER_NAME.lh, &show.title, &POSTER_NAME.s, on_surface());
            }
        }
    }
    if !flying {
        ui.p.stroke_rounded_rect(poster, COVER_RADIUS, edge());
    }

    // title, facts and actions rise a little as the page comes in
    let ty = y0 + pg.lift;
    let text_w = (w - TEXT_X - GUTTER).max(100.0);
    // a long title wraps to three lines, growing upwards over the banner so nothing below moves;
    // with an AniList entry, room is kept after its last line for the link button
    let link_w = if media.is_some() { 48.0 } else { 0.0 };
    let title_w = text_w - link_w;
    let wrapped = ui.tx.wrap(&show.title, title_w, 3, &SHOW_TITLE.s);
    let lines = wrapped.len().max(1);
    let title_top = ty + 164.0 - (lines - 1) as f32 * SHOW_TITLE.lh;
    ui.text_wrapped(Rect::new(TEXT_X, title_top, title_w, 0.0), 3, SHOW_TITLE.lh, &show.title, &SHOW_TITLE.s, on_surface());
    if let Some(m) = media {
        let last = wrapped.last().map_or(0.0, |l| ui.measure(l, &SHOW_TITLE.s));
        let r = Rect::new(TEXT_X + last + 8.0, ty + 164.0 + (SHOW_TITLE.lh - 40.0) / 2.0, 40.0, 40.0);
        // the show's soft accent, the text colour while the pointer is on it
        let id = id("show-anilist", 0);
        let mut pal = ui.pal;
        pal.on_surface_variant = if ui.hovered(id) { on_surface() } else { pal.primary };
        let plain = std::mem::replace(&mut ui.pal, pal);
        let b = IconButton::new(id, Icon::Link).fit(40.0).show(ui, r);
        ui.pal = plain;
        ui.tooltip(&b, "Open on AniList");
        if b.clicked {
            out.push(Action::OpenUrl(format!("https://anilist.co/anime/{}", m.id)));
        }
    }
    if let Some(alt) = alt_title(show) {
        ui.text(Rect::new(TEXT_X, ty + 212.0, text_w, SHOW_ALT_TITLE.lh), &alt, &SHOW_ALT_TITLE.s, on_surface_variant(), Align::Left);
    }
    // a folder with no AniList entry says so where the facts would be, with the way to fix it
    if media.is_none() && show.folder.is_some() {
        let note = "Not matched with an AniList entry.";
        let nw = ui.text(Rect::new(TEXT_X, ty + 252.0, text_w, 24.0), note, &BODY.s, on_surface_variant(), Align::Left);
        let accent = std::mem::replace(&mut ui.pal, pg.base);
        let b = Button::new(id("show-match", 0), "Find a match").variant(ButtonVariant::Text).size(ButtonSize::XS);
        if b.show_at(ui, TEXT_X + nw + 4.0, ty + 248.0).clicked {
            out.push(Action::OpenSheet(Sheet::ShowSettings(key.clone())));
        }
        ui.pal = accent;
    }
    // the facts sit in one `surface-container-high` card, no separators
    let facts = facts(show);
    if !facts.is_empty() {
        let cols: Vec<f32> = facts.iter().map(|(label, value)| ui.measure(value, &LABEL_LARGE.s).max(ui.measure(label, &LABEL_MEDIUM.s))).collect();
        let cw = cols.iter().sum::<f32>() + 32.0 * (cols.len() - 1) as f32 + 40.0;
        ui.p.fill_rounded_rect(Rect::new(TEXT_X, ty + 242.0, cw, 56.0), 20.0, surface_container_high());
        let mut x = TEXT_X + 20.0;
        for ((label, value), cw) in facts.iter().zip(&cols) {
            ui.text(Rect::new(x, ty + 252.0, *cw, 16.0), label, &LABEL_MEDIUM.s, on_surface_variant(), Align::Left);
            ui.text(Rect::new(x, ty + 268.0, *cw, 20.0), value, &LABEL_LARGE.s, on_surface(), Align::Left);
            x += cw + 32.0;
        }
    }
    // actions: a connected group, the main one filled with the show's primary
    let mut ax = TEXT_X;
    let ay = ty + 316.0;
    // Before the first scan the saved shelf still knows the next episode, so Play is there at
    // once (it plays as soon as the folders are read); "up to date" needs the episode list.
    let known = match primary(show, now()) {
        p @ (Primary::Play(..) | Primary::LinkFolder) => Some(p),
        p if !pg.provisional => Some(p),
        _ => None,
    };
    if let Some(p) = known {
        match p {
            Primary::Play(ep, movie) => {
                let label = if movie { "Play movie".to_string() } else { format!("Play episode {ep}") };
                let items = [
                    GroupButton::new(&label, ButtonVariant::Filled).icon(Icon::Play),
                    GroupButton::new("Mark watched", ButtonVariant::Tonal).icon(Icon::Check),
                    GroupButton::new("", ButtonVariant::Tonal).icon(Icon::More),
                ];
                let (hit, r) = ui.connected_group(0x5348_4752, ax, ay, &items);
                match hit {
                    Some(0) => out.push(Action::Play { key: key.clone(), episode: ep }),
                    Some(1) => {
                        out.push(Action::Engine(Command::SetProgress { key: key.clone(), episode: ep }));
                        out.push(Action::Toast(toggle_toast(show.progress, ep), ToastKind::Info));
                    }
                    Some(_) => st.show.menu = !st.show.menu,
                    None => {}
                }
                *menu_anchor = Some(Rect::new(r.right() - 48.0, r.y, 48.0, 48.0));
                ax = r.right() + 16.0;
            }
            Primary::UpToDate(text) => {
                let items = [GroupButton::new("", ButtonVariant::Tonal).icon(Icon::More)];
                let (hit, r) = ui.connected_group(0x5348_4752, ax, ay, &items);
                if hit.is_some() {
                    st.show.menu = !st.show.menu;
                }
                *menu_anchor = Some(r);
                ax = r.right() + 16.0;
                ax += ui.text(Rect::new(ax, ay, text_w, 48.0), &text, &UI.s, on_surface_variant(), Align::Left) + 16.0;
            }
            Primary::LinkFolder => {
                let items = [GroupButton::new("Link folder", ButtonVariant::Filled).icon(Icon::Link)];
                let (hit, r) = ui.connected_group(0x5348_4752, ax, ay, &items);
                if hit.is_some() {
                    out.push(Action::OpenSheet(Sheet::ShowSettings(key.clone())));
                }
                ax = r.right() + 16.0;
            }
            Primary::None => {}
        }
    }
    // "All watched" already says it
    let all = show.total_episodes.is_some_and(|t| t > 0 && show.progress >= t);
    if let Some(t) = watched_text(show).filter(|_| !all) {
        ui.text(Rect::new(ax, ay, (w - ax - GUTTER).max(0.0), 48.0), &t, &UI.s, on_surface_variant(), Align::Left);
    }

    // synopsis
    let sy = y0 + 380.0;
    let mut end = sy;
    if let Some(desc) = media.and_then(|m| m.description.as_deref()) {
        let text = plain_text(desc);
        let sw = text_w.min(640.0);
        let lines = ui.tx.wrap(&text, sw, 400, &SHOW_SYNOPSIS.s);
        let more = lines.len() > 4;
        let shown = if st.show.synopsis_open { lines.len() } else { lines.len().min(4) };
        for (i, line) in lines.iter().take(shown).enumerate() {
            let cut = more && !st.show.synopsis_open && i + 1 == shown;
            let s = if cut { format!("{}\u{2026}", line.trim_end()) } else { line.clone() };
            ui.text(Rect::new(TEXT_X, sy + i as f32 * SHOW_SYNOPSIS.lh, sw + 8.0, SHOW_SYNOPSIS.lh), &s, &SHOW_SYNOPSIS.s, on_surface_variant(), Align::Left);
        }
        end = sy + shown as f32 * SHOW_SYNOPSIS.lh;
        if more {
            let label = if st.show.synopsis_open { "Less" } else { "More" };
            let b = Button::new(id("synopsis-more", 0), label).variant(ButtonVariant::Text).size(ButtonSize::XS);
            // the label starts at the text edge
            if b.show_at(ui, TEXT_X - 12.0, end + 2.0).clicked {
                st.show.synopsis_open = !st.show.synopsis_open;
            }
            end += 34.0;
        }
    }

    let mut y = end.max(y0 + 390.0) + 32.0;
    y = episodes(ui, st, out, pg, view, y);
    y + 32.0 - y0
}

/// The "Episodes" section (or its replacement); returns the y below it.
fn episodes(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, pg: &Page, view: Rect, mut y: f32) -> f32 {
    let (show, key) = (pg.show, pg.key);
    let w = view.w;
    let Some(folder) = &show.folder else {
        if show.media.is_some() {
            ui.text(Rect::new(GUTTER, y, w - 2.0 * GUTTER, 24.0), "No folder linked. Choose the folder this show is saved in.", &BODY.s, on_surface_variant(), Align::Left);
            let b = Button::new(id("episodes-link", 0), "Link folder").variant(ButtonVariant::Filled).size(ButtonSize::S);
            if b.show_at(ui, GUTTER, y + 40.0).clicked {
                out.push(Action::OpenSheet(Sheet::ShowSettings(key.clone())));
            }
            return y + 80.0;
        }
        return y;
    };

    // header: heading and count, then the folder path, Open folder and the progress menu
    // a film lists its files, not the parts AniList may count for it
    let movie = is_movie(show);
    let rows = listed(show).filter(|e| !movie || !e.files.is_empty());
    let count = rows.clone().count();
    let b = ui.tx.baseline_in(y, 40.0, &ROW_HEADING.s);
    let tw = ui.tx.draw(ui.p, if movie { "Files" } else { "Episodes" }, GUTTER, b, &ROW_HEADING.s, ui.pal.primary);
    if !pg.provisional && !movie {
        ui.tx.draw(ui.p, &count.to_string(), GUTTER + tw + 10.0, b, &ROW_COUNT.s, on_surface_variant());
    }
    let open = Button::new(id("open-folder", 0), "Open folder").icon(Icon::Folder).variant(ButtonVariant::Tonal).size(ButtonSize::S);
    let ow = open.width(ui);
    let or = Rect::new(w - GUTTER - ow, y, ow, 40.0);
    let accent = std::mem::replace(&mut ui.pal, pg.base);
    if open.show(ui, or).clicked {
        out.push(Action::OpenFolder(folder.path.clone()));
    }
    ui.pal = accent;
    let path = tidy_path(&folder.path);
    let pw = ui.measure(&path, &HINT.s).min(360.0).min((or.x - GUTTER - tw - 80.0).max(0.0));
    let pb = ui.tx.baseline_in(y, 40.0, &HINT.s);
    ui.tx.draw_middle_ellipsis(ui.p, &path, or.x - 16.0 - pw, pb, pw, &HINT.s, on_surface_variant());
    y += 48.0;
    let list_top = y;

    if pg.provisional {
        // Placeholder rows where the episodes will be, about as many as the saved shelf
        // expects, so the list fills in place instead of pushing the page about.
        let expect = (show.progress + show.unwatched_downloaded).clamp(1, 12) as usize;
        let rect = |i: usize| Rect::new(GUTTER, y + i as f32 * (ROW_H + ROW_GAP), w - 2.0 * GUTTER, ROW_H);
        for i in 0..expect {
            let r = rect(i);
            if ui.visible(r) {
                ui.p.fill_rounded_rect4(r, shape::connected(i, expect, 16.0, 4.0), surface_container_low());
            }
        }
        return y + expect as f32 * (ROW_H + ROW_GAP);
    }
    if count == 0 {
        ui.text(Rect::new(GUTTER, y + 16.0, w - 2.0 * GUTTER, 24.0), "No video files in this folder yet.", &BODY.s, on_surface_variant(), Align::Left);
        y += 56.0;
    }

    let mut toggled = Vec::new();
    for (ri, ep) in rows.enumerate() {
        if y >= view.bottom() && st.show.expanded.is_empty() {
            y += (count - ri) as f32 * (ROW_H + ROW_GAP);
            break;
        }
        let rect = Rect::new(GUTTER, y, w - 2.0 * GUTTER, ROW_H);
        if ui.visible(rect) {
            // an expanded row is followed by its other files, so its bottom corners are small
            let open = st.show.expanded.contains(&ep.number) && ep.files.len() > 1;
            episode_row(ui, out, pg, ep, rect, (ri, count), open, st.show.expanded.contains(&ep.number), &mut toggled);
        }
        y += ROW_H + ROW_GAP;
        if st.show.expanded.contains(&ep.number) {
            for (i, f) in ep.files.iter().enumerate().skip(1) {
                let r = Rect::new(GUTTER, y, w - 2.0 * GUTTER, 48.0);
                if ui.visible(r) {
                    let rid = id("ep-alt", ep.number << 8 | i as u32);
                    let resp = ui.control(rid, r);
                    // the last file of the last episode closes the list with round corners
                    let last = ri + 1 == count && i + 1 == ep.files.len();
                    let radii = if last { [4.0, 4.0, 16.0, 16.0] } else { [4.0; 4] };
                    ui.p.fill_rounded_rect4(r, radii, surface_container_low());
                    ui.state_layer4(&resp, r, radii, on_surface());
                    ui.focus_ring_inset(rid, r, 4.0);
                    file_cells(ui, f, Rect::new(r.x + 108.0, r.y, r.w - 108.0 - 16.0, r.h), on_surface_variant());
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
        y += 32.0;
        let hb = ui.tx.baseline_in(y, 40.0, &ROW_HEADING.s);
        ui.tx.draw(ui.p, "Other files", GUTTER, hb, &ROW_HEADING.s, ui.pal.primary);
        y += 48.0;
        let n = show.extras.len();
        for (i, f) in show.extras.iter().enumerate() {
            let r = Rect::new(GUTTER, y, w - 2.0 * GUTTER, 72.0);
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
            ui.p.fill_rect(Rect::new(0.0, list_top, w, y - list_top), surface().fade(a));
        }
    }
    y
}

/// A file's name (middle ellipsis) and its size at the right.
fn file_cells(ui: &mut Ui, f: &VideoFile, r: Rect, color: Color) {
    ui.text(Rect::new(r.right() - 72.0, r.y, 72.0, r.h), &human_size(f.size), &LABEL_MEDIUM.s, on_surface_variant(), Align::Right);
    let b = ui.tx.baseline_in(r.y, r.h, &UI.s);
    ui.tx.draw_middle_ellipsis(ui.p, &f.file_name, r.x, b, (r.w - 72.0 - 12.0).max(0.0), &UI.s, color);
}

#[allow(clippy::too_many_arguments)]
fn episode_row(ui: &mut Ui, out: &mut Vec<Action>, pg: &Page, ep: &Episode, r: Rect, (i, count): (usize, usize), open: bool, expanded: bool, toggled: &mut Vec<u32>) {
    let (show, key) = (pg.show, pg.key);
    let n = ep.number;
    let kind = row_kind(show, ep);
    let playable = kind != RowKind::Missing;
    let resp = if playable { ui.control(id("ep", n), r) } else { Response { id: id("ep", n), rect: r, ..Default::default() } };
    // connected rows on `surface-container`; the next one to watch is a round `secondary-container`
    let up = kind == RowKind::UpNext;
    let mut radii = ui.connected_radii(resp.id, i, count, resp.hovered && playable);
    if open {
        (radii[2], radii[3]) = (4.0, 4.0);
    }
    let radii = if up { [28.0; 4] } else { radii };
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

    // number; a play icon under the pointer and on the next episode
    let num = Rect::new(r.x + 52.0, r.y, 40.0, r.h);
    if playable && (resp.hovered || up) {
        ui.icon(Rect::new(num.right() - 16.0, r.y, 16.0, r.h), Icon::Play, ink, false);
    } else {
        ui.text(num, &n.to_string(), &CARD_TITLE.s, on_surface().fade(a), Align::Right);
    }

    // right side, from the edge inwards: size, files toggle, "Up next"
    let mut right = r.right() - 16.0;
    if let Some(f) = ep.files.first() {
        ui.text(Rect::new(right - 72.0, r.y, 72.0, r.h), &human_size(f.size), &LABEL_MEDIUM.s, sub.fade(a), Align::Right);
    }
    right -= 72.0 + 12.0;
    if ep.files.is_empty()
        && let Some(t) = aired_label(show, n, now())
    {
        // an aired episode without a file says when it aired, in the size column
        ui.text(Rect::new(r.right() - 16.0 - 132.0, r.y, 132.0, r.h), &t, &LABEL_MEDIUM.s, on_surface_variant().fade(a), Align::Right);
        right -= 60.0;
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
    if kind == RowKind::UpNext && !is_movie(show) {
        let uw = ui.text(Rect::new(right - 80.0, r.y, 80.0, r.h), "Up next", &LABEL_MEDIUM.semibold().s, pal.on_secondary_container, Align::Right);
        right -= uw + 12.0;
    }

    // file name
    let name = Rect::new(r.x + 108.0, r.y, (right - r.x - 108.0).max(0.0), r.h);
    match ep.files.first() {
        Some(f) => {
            let b = ui.tx.baseline_in(name.y, name.h, &UI.s);
            ui.tx.draw_middle_ellipsis(ui.p, &f.file_name, name.x, b, name.w, &UI.s, if up { ink } else { sub.fade(a) });
        }
        None => {
            ui.text(name, "Not downloaded", &UI.s, on_surface_variant().fade(a), Align::Left);
        }
    }

    // the checkbox sits on top of the row
    let watched = ep.number <= show.progress;
    let cb = ui.checkbox(id("ep-check", n), Rect::new(r.x + 8.0, r.y + (r.h - 40.0) / 2.0, 40.0, 40.0), watched);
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
        let s = show();
        let f = facts(&s);
        assert_eq!(f.iter().map(|(l, _)| *l).collect::<Vec<_>>(), ["Format", "Aired", "Episodes", "Score", "List"]);
        assert_eq!(f[1].1, "Fall 2025");
        assert_eq!(f[3].1, "82%");
        assert_eq!(watched_text(&s).as_deref(), Some("5 of 12 watched"));
        assert_eq!(alt_title(&s).as_deref(), Some("Ao no Hako"));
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
