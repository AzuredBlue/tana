//! App settings page: folders, libraries and playback in one column, the AniList username
//! (required) and the appearance in the other. Every control sits in a connected row.

use tana_core::model::{AfterPlay, PlayerChoice, Settings, TitleLanguage};
use tana_kit::ui::id;
use tana_kit::{Align, ButtonSize, ButtonVariant, FieldAction, GroupItem, Icon, ListItem, Rect, Scroll, TextField, Trailing, Ui};

use super::forms::{self, FIELD_H, ROW_GAP, ROW_H};
use crate::action::Action;
use crate::picker::Target;
use crate::state::AppState;
use crate::theme::*;

#[derive(Default)]
pub struct State {
    pub scroll: Scroll,
    /// The username being typed; made from the saved one the first time the page draws.
    pub user: Option<TextField>,
}

/// The trimmed text of the username field when it holds a new, non-empty name.
fn pending_user(st: &AppState) -> Option<String> {
    let typed = st.settings_app.user.as_ref()?.text().trim().to_string();
    (!typed.is_empty() && typed != st.settings.anilist_user).then_some(typed)
}

/// Saves a name typed but not entered (leaving the page must not lose it). The name is required:
/// an emptied field just gets the saved one back next time.
pub fn commit_user(st: &mut AppState) {
    if let Some(name) = pending_user(st) {
        let mut s = st.settings.clone();
        s.anilist_user = name;
        st.set_settings(s);
    }
}

/// The content width from which the page has two columns, and the most they take together.
const TWO_COLUMNS: f32 = 896.0;
const MAX_W: f32 = 1248.0;
const COLUMN_GAP: f32 = 24.0;
/// Between a section and the next heading.
const SECTION_GAP: f32 = 32.0;

#[inline(never)]
pub fn ui(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>) {
    let view = st.content;
    let mut field = st.settings_app.user.take().unwrap_or_else(|| {
        let mut f = TextField::new("");
        f.set_text(&st.settings.anilist_user);
        f
    });
    let mut scroll = std::mem::take(&mut st.settings_app.scroll);
    let inner = view.w - 2.0 * GUTTER;
    let two = inner >= TWO_COLUMNS;
    let total = if two { inner.min(MAX_W) } else { inner };
    let w = if two { (total - COLUMN_GAP) / 2.0 } else { total };
    let x = view.x + (view.w - total) / 2.0;
    let settings = st.settings.clone();

    ui.vscroll_inset(id("sa-scroll", 0), view, PANE_RADIUS, &mut scroll, |ui, y0| {
        let top = y0 + 20.0;
        let mut y = top;

        y = forms::section(ui, x, y, w, "Folders");
        y = forms::folder_rows(ui, st, out, x, y, w, id("sa-add-folder", 0), Some(Action::Back)) + SECTION_GAP;
        if !st.libs.is_empty() {
            y = forms::section(ui, x, y, w, "Libraries");
            y = libraries_section(ui, st, out, &settings, x, y, w) + SECTION_GAP;
        }
        y = forms::section(ui, x, y, w, "Playback");
        y = playback_section(ui, st, out, &settings, x, y, w) + SECTION_GAP;
        let left = y;

        let x = if two { x + w + COLUMN_GAP } else { x };
        let mut y = if two { top } else { left };
        y = forms::section(ui, x, y, w, "AniList");
        y = anilist_section(ui, st, out, &settings, &mut field, x, y, w) + SECTION_GAP;
        y = forms::section(ui, x, y, w, "Appearance");
        y = appearance_section(ui, out, &settings, x, y, w) + SECTION_GAP;

        y.max(left) - y0
    });

    st.settings_app.scroll = scroll;
    st.settings_app.user = Some(field);
}

fn save(out: &mut Vec<Action>, settings: &Settings, change: impl FnOnce(&mut Settings)) {
    let mut s = settings.clone();
    change(&mut s);
    out.push(Action::SetSettings(Box::new(s)));
}

/// The player radio rows and what happens after playing. Returns the y below.
#[allow(clippy::too_many_arguments)]
fn playback_section(ui: &mut Ui, st: &mut AppState, out: &mut Vec<Action>, settings: &Settings, x: f32, mut y: f32, w: f32) -> f32 {
    let default = st.players.iter().find(|p| p.is_default).map_or("The program that opens video files", |p| p.name.as_str()).to_string();
    let listed: Vec<_> = st.players.iter().enumerate().filter(|(_, p)| !p.is_default).map(|(i, p)| (i, p.clone())).collect();
    let chosen = match &settings.player {
        PlayerChoice::Command { name, program, .. } if !listed.iter().any(|(_, p)| *program == p.program) => Some(name.as_str()),
        _ => None,
    };
    let manual = st.picker.manual == Some(Target::Program);
    // the default, each player, another program, after playing
    let count = 3 + listed.len() + usize::from(manual);
    let mut next = None;

    let system = settings.player == PlayerChoice::SystemDefault;
    let item = ListItem::new(id("sa-player-system", 0), "System default").supporting(&default).trailing(Trailing::Radio(system)).connected(0, count);
    if ui.list_item(Rect::new(x, y, w, ROW_H), item).row.clicked {
        next = Some(PlayerChoice::SystemDefault);
    }
    y += ROW_H + ROW_GAP;
    for (n, (i, p)) in listed.iter().enumerate() {
        let selected = matches!(&settings.player, PlayerChoice::Command { program, .. } if *program == p.program);
        let item = ListItem::new(id("sa-player", *i as u32), &p.name).trailing(Trailing::Radio(selected)).connected(n + 1, count);
        if ui.list_item(Rect::new(x, y, w, ROW_H), item).row.clicked {
            next = Some(PlayerChoice::Command { name: p.name.clone(), program: p.program.clone(), args: p.args.clone() });
        }
        y += ROW_H + ROW_GAP;
    }
    if let Some(p) = next {
        save(out, settings, |s| s.player = p);
    }

    let (label, enabled) = forms::pick_label(st, &Target::Program, "Choose");
    let bw = forms::button_width(ui, label, None);
    let r = Rect::new(x, y, w, ROW_H);
    let at = 1 + listed.len();
    let item = ListItem::new(id("sa-player-custom", 0), "Another program")
        .supporting(chosen.unwrap_or("Choose the program to play with"))
        .trailing(Trailing::Radio(chosen.is_some()))
        .reserve(bw + 16.0)
        .connected(at, count);
    let row = ui.list_item(r, item).row;
    // the radio sits at the row's end, the button before it
    let right = r.right() - forms::PAD - 20.0 - 16.0;
    let pressed = forms::button_right(ui, id("sa-choose-program", 0), label, None, ButtonVariant::Tonal, enabled, right, y + 16.0).clicked;
    if pressed || (row.clicked && chosen.is_none() && enabled) {
        out.push(Action::Pick(Target::Program));
    }
    y += ROW_H + ROW_GAP;
    if manual {
        y = forms::manual_row(ui, st, out, &Target::Program, x, y, w, (at + 1, count), surface_container(), Some(Action::Back));
    }

    let on = settings.after_play == AfterPlay::Close;
    let item = ListItem::new(id("sa-after", 0), "Close tana after playing").trailing(Trailing::Switch(on)).connected(count - 1, count);
    if ui.list_item(Rect::new(x, y, w, ROW_H), item).row.clicked {
        save(out, settings, |s| s.after_play = if on { AfterPlay::Stay } else { AfterPlay::Close });
    }
    y + ROW_H + ROW_GAP
}

/// The username with what became of it, and what tana reads. Returns the y below.
#[allow(clippy::too_many_arguments)]
fn anilist_section(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, settings: &Settings, field: &mut TextField, x: f32, y: f32, w: f32) -> f32 {
    let (status, tone) = forms::status_line(st);
    let failed = tone == forms::Tone::Error;
    let (ix, iw) = (x + forms::PAD, w - 2.0 * forms::PAD);
    let lines = ui.tx.wrap(&status, iw - 16.0, 3, &HINT.s).len().max(1);
    let h = forms::PAD + FIELD_H + 4.0 + lines as f32 * HINT.lh + forms::PAD;
    forms::surface_row(ui, Rect::new(x, y, w, h), (0, 2), surface_container());

    let pending = pending_user_from(field, settings);
    let bw = forms::button_width(ui, "Save", None);
    let fw = if pending.is_some() { iw - bw - 8.0 } else { iw };
    let fr = Rect::new(ix, y + forms::PAD, fw, FIELD_H);
    // the message goes below the field, over its whole row; the field only turns red
    let mut submit = false;
    match ui.labeled_field(id("sa-user", 0), fr, "Username", field, failed.then_some("")) {
        FieldAction::Submit => submit = true,
        FieldAction::Escape => out.push(Action::Back),
        _ => {}
    }
    if pending.is_some() {
        submit |= forms::button_right(ui, id("sa-save", 0), "Save", None, ButtonVariant::Filled, true, ix + iw, fr.y + 8.0).clicked;
    }
    if submit && let Some(name) = pending_user_from(field, settings) {
        save(out, settings, |s| s.anilist_user = name);
    }
    ui.text_wrapped(Rect::new(ix + 16.0, fr.bottom() + 4.0, iw - 16.0, 0.0), 3, HINT.lh, &status, &HINT.s, tone.color());
    forms::hint_row(ui, x, y + h + ROW_GAP, w, (1, 2), surface_container(), "tana only reads your public list.")
}

/// Colour, anime names and motion. Returns the y below.
fn appearance_section(ui: &mut Ui, out: &mut Vec<Action>, settings: &Settings, x: f32, mut y: f32, w: f32) -> f32 {
    let (ix, iw) = (x + forms::PAD, w - 2.0 * forms::PAD);

    // colour: the name over the swatches
    let cols = (((iw + SWATCH_GAP) / (SWATCH + SWATCH_GAP)) as usize).clamp(1, SEEDS.len());
    let rows = SEEDS.len().div_ceil(cols);
    let sh = rows as f32 * (SWATCH + SWATCH_GAP) - SWATCH_GAP;
    let h = 12.0 + 24.0 + 8.0 + sh + forms::PAD;
    forms::surface_row(ui, Rect::new(x, y, w, h), (0, 3), surface_container());
    ui.text(Rect::new(ix, y + 12.0, iw, 24.0), "Colour", &BODY.s, on_surface(), Align::Left);
    if let Some(seed) = swatches(ui, ix, y + 44.0, cols, settings.theme_seed) {
        save(out, settings, |s| s.theme_seed = seed);
    }
    y += h + ROW_GAP;

    // anime names: a connected pair of toggle buttons
    forms::surface_row(ui, Rect::new(x, y, w, ROW_H), (1, 3), surface_container());
    ui.text(Rect::new(ix, y, iw, ROW_H), "Anime names", &BODY.s, on_surface(), Align::Left);
    let langs = [("English", TitleLanguage::English), ("Romaji", TitleLanguage::Romaji)];
    let items: Vec<GroupItem> = langs.iter().map(|(l, _)| GroupItem::new(l)).collect();
    let current = langs.iter().position(|(_, l)| *l == settings.title_language);
    let sp = ButtonSize::S.spec();
    let gw: f32 = langs.iter().map(|(l, _)| 2.0 * sp.pad + ui.measure(l, &sp.label.s)).sum::<f32>() + ROW_GAP;
    if let (Some(i), _) = ui.button_group(id("sa-names", 0), ix + iw - gw, y + 16.0, ButtonSize::S, true, &items, current) {
        save(out, settings, |s| s.title_language = langs[i].1);
    }
    y += ROW_H + ROW_GAP;

    let on = settings.reduce_motion;
    let item = ListItem::new(id("sa-motion", 0), "Reduce motion").trailing(Trailing::Switch(on)).connected(2, 3);
    if ui.list_item(Rect::new(x, y, w, ROW_H), item).row.clicked {
        save(out, settings, |s| s.reduce_motion = !on);
    }
    y + ROW_H + ROW_GAP
}

/// The library names after moving `from` to `to` (the order the tabs show).
pub fn moved(names: &[String], from: usize, to: usize) -> Vec<String> {
    let mut v = names.to_vec();
    if from < v.len() && to < v.len() {
        v.swap(from, to);
    }
    v
}

/// One row per library: name and count, move up and down, and whether it is shown. Returns the
/// y below.
#[allow(clippy::too_many_arguments)]
fn libraries_section(ui: &mut Ui, st: &AppState, out: &mut Vec<Action>, settings: &Settings, x: f32, mut y: f32, w: f32) -> f32 {
    let names: Vec<String> = st.libs.iter().map(|l| l.name.clone()).collect();
    for (i, lib) in st.libs.iter().enumerate() {
        let r = Rect::new(x, y, w, ROW_H);
        let n = lib.count;
        let support = format!("{n} {}{}", if n == 1 { "show" } else { "shows" }, if lib.hidden { ", hidden" } else { "" });
        // two 40 px buttons and the switch, 8 px apart from each other and the text
        ui.list_item(r, ListItem::new(id("sa-lib", i as u32), &lib.name).supporting(&support).reserve(148.0).connected(i, names.len()).passive());
        let switch = Rect::new(r.right() - forms::PAD - 52.0, y + 20.0, 52.0, 32.0);
        let up = ui.icon_button(id("sa-lib-up", i as u32), Rect::new(switch.x - 88.0, y + 16.0, 40.0, 40.0), Icon::ChevronUp, false, i > 0);
        let down = ui.icon_button(id("sa-lib-down", i as u32), Rect::new(switch.x - 48.0, y + 16.0, 40.0, 40.0), Icon::ChevronDown, false, i + 1 < names.len());
        for (clicked, to) in [(up.clicked, i.wrapping_sub(1)), (down.clicked, i + 1)] {
            if clicked {
                save(out, settings, |s| s.library_order = moved(&names, i, to));
            }
        }
        if ui.switch(id("sa-lib-hide", i as u32), switch, !lib.hidden).clicked {
            save(out, settings, |s| {
                s.hidden_libraries.retain(|h| !h.eq_ignore_ascii_case(&lib.name));
                if !lib.hidden {
                    s.hidden_libraries.push(lib.name.clone());
                }
            });
        }
        y += ROW_H + ROW_GAP;
    }
    y
}

/// A colour swatch's size and the gap between swatches.
const SWATCH: f32 = 40.0;
const SWATCH_GAP: f32 = 4.0;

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

/// Rows of `cols` seed swatches from `(x, y)`, the way Material You offers colours: each a
/// round shape split into the scheme's primary (top half), secondary and tertiary (bottom
/// quarters). The current one morphs to a rounded square with a check. Returns the seed clicked.
fn swatches(ui: &mut Ui, x: f32, y: f32, cols: usize, current: u32) -> Option<u32> {
    let colours = swatch_colours();
    let mut chosen = None;
    let step = SWATCH + SWATCH_GAP;
    for (i, &(name, seed)) in SEEDS.iter().enumerate() {
        let r = Rect::new(x + (i % cols) as f32 * step, y + (i / cols) as f32 * step, SWATCH, SWATCH);
        let sid = id("sa-seed", i as u32);
        let resp = ui.control(sid, r);
        if resp.hovered {
            ui.set_cursor(tana_kit::Cursor::Pointer);
        }
        ui.tooltip(&resp, name);
        if resp.clicked && seed != current {
            chosen = Some(seed);
        }
        let m = ui.animate(id("sa-seed-shape", i as u32), f32::from(seed == current), tana_kit::Motion::SPATIAL_FAST);
        let radius = SWATCH / 2.0 - m * (SWATCH / 2.0 - 12.0);
        let [p, s, t] = colours[i];
        let half = SWATCH / 2.0;
        for (part, c) in [(Rect::new(r.x, r.y, SWATCH, half), p), (Rect::new(r.x, r.y + half, half, half), s), (Rect::new(r.x + half, r.y + half, half, half), t)] {
            ui.p.push_clip(part);
            ui.p.fill_rounded_rect(r, radius, c);
            ui.p.pop_clip();
        }
        ui.state_layer4(&resp, r, [radius; 4], on_surface());
        ui.focus_ring(sid, r, radius);
        if m > 0.01 {
            ui.icon_sized(r, Icon::Check, 20.0, on_primary().fade(m.clamp(0.0, 1.0)), false);
        }
    }
    chosen
}

fn pending_user_from(field: &TextField, settings: &Settings) -> Option<String> {
    let typed = field.text().trim();
    (!typed.is_empty() && typed != settings.anilist_user).then(|| typed.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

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
