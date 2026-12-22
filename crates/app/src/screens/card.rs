//! The poster card, the grid and the card menu.

use tana_core::engine::Command;
use tana_core::library::{Shelf, Show};
use crate::clock::now;
use tana_kit::ui::id;
use tana_kit::{Align, Button, ButtonSize, ButtonVariant, Color, Cursor, Grid, Icon, Key, MenuItem, MenuResult, Motion, Rect, Source, TextStyle, Ui, Weight};

use crate::action::Action;
use crate::state::{AppState, CardMenu, Route, Sheet};
use crate::theme::*;

// ---- derived text and colour ---------------------------------------------------------------

pub fn poster_key(show: &Show) -> Option<u64> {
    show.media.as_ref().map(|m| m.id as u64)
}

pub fn is_movie(show: &Show) -> bool {
    show.media.as_ref().is_some_and(|m| m.format.as_deref() == Some("MOVIE"))
}

/// The left caption line.
pub fn meta_left(show: &Show, now: i64) -> String {
    if show.is_greyed() {
        return "No folder linked".into();
    }
    if show.media.is_none() {
        return "Not matched".into();
    }
    if is_movie(show) {
        return if show.progress >= 1 { "Watched" } else { "Unwatched" }.into();
    }
    if let Some(ep) = show.next_episode {
        return match show.unwatched_downloaded {
            0 | 1 => format!("Ep {ep} next"),
            n => format!("Ep {ep} next, {n} ready"),
        };
    }
    if show.total_episodes.is_some_and(|t| t > 0 && show.progress >= t) {
        return "All watched".into();
    }
    if let Some(ep) = show.next_missing() {
        return format!("Ep {ep} not downloaded");
    }
    if let Some((ep, when)) = airing(show, now) {
        return format!("Ep {ep} {when}");
    }
    "Up to date".into()
}

/// The next episode still to air and when: `(12, "airs in 5 days")`.
pub fn airing(show: &Show, now: i64) -> Option<(u32, String)> {
    let (ep, at) = show.media.as_ref()?.next_airing?;
    let secs = at - now;
    if secs <= 0 {
        return None;
    }
    crate::clock::until(at, now);
    let when = match secs / 3600 {
        0..=23 => format!("airs in {} h", (secs / 3600).max(1)),
        24..=47 => "airs tomorrow".into(),
        h => format!("airs in {} days", h / 24),
    };
    Some((ep, when))
}

/// The bytes of the leading episode ("Ep 8") of a `meta_left` line, 0 when it has none.
fn episode_prefix(line: &str) -> usize {
    line.strip_prefix("Ep ").map_or(0, |n| 3 + n.find(|c: char| !c.is_ascii_digit()).unwrap_or(n.len()))
}

/// A `meta_left` line in `r`: the episode in SemiBold `strong`, the rest in `st` and `rest`.
pub fn meta_line(ui: &mut Ui, r: Rect, line: &str, st: &TextStyle, rest: Color, strong: Color) {
    let (episode, tail) = line.split_at(episode_prefix(line));
    let w = if episode.is_empty() { 0.0 } else { ui.text(r, episode, &st.weighted(Weight::SemiBold), strong, Align::Left) };
    ui.text(Rect::new(r.x + w, r.y, (r.w - w).max(0.0), r.h), tail, st, rest, Align::Left);
}

/// The right caption: `5/12`, `7/?`, or the year for a film.
pub fn meta_right(show: &Show) -> String {
    if show.is_greyed() || show.media.is_none() {
        return String::new();
    }
    if is_movie(show) {
        return show.media.as_ref().and_then(|m| m.start_year.or(m.season_year)).map(|y| y.to_string()).unwrap_or_default();
    }
    match show.total_episodes {
        Some(t) => format!("{}/{t}", show.progress),
        None if show.progress > 0 => format!("{}/?", show.progress),
        None => String::new(),
    }
}

fn srgb_to_lin(c: f32) -> f32 {
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}
fn lin_to_srgb(c: f32) -> f32 {
    if c <= 0.003_130_8 { 12.92 * c } else { 1.055 * c.powf(1.0 / 2.4) - 0.055 }
}

/// kisetsu's `posterTextColor` (dark): the AniList cover colour in OKLCH, L 0.80 and C clamped to
/// 0.08..0.17 at the same hue, fitted into sRGB; `NO_TINT` when the colour is nearly grey (the
/// card then uses the scheme's `primary`, which follows the user's seed).
pub fn title_tint(show: &Show) -> Color {
    let hex = show.media.as_ref().and_then(|m| m.cover_color.as_deref()).and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok());
    let Some(hex) = hex else { return NO_TINT };
    let ch = |s: u32| srgb_to_lin(((hex >> s) & 0xFF) as f32 / 255.0);
    let (r, g, b) = (ch(16), ch(8), ch(0));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let chroma = a.hypot(bb);
    if chroma < 0.03 {
        return NO_TINT;
    }
    let hue = bb.atan2(a);
    let mut c = chroma.clamp(0.08, 0.17);
    for _ in 0..40 {
        let (a, b) = (c * hue.cos(), c * hue.sin());
        let (l_, m_, s_) = (0.8 + 0.396_337_78 * a + 0.215_803_76 * b, 0.8 - 0.105_561_346 * a - 0.063_854_17 * b, 0.8 - 0.089_484_18 * a - 1.291_485_5 * b);
        let (l3, m3, s3) = (l_ * l_ * l_, m_ * m_ * m_, s_ * s_ * s_);
        let rgb = [
            4.076_741_7 * l3 - 3.307_711_6 * m3 + 0.230_969_93 * s3,
            -1.268_438 * l3 + 2.609_757_4 * m3 - 0.341_319_4 * s3,
            -0.004_196_086 * l3 - 0.703_418_6 * m3 + 1.707_614_7 * s3,
        ];
        if rgb.iter().all(|v| (-0.001..=1.001).contains(v)) || c < 0.005 {
            let q = |v: f32| (lin_to_srgb(v.clamp(0.0, 1.0)) * 255.0 + 0.5) as u32;
            return Color::rgb(q(rgb[0]) << 16 | q(rgb[1]) << 8 | q(rgb[2]));
        }
        c *= 0.92;
    }
    NO_TINT
}

/// The colour a show's own accents are generated from, `0xRRGGBB`: read from its images, else
/// AniList's cover colour.
pub fn show_seed(show: &Show) -> Option<u32> {
    show.accent_seed().map(rgb_u32)
}

/// No colour of the show's own: transparent, drawn as the scheme's `primary`.
pub const NO_TINT: Color = Color(0);

/// The card hover fade (controls, caption, title tint): an effects spring soft enough to read
/// as a fade (about 160 ms to 90%), never overshooting.
const HOVER_FADE: Motion = Motion { stiffness: 600.0, damping: 1.0 };

// ---- drawing -------------------------------------------------------------------------------

const PREFETCH: f32 = 36.0;

/// True when `r` is within `mx`/`my` of the visible clip: worth drawing or decoding.
pub fn near(ui: &Ui, r: Rect, mx: f32, my: f32) -> bool {
    let c = ui.p.clip_rect();
    !r.intersect(&Rect::new(c.x - mx, c.y - my, c.w + 2.0 * mx, c.h + 2.0 * my)).is_empty()
}

/// Sizes the image cache to `cards` decoded posters (the visible ones plus look-ahead) and
/// `extra` bytes of other pictures on the page.
pub fn set_budget(st: &mut AppState, cards: usize, extra: usize) {
    let (w, h) = st.poster_px();
    if let Some(c) = &mut st.images {
        c.set_budget(cards.max(4) * (w * h * 4) as usize + extra);
        c.trim();
    }
}

/// The loading state of a page: a heading block and a row of poster-sized blocks on
/// `surface-container`. Static (nothing animates), so the page costs no frames while it waits.
pub fn skeleton_rows(ui: &mut Ui, view: Rect, rows: usize) {
    let mut y = view.y + 20.0;
    for _ in 0..rows {
        ui.p.fill_rounded_rect(Rect::new(GUTTER, y + 8.0, 200.0, 24.0), 12.0, surface_container());
        y += 48.0;
        let n = (((view.w - GUTTER) / (CARD_W + CARD_GAP)).floor() as usize).max(1);
        for i in 0..n {
            let x = GUTTER + i as f32 * (CARD_W + CARD_GAP);
            ui.p.fill_rounded_rect(Rect::new(x, y, CARD_W, CARD_H), POSTER_RADIUS, surface_container());
            ui.p.fill_rounded_rect(Rect::new(x + 8.0, y + CARD_H + 13.0, CARD_W * 0.55, 12.0), 6.0, surface_container());
            ui.p.fill_rounded_rect(Rect::new(x + 8.0, y + CARD_H + 35.0, CARD_W * 0.85, 14.0), 7.0, surface_container());
        }
        y += CARD_TOTAL_H + 24.0;
        if y > view.bottom() {
            break;
        }
    }
}

/// Asks for the show's banner when there is none yet, once per run.
pub fn want_banner(st: &mut AppState, out: &mut Vec<Action>, show: &Show) {
    if let Some(mid) = show.media.as_ref().map(|m| m.id)
        && show.banner.is_none()
        && !st.banners.contains_key(&mid)
        && st.banners_asked.insert(mid)
    {
        out.push(Action::Engine(Command::WantBanner { media_id: mid }));
    }
}

/// The widget id of the card of `shelf.shows[idx]` in the row or grid `scope`.
pub fn card_id(scope: u32, idx: usize) -> tana_kit::widgets::Id {
    id("card", scope << 16 | idx as u32)
}

/// Where an arrow key sends the focus: `focused` is `(row, column)` in rows of `lens` cards.
/// Left and right stay in the row, up and down keep the column (or the row's last card).
pub fn arrow_move(ui: &mut Ui, focused: (usize, usize), lens: &[usize]) -> Option<(usize, usize)> {
    use tana_kit::Key;
    let (row, col) = focused;
    let mut to = None;
    if ui.key(Key::Right, false, false) && col + 1 < lens[row] {
        to = Some((row, col + 1));
    } else if ui.key(Key::Left, false, false) && col > 0 {
        to = Some((row, col - 1));
    } else if ui.key(Key::Down, false, false) {
        to = (row + 1..lens.len()).find(|&r| lens[r] > 0).map(|r| (r, col.min(lens[r] - 1)));
    } else if ui.key(Key::Up, false, false) {
        to = (0..row).rev().find(|&r| lens[r] > 0).map(|r| (r, col.min(lens[r] - 1)));
    }
    to
}

/// One card at `(x, y)`; `idx` indexes `shelf.shows`, `scope` tells rows apart for ids.
pub fn card(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, shelf: &Shelf, idx: usize, scope: u32, (x, y): (f32, f32)) {
    let show = &shelf.shows[idx];
    let rect = Rect::new(x, y, CARD_W, CARD_TOTAL_H);
    let poster = Rect::new(x, y, CARD_W, CARD_H);
    let (pw, ph) = st.poster_px();
    let image = match (poster_key(show), &show.poster, st.images.as_mut()) {
        (Some(k), Some(path), Some(cache)) if near(ui, poster, PREFETCH, PREFETCH) => {
            let image = cache.get(k);
            if image.is_none() && !cache.knows(k) {
                cache.request(k, Source::Thumbed(path.clone()), pw, ph);
            }
            image
        }
        _ => None,
    };
    if !ui.visible(rect) {
        return;
    }
    let greyed = show.folder.is_none();
    let n = scope << 16 | idx as u32;
    let (cid, pid, lid) = (id("card", n), id("card-play", n), id("card-link", n));
    let resp = ui.control(cid, rect);
    if resp.hovered {
        ui.set_cursor(Cursor::Pointer);
    }
    // keyboard focus on the card or one of its controls counts as hover, so Tab can walk from
    // the card to Play without it vanishing under the focus
    let focused = [cid, pid, lid].iter().any(|&i| ui.is_focused(i));
    let hover = st.force_hover == Some(idx) || ui.hover_any(&[cid, pid, lid]) || focused;
    // where a right click on the card or its controls, or the menu key, asks for the menu
    let mut menu_at = None;
    // the show page's banner (and the colours read from it) is fetched ahead
    if hover {
        want_banner(st, out, show);
    }
    if resp.clicked {
        out.push(Action::Open(Route::Show(show.key.clone())));
        st.flight = Some(crate::state::Flight::new(show.key.clone(), poster, POSTER_RADIUS, false));
    }

    // `p` plays the focused card's next episode
    if !greyed && ui.is_focused(cid) && let Some(ep) = show.next_episode && ui.key(Key::Char('p'), false, false) {
        out.push(Action::Play { key: show.key.clone(), episode: ep });
    }
    if resp.context_clicked {
        menu_at = Some(menu_at_pointer(ui));
    } else if focused && ui.key(Key::Menu, false, false) {
        menu_at = Some(Rect::new(x + CARD_W - 40.0, y + 8.0, 32.0, 32.0));
    }

    // poster (left to the flight while it comes back here from the show page)
    let flying = st.flight_target(&show.key, true, poster, POSTER_RADIUS);
    let fade = ui.animate(id("card-hover", n), f32::from(hover), HOVER_FADE).clamp(0.0, 1.0);
    // caught up: the art steps back (mostly grey, a little dimmer) and takes its colour back
    // with the hover
    let caught_up = !greyed && show.media.is_some() && show.next_episode.is_none();
    let mute = if caught_up { 1.0 - fade } else { 0.0 };
    match &image {
        _ if flying => {}
        Some(img) if greyed => ui.p.draw_image(img, poster, POSTER_RADIUS, 0.45, true),
        Some(img) => ui.p.draw_image_toned(img, poster, POSTER_RADIUS, 1.0 - 0.2 * mute, 0.75 * mute),
        None => {
            ui.p.fill_rounded_rect(poster, POSTER_RADIUS, surface_container_low());
            if show.media.is_none() {
                let name = &show.title;
                let lines = ui.tx.wrap(name, CARD_W - 28.0, 6, &POSTER_NAME.s);
                let top = poster.bottom() - 14.0 - lines.len() as f32 * POSTER_NAME.lh;
                for (i, line) in lines.iter().enumerate() {
                    let b = ui.tx.baseline_in(top + i as f32 * POSTER_NAME.lh, POSTER_NAME.lh, &POSTER_NAME.s);
                    ui.tx.draw(ui.p, line, x + 14.0, b, &POSTER_NAME.s, on_surface());
                }
            }
        }
    }
    if !flying {
        if let Some(v) = watch_fraction(show) {
            let tint = st.tints.get(idx).copied().filter(|c| c.alpha() > 0).unwrap_or_else(primary);
            progress_band(ui, poster, v, caught_up, tint);
        }
        ui.p.stroke_rounded_rect(poster, POSTER_RADIUS, edge());
    }
    ui.focus_ring(cid, poster, POSTER_RADIUS);

    // the hover control, Play (or Link folder), fades in and out with the hover (the poster
    // itself never moves); it takes clicks only while the card is hovered
    if hover || fade > 0.002 {
        if greyed {
            if hover {
                let btn = Button::new(lid, "Link folder").variant(ButtonVariant::Filled).size(ButtonSize::S);
                let w = btn.width(ui);
                let b = btn.show(ui, poster.centered(w, 40.0));
                if b.clicked {
                    out.push(Action::OpenSheet(Sheet::ShowSettings(show.key.clone())));
                }
                if b.context_clicked {
                    menu_at = Some(menu_at_pointer(ui));
                }
            }
        } else if let Some(ep) = show.next_episode {
            let luma = image.as_deref().map(centre_luma);
            if play_burst(ui, (pid, n), poster, (hover, fade), luma, || out.push(Action::Play { key: show.key.clone(), episode: ep })) {
                menu_at = Some(menu_at_pointer(ui));
            }
        }
    }
    if let Some(anchor) = menu_at {
        out.push(Action::CardMenu(Some(CardMenu { key: show.key.clone(), anchor })));
    }

    // caption: meta and title fade with the same spring; only the title takes the show's tint
    if !ui.visible(Rect::new(x, y + CARD_H, CARD_W, CARD_TOTAL_H - CARD_H + 4.0)) {
        return;
    }
    let meta_c = on_surface_variant().lerp(on_surface(), fade);
    let (tx, tw) = (x + 8.0, CARD_W - 16.0);
    let line = Rect::new(tx, y + CARD_H + 10.0, tw, CARD_META.lh);
    let right = meta_right(show);
    let rw = if right.is_empty() { 0.0 } else { ui.text(line, &right, &CARD_META.s, meta_c, Align::Right) + 8.0 };
    meta_line(ui, Rect::new(line.x, line.y, line.w - rw, line.h), &meta_left(show, now()), &CARD_META.s, meta_c, on_surface());
    let rest = if greyed { on_surface_variant() } else { on_surface() };
    let tint = st.tints.get(idx).copied().filter(|c| c.alpha() > 0).unwrap_or_else(primary);
    ui.text_wrapped(Rect::new(tx, y + CARD_H + 32.0, tw, 0.0), 2, CARD_TITLE.lh, &show.title, &CARD_TITLE.s, rest.lerp(tint, fade));
}

/// The anchor of a menu opened with the mouse: its top left corner lands on the pointer (menus
/// align their right edge with the anchor's).
fn menu_at_pointer(ui: &Ui) -> Rect {
    let (x, y) = ui.mouse();
    Rect::new(x + MENU_W, y, 0.0, 0.0)
}

const MENU_W: f32 = 288.0;

/// How much of a show is watched, 0..=1, for the band on its poster: of AniList's episode count,
/// else of the episodes on disk (full when caught up with them). `None` hides the band: films,
/// shows not started, unmatched ones and ones with no folder.
pub fn watch_fraction(show: &Show) -> Option<f32> {
    if show.folder.is_none() || show.media.is_none() || is_movie(show) || show.progress == 0 {
        return None;
    }
    let of = match show.total_episodes {
        Some(t) if t > 0 => t,
        _ if show.next_episode.is_none() => show.progress,
        _ => show.progress + show.unwatched_downloaded.max(1),
    };
    Some((show.progress as f32 / of as f32).min(1.0))
}

/// The watch progress along the poster's bottom edge, laid out like an M3 linear progress
/// indicator: a 6 px ground of `surface` at 85% (its top 2 px keep the bar off the art), then
/// the indicator, a 4 px gap and the track on the 4 px row under it (no stop dot: the poster's
/// edge already marks the end). The show's
/// tint marks something left to watch; caught up, the band turns to the neutral outline roles.
fn progress_band(ui: &mut Ui, poster: Rect, v: f32, caught_up: bool, tint: Color) {
    const BAND: f32 = 6.0;
    const ROW: f32 = 4.0;
    const GAP: f32 = 4.0;
    const MIN_FILL: f32 = 16.0;
    let (ind, track) = if caught_up { (outline(), outline_variant()) } else { (tint, surface().lerp(tint, 0.3)) };
    let band = Rect::new(poster.x, poster.bottom() - BAND, poster.w, BAND);
    let row_y = poster.bottom() - ROW;
    // the poster's own rounded shape, clipped to the band, gives the band its corners
    ui.p.push_clip(band);
    ui.p.fill_rounded_rect(poster, POSTER_RADIUS, surface().fade(0.85));
    ui.p.pop_clip();
    ui.p.push_clip(Rect::new(poster.x, row_y, poster.w, ROW));
    if v >= 1.0 {
        ui.p.fill_rounded_rect(poster, POSTER_RADIUS, ind);
    } else {
        let wi = (poster.w * v).round().max(MIN_FILL);
        // indicator: square under the left corner's clip, rounded at its leading end
        ui.p.push_clip(Rect::new(poster.x, row_y, wi - ROW / 2.0, ROW));
        ui.p.fill_rounded_rect(poster, POSTER_RADIUS, ind);
        ui.p.pop_clip();
        ui.p.fill_rounded_rect(Rect::new(poster.x + wi - ROW, row_y, ROW, ROW), ROW / 2.0, ind);
        let tx = poster.x + wi + GAP;
        if tx < poster.right() {
            ui.p.push_clip(Rect::new(tx, row_y, poster.right() - tx, ROW));
            ui.p.fill_rounded_rect(poster, POSTER_RADIUS, track);
            ui.p.pop_clip();
        }
    }
    ui.p.pop_clip();
}

/// The card's Play control: a soft burst on `primary-container` in the middle of the poster.
/// It grows in (0.7 to 1, fast spatial spring) as it fades in; hovered, its lobes turn half a
/// step and take the hover state layer; pressed, it shrinks a little. Returns whether it was
/// right-clicked.
fn play_burst(ui: &mut Ui, (pid, n): (tana_kit::widgets::Id, u32), poster: Rect, (hover, fade): (bool, f32), art_luma: Option<f32>, mut play: impl FnMut()) -> bool {
    const R: f32 = 30.0;
    const LOBES: f32 = 10.0;
    let (cx, cy) = (poster.x + poster.w / 2.0, poster.y + poster.h / 2.0);
    let hit = Rect::new(cx - R, cy - R, 2.0 * R, 2.0 * R);
    let mut context = false;
    if hover {
        let resp = ui.control(pid, hit);
        if resp.hovered {
            ui.set_cursor(Cursor::Pointer);
        }
        ui.tooltip(&resp, "Play");
        if resp.clicked {
            play();
        }
        context = resp.context_clicked;
    }
    let grow = ui.animate_from(id("card-burst", n), 0.0, f32::from(hover), Motion::SPATIAL_FAST);
    let over = ui.animate(id("card-burst-over", n), f32::from(ui.hovered(pid)), Motion::SPATIAL_DEFAULT);
    let press = ui.animate(id("card-burst-press", n), f32::from(ui.held_id(pid)), Motion::SPATIAL_FAST);
    let r = R * (0.7 + 0.3 * grow) * (1.0 - 0.08 * press);
    let turn = over * std::f32::consts::PI / LOBES;
    // the container role that stands out from the art behind it: the dark container on light
    // art, the light primary on dark art
    let (bg, fg) = if art_luma.is_some_and(|l| l < 0.3) { (primary(), on_primary()) } else { (primary_container(), on_primary_container()) };
    let fill = bg.lerp(fg, 0.08 * over.clamp(0.0, 1.0));
    tana_kit::m3::fill_burst(ui.p, cx, cy, r, LOBES, 0.08, turn, fill.fade(fade));
    ui.icon_sized(Rect::new(cx - 12.0, cy - 12.0, 24.0, 24.0), Icon::Play, 24.0, fg.fade(fade), false);
    ui.focus_ring(pid, hit, R);
    context
}

/// Mean luma (0..1) of the middle of a poster, where the Play burst sits: a sparse sample of
/// the decoded pixels, no allocation.
fn centre_luma(img: &tana_kit::Image) -> f32 {
    let (w, h) = (img.w as usize, img.h as usize);
    let (x0, x1, y0, y1) = (w * 3 / 8, w * 5 / 8, h * 3 / 8, h * 5 / 8);
    let (mut sum, mut n) = (0u32, 0u32);
    for y in (y0..y1).step_by(3) {
        for x in (x0..x1).step_by(3) {
            let p = img.px[y * w + x];
            sum += (((p >> 16) & 0xFF) * 54 + ((p >> 8) & 0xFF) * 183 + (p & 0xFF) * 19) >> 8;
            n += 1;
        }
    }
    if n == 0 { 0.5 } else { sum as f32 / n as f32 / 255.0 }
}

/// The columns of a card grid `view_w` wide: as many as fit with a gap of 12; the gap spreads up
/// to 28, then the grid stays left aligned.
fn columns(view_w: f32) -> Grid {
    let mut g = Grid::justified(GUTTER, view_w - 2.0 * GUTTER, CARD_W, CARD_TOTAL_H, 12.0, 28.0);
    g.gap = g.gap.min(28.0);
    g
}

/// A grid of cards for `indices` (into `shelf.shows`) starting at `y0`; returns its height. Only
/// cards near the visible area are drawn or decoded.
pub fn grid(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, shelf: &Shelf, indices: &[usize], scope: u32, (y0, view_w): (f32, f32)) -> f32 {
    let g = columns(view_w);
    let pitch = g.item_h + g.row_gap;
    let clip = ui.p.clip_rect();
    // Count only rows whose poster can intersect the extended viewport,
    // including partially visible posters at either end.
    let rows_visible = ((clip.h + CARD_H + 2.0 * PREFETCH) / pitch).ceil() as usize;
    set_budget(st, g.cols * rows_visible, 0);
    let first = ((clip.y - PREFETCH - y0 - g.item_h) / pitch).ceil() as usize;
    let end = ((clip.bottom() + PREFETCH - y0) / pitch).ceil() as usize;
    for (i, &idx) in indices.iter().enumerate().take(end * g.cols).skip(first * g.cols) {
        let r = g.cell(i, y0);
        if near(ui, r, 0.0, PREFETCH) {
            card(ui, st, out, shelf, idx, scope, (r.x, r.y));
        }
    }
    // arrows move the focus between the cards of the grid
    let n = indices.len();
    if ui.arrow_pending() && let Some(i) = indices.iter().position(|&idx| ui.is_focused(card_id(scope, idx))) {
        let lens: Vec<usize> = (0..g.rows(n)).map(|r| g.cols.min(n - r * g.cols)).collect();
        if let Some((r, c)) = arrow_move(ui, (i / g.cols, i % g.cols), &lens) {
            let j = r * g.cols + c;
            ui.focus_by_key(card_id(scope, indices[j]));
            ui.scroll_into_view(g.cell(j, y0).inset(-8.0));
        }
    }
    g.height(n)
}

/// The open card menu, drawn over everything else.
#[inline(never)]
pub fn menu_overlay(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let Some(m) = st.card_menu.clone() else { return };
    let Some(show) = st.show(&m.key) else {
        out.push(Action::CardMenu(None));
        return;
    };
    // Segmented menu: a header naming the show and where it stands, then what to do with the
    // next episode (Play first, in `primary`), then the show itself (folder, settings).
    enum Item {
        Play(u32),
        Mark(u32),
        Folder,
        Settings,
        Link,
    }
    let mut items: Vec<(Item, String, Icon)> = Vec::new();
    if let (Some(_), Some(ep)) = (&show.folder, show.next_episode) {
        let play = if is_movie(show) { "Play movie".to_string() } else { format!("Play episode {ep}") };
        items.push((Item::Play(ep), play, Icon::Play));
        items.push((Item::Mark(ep), if is_movie(show) { "Mark watched".into() } else { format!("Mark episode {ep} watched") }, Icon::Check));
    }
    let first_of_show = items.len();
    if show.folder.is_some() {
        items.push((Item::Folder, "Open folder".into(), Icon::Folder));
    } else if show.media.is_some() {
        items.push((Item::Link, "Link folder".into(), Icon::Link));
    }
    items.push((Item::Settings, "Show settings".into(), Icon::Sliders));
    let folder = show.folder.as_ref().map(|f| f.path.clone());
    let list: Vec<MenuItem> = items
        .iter()
        .enumerate()
        .map(|(i, (it, l, ic))| {
            let mut m = MenuItem::new(l).icon(*ic);
            if matches!(it, Item::Play(_)) {
                m = m.primary();
            }
            if i == first_of_show && i > 0 {
                m = m.group();
            }
            m
        })
        .collect();
    let line = match show.total_episodes {
        Some(t) if show.media.is_some() && !is_movie(show) && !show.is_greyed() => format!("{} of {t} watched", show.progress),
        _ => meta_left(show, now()),
    };
    match ui.menu_headed("card-menu", m.anchor, MENU_W, (&show.title, &line), &list) {
        MenuResult::Open => {}
        MenuResult::Dismissed => out.push(Action::CardMenu(None)),
        MenuResult::Chosen(i) => {
            out.push(Action::CardMenu(None));
            match items[i].0 {
                Item::Play(ep) => out.push(Action::Play { key: m.key, episode: ep }),
                Item::Settings | Item::Link => out.push(Action::OpenSheet(Sheet::ShowSettings(m.key))),
                Item::Folder => out.extend(folder.map(Action::OpenFolder)),
                Item::Mark(ep) => out.push(Action::MarkWatched { key: m.key, episode: ep }),
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tana_core::library::{ProgressSource, ShowKey};
    use tana_core::model::Media;

    fn show(cover: Option<&str>) -> Show {
        Show {
            key: ShowKey::Media(1),
            title: "T".into(),
            media: Some(Media { id: 1, cover_color: cover.map(String::from), episodes: Some(12), ..Default::default() }.into()),
            folder: None,
            list_status: None,
            episodes: Vec::new(),
            extras: Vec::new(),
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
    fn captions() {
        let mut s = show(None);
        s.folder = Some(tana_core::scan::FolderScan { path: "/x".into(), name: "x".into(), files: vec![], modified: 0, category: String::new() });
        assert_eq!(meta_left(&s, 0), "Ep 6 next, 2 ready");
        assert_eq!(&meta_left(&s, 0)[..episode_prefix(&meta_left(&s, 0))], "Ep 6");
        assert_eq!(episode_prefix("Up to date"), 0);
        assert_eq!(meta_right(&s), "5/12");
        s.total_episodes = None;
        assert_eq!(meta_right(&s), "5/?");
        s.next_episode = None;
        s.unwatched_downloaded = 0;
        assert_eq!(meta_left(&s, 0), "Up to date");
        s.total_episodes = Some(12);
        s.progress = 12;
        assert_eq!(meta_left(&s, 0), "All watched");
    }

    #[test]
    fn grid_gaps_stop_spreading_at_28() {
        let g = columns(1280.0);
        assert_eq!((g.cols, g.gap), (6, 28.0));
        let g = columns(1200.0);
        assert_eq!((g.cols, g.gap), (6, 14.0));
        assert_eq!(columns(300.0).cols, 1);
    }

    #[test]
    fn tint_is_light_and_keeps_the_hue() {
        assert_eq!(title_tint(&show(None)), NO_TINT);
        assert_eq!(title_tint(&show(Some("#808080"))), NO_TINT);
        let c = title_tint(&show(Some("#d4501e"))).0;
        let (r, g, b) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
        assert!(r > g && g > b && r > 150, "{r} {g} {b}");
    }
}
