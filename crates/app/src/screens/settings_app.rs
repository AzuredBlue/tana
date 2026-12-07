//! App settings sheet: library folders, AniList username (required), sync,
//! player, after playing and titles. Everything is an M3 list, switch, button or field from the kit.

use tana_core::model::{AfterPlay, PlayerChoice, Settings, TitleLanguage};
use crate::clock::now;
use tana_kit::ui::id;
use tana_kit::{Align, Button, ButtonSize, ButtonVariant, FieldAction, GroupItem, Icon, ListItem, Rect, Scroll, TextField, Trailing, Ui};

use super::forms::{self, FIELD_H, ROW_GAP, ROW_H};
use super::sheet_frame;
use crate::action::Action;
use crate::picker::Target;
use crate::state::AppState;
use crate::theme::*;

#[derive(Default)]
pub struct State {
    pub scroll: Scroll,
    /// The username being typed; made from the saved one the first time the sheet draws.
    pub user: Option<TextField>,
}

/// The trimmed text of the username field when it holds a new, non-empty name.
fn pending_user(st: &AppState) -> Option<String> {
    let typed = st.settings_app.user.as_ref()?.text().trim().to_string();
    (!typed.is_empty() && typed != st.settings.anilist_user).then_some(typed)
}

/// Saves a name typed but not entered (closing the sheet must not lose it). The name is required:
/// an emptied field just gets the saved one back next time.
pub fn commit_user(st: &mut AppState) {
    if let Some(name) = pending_user(st) {
        let mut s = st.settings.clone();
        s.anilist_user = name;
        st.set_settings(s);
    }
}

/// After playing as two switches: at most one is on.
pub fn after_play_with(current: AfterPlay, which: AfterPlay, on: bool) -> AfterPlay {
    match (which, on) {
        (w, true) => w,
        (w, false) if current == w => AfterPlay::Stay,
        _ => current,
    }
}

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let body = sheet_frame(ui, st, out, "Settings");
    let mut field = st.settings_app.user.take().unwrap_or_else(|| {
        let mut f = TextField::new("");
        f.set_text(&st.settings.anilist_user);
        f
    });
    let mut scroll = std::mem::take(&mut st.settings_app.scroll);
    let (x, w) = (body.x + 24.0, body.w - 48.0);
    let settings = st.settings.clone();

    ui.vscroll(id("sa-scroll", 0), body, &mut scroll, |ui, y0| {
        let mut y = y0 + 24.0;

        // ---- library folders
        y = forms::section(ui, x, y, w, "Library folders", Some("Subfolders such as Seasonal or Movies become libraries by themselves."));
        let mut remove = None;
        if settings.library_dirs.is_empty() {
            y = forms::note(ui, x, y, w, "No folders yet.", on_surface_variant());
        }
        for (i, dir) in settings.library_dirs.iter().enumerate() {
            let missing = st.shelf.missing_dirs.contains(dir);
            let h = forms::folder_row_h(missing);
            if forms::folder_row(ui, i as u32, settings.library_dirs.len(), Rect::new(x, y, w, h), dir, missing) {
                remove = Some(i);
            }
            y += h + ROW_GAP;
        }
        if let Some(i) = remove {
            let mut s = settings.clone();
            s.library_dirs.remove(i);
            out.push(Action::SetSettings(Box::new(s)));
        }
        y += 8.0;
        forms::pick_button(ui, st, out, id("sa-add-folder", 0), "Add folder\u{2026}", Icon::Plus, Target::Library, ButtonVariant::Tonal, x, y);
        y += 40.0 + 12.0;
        y = forms::manual_path(ui, st, out, &Target::Library, x, y, w, true);
        y += 20.0;

        // ---- libraries: order and visibility
        if !st.libs.is_empty() {
            y = forms::section(ui, x, y, w, "Libraries", Some("Order the tabs, or hide a library from the tab bar and the home page."));
            y = libraries_section(ui, st, out, &settings, x, y, w) + 20.0;
        }

        // ---- AniList
        y = forms::section(ui, x, y, w, "AniList", Some("Required. tana matches your folders with your list by this name. Nothing is written to your account."));
        y += 12.0;
        let (status, tone) = forms::status_line(st);
        let error = (tone == forms::Tone::Error).then_some(status.as_str());
        let fr = Rect::new(x, y, w, FIELD_H);
        match ui.labeled_field(id("sa-user", 0), fr, "AniList username", &mut field, error) {
            FieldAction::Submit => {
                if let Some(name) = pending_user_from(&field, &settings) {
                    let mut s = settings.clone();
                    s.anilist_user = name;
                    out.push(Action::SetSettings(Box::new(s)));
                }
            }
            FieldAction::Escape => out.push(Action::CloseSheet),
            _ => {}
        }
        y += FIELD_H + if error.is_some() { 26.0 } else { 8.0 };
        if error.is_none() {
            y = forms::note(ui, x + 16.0, y, w - 16.0, &status, tone.color());
        }
        let can_save = pending_user_from(&field, &settings).is_some();
        let (save, nx) = forms::button(ui, id("sa-save", 0), "Save", None, ButtonVariant::Filled, can_save, x, y);
        if save.clicked && let Some(name) = pending_user_from(&field, &settings) {
            let mut s = settings.clone();
            s.anilist_user = name;
            out.push(Action::SetSettings(Box::new(s)));
        }
        let (sync, nx) = forms::button(ui, id("sa-sync", 0), "Sync now", Some(Icon::Refresh), ButtonVariant::Tonal, !st.status.syncing && !settings.anilist_user.is_empty(), nx, y);
        if sync.clicked {
            out.push(Action::SyncNow);
        }
        let last = match st.status.last_synced {
            Some(at) => format!("Last synced {}", forms::ago(at, now())),
            None if st.status.syncing => "Syncing\u{2026}".to_string(),
            None => "Not synced yet".to_string(),
        };
        let mut tx = nx + 4.0;
        if st.status.syncing {
            ui.circular_progress(tx + 20.0, y + 20.0, false, None);
            tx += 44.0;
        }
        ui.text(Rect::new(tx, y, (x + w - tx).max(0.0), 40.0), &last, &HINT.s, on_surface_variant(), Align::Left);
        y += 40.0 + 28.0;

        // ---- player
        y = forms::section(ui, x, y, w, "Player", None);
        let system = match st.players.iter().find(|p| p.is_default) {
            Some(p) => format!("System default ({})", p.name),
            None => "System default".to_string(),
        };
        let mut next = None;
        let listed: Vec<_> = st.players.iter().enumerate().filter(|(_, p)| !p.is_default).collect();
        let custom = !listed.iter().any(|(_, p)| matches!(&settings.player, PlayerChoice::Command { program, .. } if *program == p.program)) && matches!(settings.player, PlayerChoice::Command { .. });
        let count = 1 + listed.len() + usize::from(custom);
        if forms::choice(ui, id("sa-player-system", 0), Rect::new(x, y, w, ROW_H), &system, settings.player == PlayerChoice::SystemDefault, (0, count)) {
            next = Some(PlayerChoice::SystemDefault);
        }
        y += ROW_H + ROW_GAP;
        for (n, (i, p)) in listed.into_iter().enumerate() {
            let selected = matches!(&settings.player, PlayerChoice::Command { program, .. } if *program == p.program);
            if forms::choice(ui, id("sa-player", i as u32), Rect::new(x, y, w, ROW_H), &p.name, selected, (n + 1, count)) {
                next = Some(PlayerChoice::Command { name: p.name.clone(), program: p.program.clone(), args: p.args.clone() });
            }
            y += ROW_H + ROW_GAP;
        }
        // A program chosen by hand (or one no longer detected) stays visible and selected.
        if custom && let PlayerChoice::Command { name, .. } = &settings.player {
            forms::choice(ui, id("sa-player-custom", 0), Rect::new(x, y, w, ROW_H), name, true, (count - 1, count));
            y += ROW_H + ROW_GAP;
        }
        if let Some(p) = next {
            let mut s = settings.clone();
            s.player = p;
            out.push(Action::SetSettings(Box::new(s)));
        }
        y += 8.0;
        forms::pick_button(ui, st, out, id("sa-choose-program", 0), "Choose a program\u{2026}", Icon::Folder, Target::Program, ButtonVariant::Tonal, x, y);
        y += 40.0 + 12.0;
        y = forms::manual_path(ui, st, out, &Target::Program, x, y, w, true);
        y += 20.0;

        // ---- after playing: two switches, at most one on
        y = forms::section(ui, x, y, w, "After playing", None);
        for (n, (label, which)) in [("Minimise tana", AfterPlay::Minimize), ("Close tana", AfterPlay::Close)].into_iter().enumerate() {
            let on = settings.after_play == which;
            let r = ui.list_item(Rect::new(x, y, w, ROW_H), ListItem::new(id("sa-after", n as u32), label).trailing(Trailing::Switch(on)).connected(n, 2));
            if r.row.clicked {
                let mut s = settings.clone();
                s.after_play = after_play_with(settings.after_play, which, !on);
                out.push(Action::SetSettings(Box::new(s)));
            }
            y += ROW_H + ROW_GAP;
        }
        y += 28.0;

        // ---- titles
        y = forms::section(ui, x, y, w, "Titles", None);
        // a connected button group: one toggle button per language
        let langs = [("English", TitleLanguage::English), ("Romaji", TitleLanguage::Romaji)];
        let items: Vec<GroupItem> = langs.iter().map(|(l, _)| GroupItem::new(l)).collect();
        let current = langs.iter().position(|(_, l)| *l == settings.title_language);
        if let (Some(i), _) = ui.button_group(0x7469_746C, x, y, ButtonSize::S, true, &items, current) {
            let mut s: Settings = settings.clone();
            s.title_language = langs[i].1;
            out.push(Action::SetSettings(Box::new(s)));
        }
        y += 40.0 + 28.0;

        // ---- colour
        y = forms::section(ui, x, y, w, "Colour", Some("Every colour in tana follows the one you pick."));
        let swatch_h = swatches_height(w);
        if let Some(seed) = swatches(ui, Rect::new(x, y, w, swatch_h), settings.theme_seed) {
            let mut s = settings.clone();
            s.theme_seed = seed;
            out.push(Action::SetSettings(Box::new(s)));
        }
        y += swatch_h + 28.0;

        // ---- motion
        y = forms::section(ui, x, y, w, "Motion", None);
        let on = settings.reduce_motion;
        let r = ui.list_item(Rect::new(x, y, w, ROW_H), ListItem::new(id("sa-motion", 0), "Reduce motion").trailing(Trailing::Switch(on)).connected(0, 1));
        if r.row.clicked {
            let mut s = settings.clone();
            s.reduce_motion = !on;
            out.push(Action::SetSettings(Box::new(s)));
        }
        y += ROW_H;
        y + 32.0 - y0
    });

    st.settings_app.scroll = scroll;
    st.settings_app.user = Some(field);
}

/// The library names after moving `from` to `to` (the order the tabs show).
pub fn moved(names: &[String], from: usize, to: usize) -> Vec<String> {
    let mut v = names.to_vec();
    if from < v.len() && to < v.len() {
        v.swap(from, to);
    }
    v
}

/// One row per library: name and count, move up and down, Hide or Show. Returns the y below.
fn libraries_section(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, settings: &Settings, x: f32, mut y: f32, w: f32) -> f32 {
    let names: Vec<String> = st.libs.iter().map(|l| l.name.clone()).collect();
    for (i, lib) in st.libs.iter().enumerate() {
        let r = Rect::new(x, y, w, LIB_ROW_H);
        let n = lib.count;
        let support = format!("{n} {}{}", if n == 1 { "show" } else { "shows" }, if lib.hidden { ", hidden" } else { "" });
        ui.list_item(r, ListItem::new(id("sa-lib", i as u32), &lib.name).supporting(&support).connected(i, names.len()));
        // controls at the right, over the row
        let label = if lib.hidden { "Show" } else { "Hide" };
        let b = Button::new(id("sa-lib-hide", i as u32), label).variant(ButtonVariant::Text).size(ButtonSize::XS);
        let bw = b.width(ui);
        let mut right = r.right() - 8.0;
        if b.show(ui, Rect::new(right - bw, y + 20.0, bw, 32.0)).clicked {
            let mut s = settings.clone();
            s.hidden_libraries.retain(|h| !h.eq_ignore_ascii_case(&lib.name));
            if !lib.hidden {
                s.hidden_libraries.push(lib.name.clone());
            }
            out.push(Action::SetSettings(Box::new(s)));
        }
        right -= bw + 4.0;
        let down = ui.icon_button(id("sa-lib-down", i as u32), Rect::new(right - 32.0, y + 20.0, 32.0, 32.0), Icon::ChevronDown, false, i + 1 < names.len());
        let up = ui.icon_button(id("sa-lib-up", i as u32), Rect::new(right - 68.0, y + 20.0, 32.0, 32.0), Icon::ChevronUp, false, i > 0);
        for (clicked, to) in [(up.clicked, i.wrapping_sub(1)), (down.clicked, i + 1)] {
            if clicked {
                let mut s = settings.clone();
                s.library_order = moved(&names, i, to);
                out.push(Action::SetSettings(Box::new(s)));
            }
        }
        y += LIB_ROW_H + ROW_GAP;
    }
    y
}

/// A colour swatch's size and the gap between swatches.
const SWATCH: f32 = 40.0;
const SWATCH_GAP: f32 = 4.0;
const SWATCH_PAD: f32 = 12.0;

/// Swatches per row for a container `w` wide: all of them when they fit with a gap, else the
/// seeds are split over two rows.
fn swatch_cols(w: f32) -> usize {
    let n = SEEDS.len();
    let need = n as f32 * SWATCH + (n - 1) as f32 * SWATCH_GAP + 2.0 * SWATCH_PAD;
    if need <= w { n } else { n.div_ceil(2) }
}

fn swatches_height(w: f32) -> f32 {
    let rows = SEEDS.len().div_ceil(swatch_cols(w));
    rows as f32 * SWATCH + (rows - 1) as f32 * SWATCH_GAP + 2.0 * SWATCH_PAD
}

/// The primary, secondary and tertiary of each offered seed (worked out once).
fn swatch_colours() -> [[tana_kit::Color; 3]; SEEDS.len()] {
    thread_local! {
        static C: std::cell::OnceCell<[[tana_kit::Color; 3]; SEEDS.len()]> = const { std::cell::OnceCell::new() };
    }
    C.with(|c| {
        *c.get_or_init(|| {
            SEEDS.map(|(_, seed)| {
                let p = scheme_for(seed);
                [p.primary, p.secondary, p.tertiary]
            })
        })
    })
}

/// One row of seed swatches, the way Material You offers colours: each a 32 px dot split into
/// the scheme's primary (top), secondary and tertiary (bottom halves) on a 40 px round
/// container. The current one morphs to a rounded square on `secondary-container` with a check.
/// Returns the seed clicked.
fn swatches(ui: &mut Ui, area: Rect, current: u32) -> Option<u32> {
    let colours = swatch_colours();
    let mut chosen = None;
    // one connected-row container, the swatches spread evenly inside it
    ui.p.fill_rounded_rect(area, 20.0, surface_container());
    let cols = swatch_cols(area.w);
    let step = if cols > 1 { (area.w - 2.0 * SWATCH_PAD - SWATCH) / (cols - 1) as f32 } else { 0.0 };
    for (i, &(name, seed)) in SEEDS.iter().enumerate() {
        let (col, row) = (i % cols, i / cols);
        let r = Rect::new(area.x + SWATCH_PAD + col as f32 * step, area.y + SWATCH_PAD + row as f32 * (SWATCH + SWATCH_GAP), SWATCH, SWATCH);
        let sid = id("sa-seed", i as u32);
        let resp = ui.control(sid, r);
        if resp.hovered {
            ui.set_cursor(tana_kit::Cursor::Pointer);
        }
        ui.tooltip(&resp, name);
        if resp.clicked && seed != current {
            chosen = Some(seed);
        }
        let sel = seed == current;
        let m = ui.animate(id("sa-seed-shape", i as u32), f32::from(sel), tana_kit::Motion::SPATIAL_FAST);
        let radius = SWATCH / 2.0 - m * (SWATCH / 2.0 - 12.0);
        let ground = surface_container_high().lerp(secondary_container(), m.clamp(0.0, 1.0));
        ui.p.fill_rounded_rect(r, radius, ground);
        ui.state_layer4(&resp, r, [radius; 4], on_surface());
        ui.focus_ring(sid, r, radius);
        let [p, s, t] = colours[i];
        let d = r.centered(32.0, 32.0);
        for (part, c) in [(Rect::new(d.x, d.y, 32.0, 16.0), p), (Rect::new(d.x, d.y + 16.0, 16.0, 16.0), s), (Rect::new(d.x + 16.0, d.y + 16.0, 16.0, 16.0), t)] {
            ui.p.push_clip(part);
            ui.p.fill_rounded_rect(d, 16.0, c);
            ui.p.pop_clip();
        }
        if m > 0.01 {
            let c = d.centered(20.0, 20.0);
            ui.p.fill_rounded_rect(c, 10.0, on_primary_container().fade(m.clamp(0.0, 1.0)));
            ui.icon_sized(c, Icon::Check, 16.0, primary_container().fade(m.clamp(0.0, 1.0)), false);
        }
    }
    chosen
}

/// A library row has supporting text: 72 high.
const LIB_ROW_H: f32 = 72.0;

fn pending_user_from(field: &TextField, settings: &Settings) -> Option<String> {
    let typed = field.text().trim();
    (!typed.is_empty() && typed != settings.anilist_user).then(|| typed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn after_play_switches_are_exclusive() {
        use AfterPlay::*;
        assert_eq!(after_play_with(Stay, Minimize, true), Minimize);
        assert_eq!(after_play_with(Minimize, Close, true), Close);
        assert_eq!(after_play_with(Close, Close, false), Stay);
        // turning off the one that is not on changes nothing
        assert_eq!(after_play_with(Close, Minimize, false), Close);
    }

    #[test]
    fn a_new_name_is_pending_only_when_different_and_not_empty() {
        let s = Settings { anilist_user: "me".into(), ..Default::default() };
        let mut f = TextField::new("");
        assert_eq!(pending_user_from(&f, &s), None);
        f.set_text("  me ");
        assert_eq!(pending_user_from(&f, &s), None);
        f.set_text(" other ");
        assert_eq!(pending_user_from(&f, &s), Some("other".to_string()));
    }
}
