//! Material 3 Expressive components built on `Ui`: icon buttons, button groups, tabs, search
//! bar, chips, progress and loading indicators, snackbar, side sheet and dialog. Values come
//! from the M3 Expressive tokens; colours are palette roles. Controls are round (the Expressive default)
//! and morph to a square shape when pressed or checked; connected groups and lists use 20 px or
//! round outer corners and small inner ones.

use crate::app::{Cursor, Key};
use crate::icons::Icon;
use crate::paint::{Color, Rect};
use crate::text::TextStyle;
use crate::tokens::{shape, state, ty};
use crate::ui::{Align, ButtonSize, ButtonVariant, Motion, Response, Ui, variant_colors};
use crate::widgets::{FieldAction, FieldStyle, Id, TextField};

// ---- icon buttons --------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconVariant {
    Standard,
    Filled,
    Tonal,
    Outlined,
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum IconWidth {
    Narrow,
    Default,
    Wide,
}

/// An M3 icon button (token table of M3-TOKENS section 6); `toggle(selected)` makes it a toggle.
pub struct IconButton {
    id: Id,
    icon: Icon,
    variant: IconVariant,
    size: ButtonSize,
    width: IconWidth,
    toggle: Option<bool>,
    enabled: bool,
    mirror: bool,
}

impl IconButton {
    pub fn new(id: Id, icon: Icon) -> IconButton {
        IconButton { id, icon, variant: IconVariant::Standard, size: ButtonSize::S, width: IconWidth::Default, toggle: None, enabled: true, mirror: false }
    }
    pub fn variant(mut self, v: IconVariant) -> Self {
        self.variant = v;
        self
    }
    pub fn size(mut self, s: ButtonSize) -> Self {
        self.size = s;
        self
    }
    pub fn width(mut self, w: IconWidth) -> Self {
        self.width = w;
        self
    }
    pub fn toggle(mut self, selected: bool) -> Self {
        self.toggle = Some(selected);
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn mirror(mut self, m: bool) -> Self {
        self.mirror = m;
        self
    }
    /// The size row whose height is the nearest at or above `h` (32, 40, 56, 96, 136).
    pub fn fit(mut self, h: f32) -> Self {
        self.size = match h {
            h if h <= 32.5 => ButtonSize::XS,
            h if h <= 40.5 => ButtonSize::S,
            h if h <= 56.5 => ButtonSize::M,
            h if h <= 96.5 => ButtonSize::L,
            _ => ButtonSize::XL,
        };
        self
    }
    /// Glyph size of the size row.
    fn glyph(&self) -> f32 {
        match self.size {
            ButtonSize::XS => 20.0,
            ButtonSize::S | ButtonSize::M => 24.0,
            ButtonSize::L => 32.0,
            ButtonSize::XL => 40.0,
        }
    }
    /// `(width, height)` of the container for the chosen width.
    pub fn dims(&self) -> (f32, f32) {
        let (n, d, w) = match self.size {
            ButtonSize::XS => (28.0, 32.0, 40.0),
            ButtonSize::S => (32.0, 40.0, 52.0),
            ButtonSize::M => (48.0, 56.0, 72.0),
            ButtonSize::L => (64.0, 96.0, 128.0),
            ButtonSize::XL => (104.0, 136.0, 184.0),
        };
        let wd = match self.width {
            IconWidth::Narrow => n,
            IconWidth::Default => d,
            IconWidth::Wide => w,
        };
        (wd, self.size.spec().height)
    }
    pub fn show_at(self, ui: &mut Ui, x: f32, y: f32) -> Response {
        let (w, h) = self.dims();
        self.show(ui, Rect::new(x, y, w, h))
    }
    pub fn show(self, ui: &mut Ui, r: Rect) -> Response {
        let pal = ui.pal;
        let resp = if self.enabled { ui.control(self.id, r) } else { Response { id: self.id, rect: r, ..Default::default() } };
        if resp.hovered && self.enabled {
            ui.set_cursor(Cursor::Pointer);
        }
        let sp = self.size.spec();
        let sel = self.toggle;
        let (bg, ink, outline) = match self.variant {
            IconVariant::Standard => (Color::TRANSPARENT, if sel == Some(true) { pal.primary } else { pal.on_surface_variant }, None),
            IconVariant::Filled => variant_colors(ButtonVariant::Filled, sel, &pal),
            IconVariant::Tonal => variant_colors(ButtonVariant::Tonal, sel, &pal),
            IconVariant::Outlined => variant_colors(ButtonVariant::Outlined, sel, &pal),
        };
        let rest = if sel == Some(true) { sp.square } else { r.h.min(r.w) / 2.0 };
        let target = if resp.held && self.enabled { sp.pressed } else { rest };
        let rad = ui.animate(self.id ^ 0x4942_4150, target, Motion::SPATIAL_FAST).max(0.0);
        let ink = if self.enabled { ink } else { pal.on_surface.fade(state::DISABLED_CONTENT) };
        if self.enabled {
            ui.p.fill_rounded_rect(r, rad, bg);
        } else if self.variant != IconVariant::Standard && self.variant != IconVariant::Outlined {
            ui.p.fill_rounded_rect(r, rad, pal.on_surface.fade(state::DISABLED_CONTAINER));
        }
        if let Some(o) = outline {
            ui.p.stroke_rounded_rect_w(r, rad, sp.outline, if self.enabled { o } else { pal.on_surface.fade(0.12) });
        }
        if self.enabled {
            ui.state_layer(&resp, r, rad, ink);
            ui.focus_ring(self.id, r, rad);
        }
        ui.icon_sized(r, self.icon, self.glyph(), ink, self.mirror);
        resp
    }
}

impl Ui<'_, '_> {
    /// A 40 px tonal icon button (kept for callers that predate `IconButton`).
    pub fn tonal_icon_button(&mut self, id: Id, r: Rect, i: Icon, enabled: bool) -> Response {
        IconButton::new(id, i).variant(IconVariant::Tonal).fit(r.h).enabled(enabled).show(self, r)
    }
}

// ---- button groups -------------------------------------------------------------------------

pub struct GroupItem<'a> {
    pub label: &'a str,
    pub icon: Option<Icon>,
}

impl<'a> GroupItem<'a> {
    pub fn new(label: &'a str) -> GroupItem<'a> {
        GroupItem { label, icon: None }
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
}

impl Ui<'_, '_> {
    /// A row of toggle buttons at `(x, y)`; returns the clicked index. `connected` is the M3
    /// connected group (2 px apart, inner corners small); otherwise the standard group (12 px
    /// apart) where the pressed item grows 15% and its neighbours give way. Returns the total
    /// width through `width_out`.
    #[allow(clippy::too_many_arguments)]
    pub fn button_group(&mut self, key: u32, x: f32, y: f32, size: ButtonSize, connected: bool, items: &[GroupItem], selected: Option<usize>) -> (Option<usize>, f32) {
        let pal = self.pal;
        let sp = size.spec();
        let ts = sp.label.s;
        let gap = if connected { 2.0 } else { 12.0 };
        let base: Vec<f32> = items
            .iter()
            .map(|it| {
                let t = if it.label.is_empty() { 0.0 } else { self.tx.measure(it.label, &ts) };
                let ic = if it.icon.is_some() { sp.icon + if t > 0.0 { sp.gap } else { 0.0 } } else { 0.0 };
                2.0 * sp.pad + t + ic
            })
            .collect();
        let total: f32 = base.iter().sum::<f32>() + gap * items.len().saturating_sub(1) as f32;
        // pressed growth (standard group): widths are fixed by the previous frame's hold state
        let n = items.len();
        let grow: Vec<f32> = (0..n).map(|i| self.animate(crate::ui::id("bg-grow", key ^ i as u32), if !connected && self.held_id(crate::ui::id("bg", key ^ i as u32)) { 1.0 } else { 0.0 }, Motion::SPATIAL_FAST)).collect();
        let mut widths = base.clone();
        for i in 0..n {
            let extra = 0.15 * base[i] * grow[i];
            widths[i] += extra;
            let nb = (i > 0) as usize + (i + 1 < n) as usize;
            if nb > 0 {
                if i > 0 {
                    widths[i - 1] -= extra / nb as f32;
                }
                if i + 1 < n {
                    widths[i + 1] -= extra / nb as f32;
                }
            }
        }
        let mut clicked = None;
        let mut cx = x;
        for (i, it) in items.iter().enumerate() {
            let r = Rect::new(cx, y, widths[i], sp.height);
            cx += widths[i] + gap;
            let rid = crate::ui::id("bg", key ^ i as u32);
            let resp = self.control(rid, r);
            if resp.hovered {
                self.set_cursor(Cursor::Pointer);
            }
            let sel = selected == Some(i);
            let (bg, ink, _) = variant_colors(ButtonVariant::Tonal, Some(sel), &pal);
            // corners: outer ones are the square shape, inner ones small (extra small while
            // pressed); a selected item is square all round
            let outer = r.h / 2.0;
            let inner = if sel || !connected { outer } else if resp.held { shape::EXTRA_SMALL } else { shape::SMALL };
            let radii = if connected && !sel {
                [if i == 0 { outer } else { inner }, if i + 1 == n { outer } else { inner }, if i + 1 == n { outer } else { inner }, if i == 0 { outer } else { inner }]
            } else {
                let rr = if resp.held { sp.pressed } else { outer };
                [rr; 4]
            };
            self.p.fill_rounded_rect4(r, radii, bg);
            self.state_layer(&resp, r, radii[0], ink);
            self.focus_ring(rid, r, radii[0]);
            let tw = if it.label.is_empty() { 0.0 } else { self.tx.measure(it.label, &ts) };
            let ic = if it.icon.is_some() { sp.icon + if tw > 0.0 { sp.gap } else { 0.0 } } else { 0.0 };
            let mut x0 = r.x + (r.w - tw - ic) / 2.0;
            if let Some(i) = it.icon {
                self.icon_sized(Rect::new(x0, r.y, sp.icon, r.h), i, sp.icon, ink, false);
                x0 += ic;
            }
            if tw > 0.0 {
                let b = self.tx.baseline_in(r.y, r.h, &ts);
                let st = if sel { sp.label.emphasized().s } else { ts };
                self.tx.draw(self.p, it.label, x0, b, &st, ink);
            }
            if resp.clicked {
                clicked = Some(i);
            }
        }
        (clicked, total)
    }
}

// ---- connected action group ----------------------------------------------------------------

/// One button of `Ui::connected_group`.
pub struct GroupButton<'a> {
    pub label: &'a str,
    pub icon: Option<Icon>,
    pub variant: ButtonVariant,
}

impl<'a> GroupButton<'a> {
    pub fn new(label: &'a str, variant: ButtonVariant) -> GroupButton<'a> {
        GroupButton { label, icon: None, variant }
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
}

impl Ui<'_, '_> {
    /// An M3 Expressive connected button group (medium, 48 high, 2 px apart) at `(x, y)`: the
    /// outer corners are round, the inner ones 6 px, and a pressed button morphs to 12 px. The
    /// first button carries a 24 px icon, the others 20; an icon-only button is 48 wide. Labels
    /// are bold. Returns the clicked index and the group's rectangle.
    pub fn connected_group(&mut self, key: u32, x: f32, y: f32, items: &[GroupButton]) -> (Option<usize>, Rect) {
        let ts = ty::LABEL_LARGE.s.weighted(crate::text::Weight::Bold);
        let n = items.len();
        let (h, mut cx, mut clicked) = (48.0, x, None);
        for (i, it) in items.iter().enumerate() {
            let isz = if i == 0 { 24.0 } else { 20.0 };
            let tw = if it.label.is_empty() { 0.0 } else { self.tx.measure(it.label, &ts) };
            let icon_w = if it.icon.is_some() { isz + if tw > 0.0 { 8.0 } else { 0.0 } } else { 0.0 };
            let w = if tw == 0.0 { 48.0 } else { 20.0 + icon_w + tw + if i == 0 { 24.0 } else { 20.0 } };
            let r = Rect::new(cx, y, w, h);
            cx += w + 2.0;
            let rid = crate::ui::id("cgroup", key ^ (i as u32) << 8);
            let resp = self.control(rid, r);
            if resp.hovered {
                self.set_cursor(Cursor::Pointer);
            }
            let (bg, ink, _) = variant_colors(it.variant, None, &self.pal);
            let (outer, inner) = (h / 2.0, 6.0);
            let want = |round: bool| if resp.held { 12.0 } else if round { outer } else { inner };
            let (l, rr) = (want(i == 0), want(i + 1 == n));
            let radii = [
                self.animate(rid ^ 0x4C54, l, Motion::SPATIAL_FAST).max(0.0),
                self.animate(rid ^ 0x5254, rr, Motion::SPATIAL_FAST).max(0.0),
            ];
            let radii = [radii[0], radii[1], radii[1], radii[0]];
            self.p.fill_rounded_rect4(r, radii, bg);
            self.state_layer4(&resp, r, radii, ink);
            self.focus_ring(rid, r, radii[0].max(radii[1]));
            let mut tx = if tw > 0.0 { r.x + 20.0 } else { r.x + (r.w - icon_w) / 2.0 };
            if let Some(ic) = it.icon {
                self.icon_sized(Rect::new(tx, r.y, isz, r.h), ic, isz, ink, false);
                tx += isz + if tw > 0.0 { 8.0 } else { 0.0 };
            }
            if tw > 0.0 {
                let b = self.tx.baseline_in(r.y, r.h, &ts);
                self.tx.draw(self.p, it.label, tx, b, &ts, ink);
            }
            if resp.clicked {
                clicked = Some(i);
            }
        }
        (clicked, Rect::new(x, y, cx - 2.0 - x, h))
    }
}

// ---- tabs ----------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum TabKind {
    Primary,
    Secondary,
}

pub struct Tab<'a> {
    pub label: &'a str,
    pub icon: Option<Icon>,
}

impl<'a> Tab<'a> {
    pub fn new(label: &'a str) -> Tab<'a> {
        Tab { label, icon: None }
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
}

impl Ui<'_, '_> {
    /// One tab cell: state layer (a square over the whole cell) and label, active in `primary`
    /// (primary tabs) or `on-surface` (secondary). The sliding indicator is `tab_indicator`.
    pub fn tab_cell(&mut self, id: Id, r: Rect, tab: &Tab, selected: bool, kind: TabKind) -> Response {
        let pal = self.pal;
        let resp = self.control(id, r);
        if resp.hovered {
            self.set_cursor(Cursor::Pointer);
        }
        let active = if kind == TabKind::Primary { pal.primary } else { pal.on_surface };
        let t = self.state_layer(&resp, r, shape::NONE, if selected { active } else { pal.on_surface });
        self.focus_ring_inset(id, r, 0.0);
        let ink = if selected { active } else { pal.on_surface_variant.lerp(pal.on_surface, t.min(1.0)) };
        let ts = ty::TITLE_SMALL.s;
        let tw = self.tx.measure(tab.label, &ts);
        match tab.icon {
            Some(ic) if r.h >= 64.0 => {
                // icon above the label
                self.icon_sized(Rect::new(r.x, r.y + 10.0, r.w, 24.0), ic, 24.0, ink, false);
                self.text(Rect::new(r.x, r.y + 36.0, r.w, 20.0), tab.label, &ts, ink, Align::Center);
            }
            Some(ic) => {
                let x0 = r.x + (r.w - tw - 32.0) / 2.0;
                self.icon_sized(Rect::new(x0, r.y, 24.0, r.h), ic, 24.0, ink, false);
                self.text(Rect::new(x0 + 32.0, r.y, tw + 4.0, r.h), tab.label, &ts, ink, Align::Left);
            }
            None => {
                self.text(Rect::new(r.x + 12.0, r.y, (r.w - 24.0).max(0.0), r.h), tab.label, &ts, ink, Align::Center);
            }
        }
        resp
    }

    /// The animated indicator under the selected tab. `cell` is the tab's rectangle, `label_w`
    /// the label width (primary indicators are as wide as the label).
    pub fn tab_indicator(&mut self, key: u32, cell: Rect, label_w: f32, kind: TabKind) {
        let pal = self.pal;
        let (x, w) = match kind {
            TabKind::Primary => (cell.x + (cell.w - label_w) / 2.0, label_w),
            TabKind::Secondary => (cell.x, cell.w),
        };
        let ix = self.animate(crate::ui::id("tab-ind-x", key), x, Motion::SPATIAL_DEFAULT);
        let iw = self.animate(crate::ui::id("tab-ind-w", key), w, Motion::SPATIAL_DEFAULT).max(0.0);
        match kind {
            TabKind::Primary => self.p.fill_rounded_rect4(Rect::new(ix, cell.bottom() - 3.0, iw, 3.0), [3.0, 3.0, 0.0, 0.0], pal.primary),
            TabKind::Secondary => self.p.fill_rect(Rect::new(ix, cell.bottom() - 2.0, iw, 2.0), pal.primary),
        }
    }

    /// A tab row in `r` (cells of content width plus 32), a divider under it and the sliding
    /// indicator. Returns the clicked tab.
    pub fn tabs(&mut self, key: u32, r: Rect, kind: TabKind, tabs: &[Tab], selected: usize) -> Option<usize> {
        let pal = self.pal;
        self.p.hline(r.x, r.right(), r.bottom() - 1.0, pal.outline_variant);
        let ts = ty::TITLE_SMALL.s;
        let mut clicked = None;
        let mut x = r.x;
        let mut cur = None;
        for (i, t) in tabs.iter().enumerate() {
            let tw = self.tx.measure(t.label, &ts);
            let w = tw + if t.icon.is_some() && r.h < 64.0 { 32.0 } else { 0.0 } + 32.0;
            let cell = Rect::new(x, r.y, w, r.h);
            x += w;
            if i == selected {
                cur = Some((cell, tw));
            }
            if self.tab_cell(crate::ui::id("tab", key ^ (i as u32) << 8), cell, t, i == selected, kind).clicked {
                clicked = Some(i);
            }
        }
        if let Some((cell, tw)) = cur {
            self.tab_indicator(key, cell, tw, kind);
        }
        clicked
    }
}

// ---- navigation items ----------------------------------------------------------------------

impl Ui<'_, '_> {
    /// Width of a navigation item: label (measured in the selected weight, so the row does not
    /// shift when the selection moves) and 16 px padding each side.
    pub fn nav_item_width(&mut self, label: &str) -> f32 {
        self.tx.measure(label, &ty::TITLE_SMALL.semibold().s) + 32.0
    }

    /// The M3 navigation-item active indicator: a `secondary-container` round shape that glides
    /// to `cell` with a fast spatial spring. Draw it before the items.
    pub fn nav_indicator(&mut self, key: u32, cell: Rect) {
        let pal = self.pal;
        let x = self.animate(crate::ui::id("nav-ind-x", key), cell.x, Motion::SPATIAL_FAST);
        let w = self.animate(crate::ui::id("nav-ind-w", key), cell.w, Motion::SPATIAL_FAST).max(0.0);
        self.p.fill_rounded_rect(Rect::new(x, cell.y, w, cell.h), cell.h / 2.0, pal.secondary_container);
    }

    /// One navigation item filling `r` (32 high): a round state layer and a title-small label,
    /// `on-secondary-container` and weight 600 when selected (over the indicator).
    pub fn nav_item(&mut self, id: Id, r: Rect, label: &str, selected: bool) -> Response {
        let pal = self.pal;
        let resp = self.control(id, r);
        if resp.hovered {
            self.set_cursor(Cursor::Pointer);
        }
        let rad = r.h / 2.0;
        let ink = if selected { pal.on_secondary_container } else { pal.on_surface_variant };
        self.state_layer(&resp, r, rad, if selected { pal.on_secondary_container } else { pal.on_surface });
        self.focus_ring(id, r, rad);
        let st = if selected { ty::TITLE_SMALL.semibold().s } else { ty::TITLE_SMALL.s };
        self.text(r, label, &st, ink, Align::Center);
        resp
    }
}

// ---- split button --------------------------------------------------------------------------

impl Ui<'_, '_> {
    /// An M3 Expressive split button (small, tonal) at `(x, y)`: a leading action with the
    /// label and a 48 px trailing chevron, 2 px apart; the inner corners are 4 px and the outer
    /// ones round. The chevron points up while `open`. Returns `(leading, trailing)`
    /// clicks and the total width.
    pub fn split_button(&mut self, key: u32, x: f32, y: f32, label: &str, open: bool) -> (bool, bool, f32) {
        let pal = self.pal;
        let ts = ty::LABEL_LARGE.s;
        let lw = self.tx.measure(label, &ts) + 36.0;
        let (h, tw) = (40.0, 48.0);
        let lead = Rect::new(x, y, lw, h);
        let trail = Rect::new(x + lw + 2.0, y, tw, h);
        let mut out = [false; 2];
        for (i, r) in [lead, trail].into_iter().enumerate() {
            let rid = crate::ui::id("split", key ^ i as u32);
            let resp = self.control(rid, r);
            if resp.hovered {
                self.set_cursor(Cursor::Pointer);
            }
            let (outer, inner) = (h / 2.0, if resp.held { 2.0 } else { 4.0 });
            let radii = if i == 0 { [outer, inner, inner, outer] } else { [inner, outer, outer, inner] };
            self.p.fill_rounded_rect4(r, radii, pal.secondary_container);
            self.state_layer4(&resp, r, radii, pal.on_secondary_container);
            self.focus_ring(rid, r, radii[0].max(radii[1]));
            if i == 0 {
                self.text(Rect::new(r.x + 4.0, r.y, r.w, r.h), label, &ts, pal.on_secondary_container, Align::Center);
            } else {
                self.icon_sized(r, if open { Icon::ChevronUp } else { Icon::ChevronDown }, 24.0, pal.on_secondary_container, false);
            }
            out[i] = resp.clicked;
        }
        (out[0], out[1], lw + 2.0 + tw)
    }
}

// ---- search bar ----------------------------------------------------------------------------

impl Ui<'_, '_> {
    /// An M3 search bar filling `r` (56 high by the spec; 40 fits a top bar): container
    /// `surface-container-high`, leading search icon, `f.placeholder` as the hint, a clear button
    /// once there is text. The shape is the large square (the spec's full shape is a pill).
    pub fn search_bar(&mut self, id: Id, r: Rect, f: &mut TextField) -> FieldAction {
        let pal = self.pal;
        let big = r.h >= 56.0;
        let rad = r.h / 2.0;
        let (lead, glyph) = if big { (16.0, 24.0) } else { (12.0, 20.0) };
        // a bar in a top app bar (under 56 high) is a quiet pill: translucent container, hairline
        self.p.fill_rounded_rect(r, rad, if big { pal.surface_container_high } else { pal.surface_container_high.fade(0.65) });
        if !big {
            self.p.stroke_rounded_rect(r, rad, pal.outline_variant.fade(0.25));
        }
        let hov = self.hovered(id);
        if hov && !self.is_focused(id) {
            self.p.fill_rounded_rect(r, rad, pal.on_surface.fade(state::HOVER));
        }
        let pad = lead + glyph + if big { 16.0 } else { 8.0 };
        let style = FieldStyle {
            text: if big { ty::BODY_LARGE.s } else { ty::BODY_MEDIUM.s },
            color: pal.on_surface,
            placeholder: pal.on_surface_variant,
            selection: pal.primary.fade(0.38),
            caret: pal.primary,
            bg: Color::TRANSPARENT,
            border: Color::TRANSPARENT,
            border_focus: Color::TRANSPARENT,
            radius: rad,
            pad,
        };
        let mut act = self.text_field(id, r, f, &style);
        if self.is_focused(id) {
            self.p.stroke_rounded_rect_w(r, rad, if big { 2.0 } else { 1.0 }, pal.primary);
        }
        self.icon_sized(Rect::new(r.x + lead, r.y, glyph, r.h), Icon::Search, glyph, pal.on_surface, false);
        if !f.text().is_empty() {
            let b = Rect::new(r.right() - 4.0 - 32.0, r.y + (r.h - 32.0) / 2.0, 32.0, 32.0);
            if IconButton::new(crate::ui::id("sb-clear", id), Icon::Close).size(ButtonSize::XS).show(self, b).clicked {
                f.clear();
                self.set_focus(Some(id));
                act = FieldAction::Changed;
            }
        }
        act
    }
}

// ---- chips ---------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ChipKind {
    Assist,
    Filter,
    Input,
    Suggestion,
}

/// What a chip reports: the chip itself, or (input chips) its trailing remove icon.
#[derive(Clone, Copy, Default)]
pub struct ChipResponse {
    pub chip: Response,
    pub trailing: bool,
}

pub struct Chip<'a> {
    id: Id,
    label: &'a str,
    kind: ChipKind,
    icon: Option<Icon>,
    selected: bool,
    elevated: bool,
    enabled: bool,
}

impl<'a> Chip<'a> {
    pub fn new(id: Id, label: &'a str, kind: ChipKind) -> Chip<'a> {
        Chip { id, label, kind, icon: None, selected: false, elevated: false, enabled: true }
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn selected(mut self, s: bool) -> Self {
        self.selected = s;
        self
    }
    pub fn elevated(mut self, e: bool) -> Self {
        self.elevated = e;
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    fn leading(&self) -> Option<Icon> {
        self.icon
    }
    fn trailing_icon(&self) -> bool {
        self.kind == ChipKind::Input
    }
    /// Width: 8 or 16 leading, 16 icon + 8 gap, label, trailing 16 or (with icon) 8.
    pub fn width(&self, ui: &mut Ui) -> f32 {
        let ls = if self.kind == ChipKind::Filter { ty::LABEL_LARGE.s.weighted(crate::text::Weight::SemiBold) } else { ty::LABEL_LARGE.s };
        let tw = ui.tx.measure(self.label, &ls);
        let lead = if self.leading().is_some() { 8.0 + 16.0 + 8.0 } else { 16.0 };
        let trail = if self.trailing_icon() { 8.0 + 16.0 + 8.0 } else { 16.0 };
        lead + tw + trail
    }
    pub fn show_at(self, ui: &mut Ui, x: f32, y: f32) -> ChipResponse {
        let w = self.width(ui);
        self.show(ui, Rect::new(x, y, w, 32.0))
    }
    pub fn show(self, ui: &mut Ui, r: Rect) -> ChipResponse {
        let pal = ui.pal;
        let resp = if self.enabled { ui.control(self.id, r) } else { Response { id: self.id, rect: r, ..Default::default() } };
        if resp.hovered && self.enabled {
            ui.set_cursor(Cursor::Pointer);
        }
        let selected = self.selected && matches!(self.kind, ChipKind::Filter | ChipKind::Input);
        // filter chips are M3 Expressive toggle shapes: round at rest, a square 12 px when
        // checked, on `surface-container` or `primary-container`
        let filter = self.kind == ChipKind::Filter;
        let (bg, outline) = if filter {
            (if selected { pal.primary_container } else { pal.surface_container }, None)
        } else if selected {
            (pal.secondary_container, None)
        } else if self.elevated {
            (pal.surface_container_low, None)
        } else {
            (Color::TRANSPARENT, Some(pal.outline_variant))
        };
        let on_sel = if filter { pal.on_primary_container } else { pal.on_secondary_container };
        let label_c = match (self.kind, selected) {
            (_, true) => on_sel,
            (ChipKind::Assist, _) => pal.on_surface,
            _ => pal.on_surface_variant,
        };
        let icon_c = if selected { on_sel } else if self.kind == ChipKind::Input { pal.on_surface_variant } else { pal.primary };
        let off = |c: Color| if self.enabled { c } else { pal.on_surface.fade(state::DISABLED_CONTENT) };
        let rad = if filter {
            let want = if resp.held && self.enabled { shape::SMALL } else if selected { shape::MEDIUM } else { r.h / 2.0 };
            ui.animate(self.id ^ 0x4348_5250, want, Motion::SPATIAL_FAST).max(0.0)
        } else {
            shape::SMALL
        };
        if bg.alpha() > 0 {
            ui.p.fill_rounded_rect(r, rad, if self.enabled { bg } else { pal.on_surface.fade(0.12) });
        }
        if let Some(o) = outline {
            ui.p.stroke_rounded_rect(r, rad, if self.enabled { o } else { pal.on_surface.fade(0.12) });
        }
        if self.enabled {
            ui.state_layer(&resp, r, rad, label_c);
            ui.focus_ring(self.id, r, rad);
        }
        let ts = ty::LABEL_LARGE.s;
        let mut x = r.x + if self.leading().is_some() { 8.0 } else { 16.0 };
        if let Some(ic) = self.leading() {
            ui.icon_sized(Rect::new(x, r.y, 16.0, r.h), ic, 16.0, off(icon_c), false);
            x += 24.0;
        }
        let ts = if selected && filter { ts.weighted(crate::text::Weight::SemiBold) } else { ts };
        let tw = ui.tx.measure(self.label, &ts);
        let b = ui.tx.baseline_in(r.y, r.h, &ts);
        ui.tx.draw(ui.p, self.label, x, b, &ts, off(label_c));
        let mut trailing = false;
        if self.trailing_icon() {
            let t = Rect::new(x + tw + 4.0, r.y, 24.0, r.h);
            let tr = if self.enabled { ui.interact(crate::ui::id("chip-x", self.id), t) } else { Response::default() };
            ui.icon_sized(t, Icon::Close, 16.0, off(label_c), false);
            trailing = tr.clicked;
        }
        ChipResponse { chip: resp, trailing }
    }
}

// ---- progress ------------------------------------------------------------------------------

impl Ui<'_, '_> {
    /// Linear progress at `(x, y)`, `w` wide. `value` is 0..1, or `None` for indeterminate.
    /// `wavy` draws the active part as a wave (10 px high instead of 4). Track `secondary-container`,
    /// indicator `primary`, a 4 px gap between them and a stop dot at the track's end.
    pub fn linear_progress(&mut self, x: f32, y: f32, w: f32, value: Option<f32>, wavy: bool) {
        let pal = self.pal;
        let (th, h) = (4.0, if wavy { 10.0 } else { 4.0 });
        let cy = y + h / 2.0;
        let bar = |ui: &mut Ui, x0: f32, x1: f32, c: Color, wave: bool| {
            if x1 - x0 < 0.5 {
                return;
            }
            if wave {
                let phase = ui.clock() * 6.0;
                ui.p.stroke_wave(x0, x1, cy, 3.0, 40.0, -phase, th, c);
            } else {
                ui.p.fill_rounded_rect(Rect::new(x0, cy - th / 2.0, x1 - x0, th), 2.0, c);
            }
        };
        match value {
            Some(v) => {
                let v = v.clamp(0.0, 1.0);
                let split = x + w * v;
                bar(self, x, (split - 4.0).max(x), pal.primary, wavy);
                bar(self, split, x + w, pal.secondary_container, false);
                if v < 1.0 && w > 16.0 {
                    self.p.fill_rounded_rect(Rect::new(x + w - 6.0, cy - 2.0, 4.0, 4.0), 2.0, pal.primary);
                }
                if wavy {
                    self.keep_animating();
                }
            }
            None => {
                self.p.fill_rounded_rect(Rect::new(x, cy - th / 2.0, w, th), 2.0, pal.secondary_container);
                self.p.push_clip(Rect::new(x, y, w, h));
                let ph = (self.clock() % 1.8) / 1.8;
                let ease = |t: f32| t * t * (3.0 - 2.0 * t);
                let head = ease(ph);
                let tail = ease((ph - 0.2).clamp(0.0, 1.0) / 0.8);
                let (x0, x1) = (x + w * (-0.1 + 1.2 * tail) - 0.0, x + w * (-0.1 + 1.2 * head).max(0.0));
                bar(self, x0.max(x), x1.min(x + w), pal.primary, wavy);
                self.p.pop_clip();
                self.keep_animating();
            }
        }
    }

    /// Circular progress centred at `(cx, cy)`: 40 px (48 when `large`), 4 px thick.
    pub fn circular_progress(&mut self, cx: f32, cy: f32, large: bool, value: Option<f32>) {
        let pal = self.pal;
        let size = if large { 48.0 } else { 40.0 };
        let (r_out, th) = ((size - 4.0) / 2.0, 4.0);
        let top = -std::f32::consts::FRAC_PI_2;
        let tau = std::f32::consts::TAU;
        let gap = 4.0 / (r_out - th / 2.0);
        match value {
            Some(v) => {
                let v = v.clamp(0.0, 1.0);
                let end = top + tau * v;
                if v < 1.0 {
                    self.p.fill_arc(cx, cy, r_out, th, end + gap, top + tau - gap * if v > 0.0 { 1.0 } else { 0.0 }, true, pal.secondary_container);
                }
                if v > 0.0 {
                    self.p.fill_arc(cx, cy, r_out, th, top, end, true, pal.primary);
                }
            }
            None => {
                let t = self.clock();
                let sweep = 0.6 + 4.0 * (0.5 + 0.5 * (t * tau / 1.4).sin());
                let start = top + t * tau / 1.6;
                self.p.fill_arc(cx, cy, r_out, th, start, start + sweep, true, pal.primary);
                self.keep_animating();
            }
        }
    }

    /// The M3 Expressive loading indicator: a 38 px shape that morphs through rounded polygons
    /// while turning. `contained` puts it on a 48 px `primary-container` square.
    pub fn loading_indicator(&mut self, cx: f32, cy: f32, contained: bool) {
        let pal = self.pal;
        if contained {
            self.p.fill_rounded_rect(Rect::new(cx - 24.0, cy - 24.0, 48.0, 48.0), 24.0, pal.primary_container);
        }
        let ink = if contained { pal.on_primary_container } else { pal.primary };
        let t = self.clock();
        let seq = t / 0.45;
        let (k0, f) = (seq.floor() as i32, seq.fract());
        let f = f * f * (3.0 - 2.0 * f);
        let lobes = |k: i32| [3.0, 5.0, 4.0, 6.0, 7.0][k.rem_euclid(5) as usize];
        let (a, b) = (lobes(k0), lobes(k0 + 1));
        let rot = t * 2.4;
        let n = 72;
        let pts: Vec<(f32, f32)> = (0..n)
            .map(|i| {
                let th = std::f32::consts::TAU * i as f32 / n as f32;
                let wob = (1.0 - f) * (a * (th + rot)).cos() + f * (b * (th + rot)).cos();
                let rr = 15.5 * (1.0 + 0.13 * wob);
                (cx + rr * th.cos(), cy + rr * th.sin())
            })
            .collect();
        self.p.fill_polygon(&pts, ink);
        self.keep_animating();
    }
}

// ---- snackbar ------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum SnackTone {
    Normal,
    Warn,
    Error,
}

impl Ui<'_, '_> {
    /// An M3 snackbar whose bottom-left corner is `(x, bottom)`: 48 high, `inverse-surface`,
    /// at most `max_w` wide, with an optional action. It slides up and fades in the first frame
    /// it is shown under `key`. Returns its top y and whether the action was clicked.
    pub fn snackbar(&mut self, key: u32, x: f32, bottom: f32, text: &str, action: Option<&str>, tone: SnackTone, max_w: f32) -> (f32, bool) {
        let pal = self.pal;
        let (bg, ink, act_c) = match tone {
            SnackTone::Normal => (pal.inverse_surface, pal.inverse_on_surface, pal.inverse_primary),
            SnackTone::Warn => (pal.tertiary_container, pal.on_tertiary_container, pal.on_tertiary_container),
            SnackTone::Error => (pal.error_container, pal.on_error_container, pal.on_error_container),
        };
        let ts = ty::BODY_MEDIUM.s;
        let al = ty::LABEL_LARGE.s;
        let aw = action.map(|a| self.tx.measure(a, &al) + 24.0).unwrap_or(0.0);
        let tw = self.tx.measure(text, &ts);
        let w = (16.0 + tw + 20.0 + aw).min(max_w);
        let slide = self.animate_from(crate::ui::id("snack-y", key), 16.0, 0.0, Motion::SPATIAL_DEFAULT);
        let a = self.animate_from(crate::ui::id("snack-a", key), 0.0, 1.0, Motion::EFFECTS_DEFAULT).clamp(0.0, 1.0);
        let r = Rect::new(x, bottom - 48.0 + slide, w, 48.0);
        self.p.fill_rounded_rect(r, shape::LARGE, bg.fade(a));
        self.text(Rect::new(r.x + 16.0, r.y, (w - 32.0 - aw).max(0.0), 48.0), text, &ts, ink.fade(a), Align::Left);
        let mut clicked = false;
        if let Some(label) = action {
            let ar = Rect::new(r.right() - aw - 8.0, r.y + 8.0, aw, 32.0);
            let resp = self.control(crate::ui::id("snack-act", key), ar);
            if resp.hovered {
                self.set_cursor(Cursor::Pointer);
            }
            self.state_layer(&resp, ar, 16.0, act_c);
            self.focus_ring(resp.id, ar, 16.0);
            self.text(ar, label, &ty::LABEL_LARGE.semibold().s, act_c.fade(a), Align::Center);
            clicked = resp.clicked;
        }
        (r.y, clicked)
    }
}

// ---- side sheet ----------------------------------------------------------------------------

pub struct SheetFrame {
    /// Below the 64 px header.
    pub body: Rect,
    /// The scrim or the close button was clicked.
    pub close: bool,
    pub panel: Rect,
    /// The exit animation finished: stop calling `side_sheet_state`.
    pub closed: bool,
}

impl Ui<'_, '_> {
    /// A modal side sheet over `area`: scrim (32% black, faded in), a `surface-container-low`
    /// panel `width` wide with rounded leading corners that slides in with the default spatial
    /// spring, a 64 px header with `title` and a close button.
    pub fn side_sheet(&mut self, key: u32, area: Rect, width: f32, title: &str) -> SheetFrame {
        self.side_sheet_state(key, area, width, title, true)
    }

    /// `side_sheet`, with `open = false` for the exit: the sheet slides and fades out, then
    /// `closed` turns true. It takes no input meanwhile.
    pub fn side_sheet_state(&mut self, key: u32, area: Rect, width: f32, title: &str, open: bool) -> SheetFrame {
        let pal = self.pal;
        let goal = if open { 1.0 } else { 0.0 };
        let backdrop = if open { self.interact(crate::ui::id("sheet-scrim", key), area) } else { Response::default() };
        let t = self.animate_from(crate::ui::id("sheet-slide", key), 0.0, goal, Motion::SPATIAL_DEFAULT);
        let a = self.animate_from(crate::ui::id("sheet-fade", key), 0.0, goal, Motion::EFFECTS_DEFAULT);
        let closed = !open && t <= 0.001 && a <= 0.001;
        let (t, a) = (t.clamp(0.0, 1.0), a.clamp(0.0, 1.0));
        if open {
            self.trap_focus();
        }
        let w = width.min(area.w);
        let panel = Rect::new(area.right() - w * t, area.y, w, area.h);
        // Keep the scrim behind the rounded corners, skip the opaque interior.
        let mut visible = area;
        if pal.surface_container_low.is_opaque() {
            visible.w = (panel.x - area.x + shape::EXTRA_LARGE + 1.0 / self.p.scale()).min(area.w);
        }
        self.p.fill_rect(visible, pal.scrim.fade(state::SCRIM * a));
        if open {
            self.interact(crate::ui::id("sheet-panel", key), panel);
        }
        self.p.fill_rounded_rect4(panel, [shape::EXTRA_LARGE, 0.0, 0.0, shape::EXTRA_LARGE], pal.surface_container_low);
        self.text(Rect::new(panel.x + 24.0, panel.y, panel.w - 24.0 - 64.0, 64.0), title, &ty::HEADLINE_SMALL.semibold().s, pal.on_surface, Align::Left);
        let close = self.icon_button(crate::ui::id("sheet-close", key), Rect::new(panel.right() - 12.0 - 40.0, panel.y + 12.0, 40.0, 40.0), Icon::Close, false, open);
        SheetFrame { body: Rect::new(panel.x, panel.y + 64.0, panel.w, (panel.h - 64.0).max(0.0)), close: backdrop.clicked || close.clicked, panel, closed }
    }
}

// ---- dialog --------------------------------------------------------------------------------

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum DialogResult {
    Open,
    Action(usize),
    Dismissed,
    /// The exit animation finished.
    Closed,
}

pub struct DialogSpec<'a> {
    pub icon: Option<Icon>,
    pub title: &'a str,
    pub body: &'a str,
    pub actions: &'a [&'a str],
}

impl Ui<'_, '_> {
    /// A basic M3 dialog centred in the window over a scrim: `surface-container-high`, 28 px
    /// corners, 24 px padding, optional icon, headline, body and right-aligned text actions.
    pub fn dialog(&mut self, key: u32, spec: &DialogSpec) -> DialogResult {
        self.dialog_state(key, spec, true)
    }

    /// `dialog`, with `open = false` for the exit: it fades and shrinks away, then returns
    /// `Closed`. It takes no input meanwhile.
    pub fn dialog_state(&mut self, key: u32, spec: &DialogSpec, open: bool) -> DialogResult {
        let pal = self.pal;
        let (ww, wh) = self.size;
        let area = Rect::new(0.0, 0.0, ww, wh);
        let backdrop = if open { self.interact(crate::ui::id("dialog-scrim", key), area) } else { Response::default() };
        let (ga, gs) = if open { (1.0, 1.0) } else { (0.0, 0.92) };
        let a = self.animate_from(crate::ui::id("dialog-a", key), 0.0, ga, Motion::EFFECTS_DEFAULT);
        let grow = self.animate_from(crate::ui::id("dialog-s", key), 0.92, gs, Motion::SPATIAL_DEFAULT);
        if !open && a <= 0.001 {
            return DialogResult::Closed;
        }
        let a = a.clamp(0.0, 1.0);
        if open {
            self.trap_focus();
        }
        self.p.fill_rect(area, pal.scrim.fade(state::SCRIM * a));
        let w = (ww - 48.0).clamp(280.0, 312.0);
        let (th, bs) = (ty::HEADLINE_SMALL, ty::BODY_MEDIUM);
        let title_lines = self.tx.wrap(spec.title, w - 48.0, 3, &th.s).len().max(1);
        let body_lines = if spec.body.is_empty() { 0 } else { self.tx.wrap(spec.body, w - 48.0, 10, &bs.s).len() };
        let mut h = 24.0 + 24.0;
        if spec.icon.is_some() {
            h += 24.0 + 16.0;
        }
        h += title_lines as f32 * th.lh;
        if body_lines > 0 {
            h += 16.0 + body_lines as f32 * bs.lh;
        }
        h += 24.0 + 40.0;
        let (cw, ch) = (w * grow, h * grow);
        let r = Rect::new((ww - cw) / 2.0, (wh - ch) / 2.0, cw, ch);
        if open {
            self.interact(crate::ui::id("dialog-panel", key), r);
        }
        self.p.fill_rounded_rect(r, shape::EXTRA_LARGE, pal.surface_container_high.fade(a));
        let mut y = r.y + 24.0;
        let fade = |c: Color| c.fade(a);
        if let Some(ic) = spec.icon {
            self.icon_sized(Rect::new(r.x + (r.w - 24.0) / 2.0, y, 24.0, 24.0), ic, 24.0, fade(pal.secondary), false);
            y += 24.0 + 16.0;
        }
        let al = if spec.icon.is_some() { Align::Center } else { Align::Left };
        let tb = TextStyle { ..th.s };
        for (i, line) in self.tx.wrap(spec.title, w - 48.0, 3, &th.s).into_iter().enumerate() {
            self.text(Rect::new(r.x + 24.0, y + i as f32 * th.lh, r.w - 48.0, th.lh), &line, &tb, fade(pal.on_surface), al);
        }
        y += title_lines as f32 * th.lh;
        if body_lines > 0 {
            y += 16.0;
            self.text_wrapped(Rect::new(r.x + 24.0, y, r.w - 48.0, body_lines as f32 * bs.lh), 10, bs.lh, spec.body, &bs.s, fade(pal.on_surface_variant));
        }
        let mut out = DialogResult::Open;
        let mut x = r.right() - 24.0;
        for (i, label) in spec.actions.iter().enumerate().rev() {
            let b = crate::ui::Button::new(crate::ui::id("dialog-act", key ^ i as u32), label).variant(ButtonVariant::Text).size(ButtonSize::S);
            let bw = b.width(self);
            x -= bw;
            if b.enabled(open).show(self, Rect::new(x, r.bottom() - 24.0 - 40.0, bw, 40.0)).clicked {
                out = DialogResult::Action(i);
            }
            x -= 8.0;
        }
        if open && out == DialogResult::Open && (backdrop.clicked || self.key(Key::Escape, false, false)) {
            out = DialogResult::Dismissed;
        }
        out
    }
}
