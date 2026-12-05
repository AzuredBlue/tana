//! The poster card, the justified grid and the gear menu.

use tana_core::library::{Shelf, Show};
use tana_core::model::now;
use tana_kit::ui::id;
use tana_kit::{Align, Button, ButtonSize, ButtonVariant, Color, Cursor, Grid, IconButton, Icon, MenuItem, MenuResult, Motion, Rect, Source, Ui};

use crate::action::Action;
use crate::state::{AppState, CardMenu, Route, Sheet};
use crate::theme::*;

// ---- derived text and colour ---------------------------------------------------------------

pub fn poster_key(show: &Show) -> Option<u64> {
    show.media.as_ref().map(|m| m.id as u64)
}

fn is_movie(show: &Show) -> bool {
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
            0 | 1 => format!("Episode {ep} next"),
            n => format!("Episode {ep} next, {n} ready"),
        };
    }
    if let Some(ep) = show.next_missing() {
        return format!("Episode {ep} not downloaded");
    }
    if let Some((ep, at)) = show.media.as_ref().and_then(|m| m.next_airing) {
        let secs = at - now;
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
/// 0.08..0.17 at the same hue, fitted into sRGB; `ac-soft` when the colour is nearly grey.
pub fn title_tint(show: &Show) -> Color {
    let hex = show.media.as_ref().and_then(|m| m.cover_color.as_deref()).and_then(|c| u32::from_str_radix(c.trim_start_matches('#'), 16).ok());
    let Some(hex) = hex else { return AC_SOFT };
    let ch = |s: u32| srgb_to_lin(((hex >> s) & 0xFF) as f32 / 255.0);
    let (r, g, b) = (ch(16), ch(8), ch(0));
    let l = (0.412_221_46 * r + 0.536_332_55 * g + 0.051_445_995 * b).cbrt();
    let m = (0.211_903_5 * r + 0.680_699_5 * g + 0.107_396_96 * b).cbrt();
    let s = (0.088_302_46 * r + 0.281_718_85 * g + 0.629_978_7 * b).cbrt();
    let a = 1.977_998_5 * l - 2.428_592_2 * m + 0.450_593_7 * s;
    let bb = 0.025_904_037 * l + 0.782_771_77 * m - 0.808_675_77 * s;
    let chroma = a.hypot(bb);
    if chroma < 0.03 {
        return AC_SOFT;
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
    AC_SOFT
}

// ---- drawing -------------------------------------------------------------------------------

/// True when `r` is within `mx`/`my` of the visible clip: worth drawing or decoding.
pub fn near(ui: &Ui, r: Rect, mx: f32, my: f32) -> bool {
    let c = ui.p.clip_rect();
    !r.intersect(&Rect::new(c.x - mx, c.y - my, c.w + 2.0 * mx, c.h + 2.0 * my)).is_empty()
}

/// Sizes the poster cache to `cards` decoded posters (the visible ones plus look-ahead).
pub fn set_budget(st: &mut AppState, cards: usize) {
    let (w, h) = st.poster_px();
    if let Some(c) = &mut st.images {
        c.set_budget(cards.max(4) * (w * h * 4) as usize);
    }
}

/// The loading state of a page: a heading block and a row of poster-sized blocks on
/// `surface-container`. Static (nothing animates), so the page costs no frames while it waits.
pub fn skeleton_rows(ui: &mut Ui, view: Rect, rows: usize) {
    let mut y = view.y + 24.0;
    for _ in 0..rows {
        ui.p.fill_rounded_rect(Rect::new(GUTTER, y + 8.0, 200.0, 24.0), 12.0, SURFACE_CONTAINER);
        y += 48.0;
        let n = (((view.w - GUTTER) / (CARD_W + CARD_GAP)).floor() as usize).max(1);
        for i in 0..n {
            let x = GUTTER + i as f32 * (CARD_W + CARD_GAP);
            ui.p.fill_rounded_rect(Rect::new(x, y, CARD_W, CARD_H), POSTER_RADIUS, SURFACE_CONTAINER);
            ui.p.fill_rounded_rect(Rect::new(x, y + CARD_H + 12.0, CARD_W * 0.55, 12.0), 6.0, SURFACE_CONTAINER);
            ui.p.fill_rounded_rect(Rect::new(x, y + CARD_H + 32.0, CARD_W * 0.85, 14.0), 7.0, SURFACE_CONTAINER);
        }
        y += CARD_TOTAL_H + 32.0;
        if y > view.bottom() {
            break;
        }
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
        (Some(k), Some(path), Some(cache)) => {
            cache.request(k, Source::File(path.clone()), pw, ph);
            cache.get(k)
        }
        _ => None,
    };
    if !ui.visible(rect) {
        return;
    }
    let greyed = show.folder.is_none();
    let n = scope << 16 | idx as u32;
    let (cid, gid, pid, lid) = (id("card", n), id("card-gear", n), id("card-play", n), id("card-link", n));
    let resp = ui.control(cid, rect);
    if resp.hovered {
        ui.set_cursor(Cursor::Pointer);
    }
    let hover = st.force_hover == Some(idx) || ui.hover_any(&[cid, gid, pid, lid]) || ui.is_focused(cid);
    if resp.clicked {
        out.push(Action::Open(Route::Show(show.key.clone())));
    }

    // `p` plays the focused card's next episode
    if !greyed && ui.is_focused(cid) && let Some(ep) = show.next_episode && ui.key(tana_kit::Key::Char('p'), false, false) {
        out.push(Action::Play { key: show.key.clone(), episode: ep });
    }

    // poster
    match &image {
        Some(img) => ui.p.draw_image(img, poster, POSTER_RADIUS, if greyed { 0.45 } else { 1.0 }, greyed),
        None => {
            ui.p.fill_rounded_rect(poster, POSTER_RADIUS, SURFACE_CONTAINER_LOW);
            if show.media.is_none() {
                let name = &show.title;
                let lines = ui.tx.wrap(name, CARD_W - 28.0, 6, &POSTER_NAME.s).len();
                let top = poster.bottom() - 14.0 - lines as f32 * POSTER_NAME.lh;
                ui.text_wrapped(Rect::new(x + 14.0, top, CARD_W - 28.0, 0.0), 6, POSTER_NAME.lh, name, &POSTER_NAME.s, TEXT);
            }
        }
    }
    ui.p.stroke_rounded_rect(poster, POSTER_RADIUS, edge());
    ui.focus_ring(cid, poster, POSTER_RADIUS);

    // unwatched count
    if show.unwatched_downloaded > 0 && !greyed {
        let label = if show.unwatched_downloaded > 9 { "9+".to_string() } else { show.unwatched_downloaded.to_string() };
        let w = (ui.measure(&label, &BADGE.s) + 16.0).max(24.0);
        let b = Rect::new(x, y, w, 24.0);
        ui.p.fill_rounded_rect4(b, [POSTER_RADIUS, 0.0, POSTER_RADIUS, 0.0], PRIMARY_CONTAINER);
        ui.text(b, &label, &BADGE.s, ON_PRIMARY_CONTAINER, Align::Center);
    }

    // hover controls
    if hover {
        let gear = Rect::new(x + CARD_W - 40.0, y + 8.0, 32.0, 32.0);
        ui.p.fill_rounded_rect(gear, 16.0, if ui.hovered(gid) { hud_hover() } else { hud() });
        let g = IconButton::new(gid, Icon::Gear).size(ButtonSize::XS).show(ui, gear);
        if g.clicked {
            out.push(Action::CardMenu(Some(CardMenu { key: show.key.clone(), anchor: gear })));
        }
        let target = if greyed { None } else { show.next_episode };
        if greyed {
            let btn = Button::new(lid, "Link folder").variant(ButtonVariant::Filled).size(ButtonSize::S);
            let w = btn.width(ui);
            if btn.show(ui, poster.centered(w, 40.0)).clicked {
                out.push(Action::OpenSheet(Sheet::ShowSettings(show.key.clone())));
            }
        } else if let Some(ep) = target {
            let label = ep.to_string();
            let movie = is_movie(show);
            let btn = Button::new(pid, if movie { "" } else { label.as_str() }).icon(Icon::Play).variant(ButtonVariant::Filled).size(ButtonSize::XS).pad(if movie { 6.0 } else { 10.0 });
            let w = btn.width(ui);
            if btn.show(ui, Rect::new(poster.right() - 8.0 - w, poster.bottom() - 40.0, w, 32.0)).clicked {
                out.push(Action::Play { key: show.key.clone(), episode: ep });
            }
        }
    }

    // caption
    let meta_c = if hover { ON_SURFACE } else { ON_SURFACE_VARIANT };
    let right = meta_right(show);
    let rw = if right.is_empty() { 0.0 } else { ui.text(Rect::new(x, y + 280.0, CARD_W, 16.0), &right, &CARD_META.s, meta_c, Align::Right) + 8.0 };
    ui.text(Rect::new(x, y + 280.0, CARD_W - rw, 16.0), &meta_left(show, now()), &CARD_META.s, meta_c, Align::Left);
    // only the title colour reacts: an effects spring from rest to the show's tint
    let t = ui.animate(id("card-title", n), f32::from(hover), Motion::EFFECTS_DEFAULT);
    let rest = if greyed { TEXT_3 } else { TEXT };
    let title_c = rest.lerp(st.tints.get(idx).copied().unwrap_or(AC_SOFT), t);
    ui.text_wrapped(Rect::new(x, y + 300.0, CARD_W, 0.0), 2, CARD_TITLE.lh, &show.title, &CARD_TITLE.s, title_c);
}

/// A justified grid of cards for `indices` (into `shelf.shows`) starting at `(x0, y0)`; returns
/// its height. Only cards near the visible area are drawn or decoded.
pub fn grid(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, shelf: &Shelf, indices: &[usize], scope: u32, (y0, view_w): (f32, f32)) -> f32 {
    let g = Grid::justified(GUTTER, view_w - 2.0 * GUTTER, CARD_W, CARD_TOTAL_H, CARD_GAP, 28.0);
    let rows_visible = (st.content.h / (CARD_TOTAL_H + 28.0)).ceil() as usize + 2;
    set_budget(st, g.cols * rows_visible);
    for (i, &idx) in indices.iter().enumerate() {
        let r = g.cell(i, y0);
        if near(ui, r, 0.0, CARD_TOTAL_H + 28.0) {
            card(ui, st, out, shelf, idx, scope, (r.x, r.y));
        }
    }
    // arrows move the focus between the cards of the grid
    let n = indices.len();
    if let Some(i) = indices.iter().position(|&idx| ui.is_focused(card_id(scope, idx))) {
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
    enum Item {
        Settings,
        Folder,
        Mark(u32),
        Link,
    }
    let mut items: Vec<(Item, String, Icon)> = vec![(Item::Settings, "Show settings".into(), Icon::Sliders)];
    if show.folder.is_some() {
        items.push((Item::Folder, "Open folder".into(), Icon::Folder));
        if let Some(ep) = show.next_episode {
            items.push((Item::Mark(ep), format!("Mark episode {ep} watched"), Icon::Check));
        }
    } else if show.media.is_some() {
        items.push((Item::Link, "Link folder".into(), Icon::Link));
    }
    let folder = show.folder.as_ref().map(|f| f.path.clone());
    let list: Vec<MenuItem> = items.iter().map(|(_, l, i)| MenuItem::new(l).icon(*i)).collect();
    match ui.menu("card-menu", m.anchor, 240.0, &list) {
        MenuResult::Open => {}
        MenuResult::Dismissed => out.push(Action::CardMenu(None)),
        MenuResult::Chosen(i) => {
            out.push(Action::CardMenu(None));
            match items[i].0 {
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
            media: Some(Media { id: 1, cover_color: cover.map(String::from), episodes: Some(12), ..Default::default() }),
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
        }
    }

    #[test]
    fn captions() {
        let mut s = show(None);
        s.folder = Some(tana_core::scan::FolderScan { path: "/x".into(), name: "x".into(), files: vec![], modified: 0, category: String::new() });
        assert_eq!(meta_left(&s, 0), "Episode 6 next, 2 ready");
        assert_eq!(meta_right(&s), "5/12");
        s.total_episodes = None;
        assert_eq!(meta_right(&s), "5/?");
        s.next_episode = None;
        s.unwatched_downloaded = 0;
        assert_eq!(meta_left(&s, 0), "Up to date");
    }

    #[test]
    fn tint_is_light_and_keeps_the_hue() {
        assert_eq!(title_tint(&show(None)), AC_SOFT);
        assert_eq!(title_tint(&show(Some("#808080"))), AC_SOFT);
        let c = title_tint(&show(Some("#d4501e"))).0;
        let (r, g, b) = ((c >> 16) & 0xFF, (c >> 8) & 0xFF, c & 0xFF);
        assert!(r > g && g > b && r > 150, "{r} {g} {b}");
    }
}
