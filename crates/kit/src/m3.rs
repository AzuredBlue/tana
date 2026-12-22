//! More Material 3 components on top of `Ui`: switch, radio, lists with leading icons and
//! supporting text, and the filled text field with a floating label. Colours come
//! from the palette roles. Shapes stay in the square Expressive family: switch tracks and
//! handles are rounded squares, not pills.

use crate::app::Cursor;
use crate::icons::Icon;
use crate::paint::{Color, Rect};
use crate::text::TextStyle;
use crate::tokens::{shape, state, ty};
use crate::ui::{Align, Motion, Response, Ui};
use crate::widgets::{FieldAction, FieldStyle, Id, TextField};

/// What a list item shows at its trailing end (not clickable by itself: the row is).
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum Trailing {
    None,
    /// The check of the selected one in an exclusive list.
    Check,
    Radio(bool),
    Switch(bool),
}

/// An M3 list item: leading icon, headline, supporting text, a trailing control and an optional
/// trailing icon button (its own response).
pub struct ListItem<'a> {
    pub id: Id,
    pub headline: &'a str,
    pub supporting: Option<&'a str>,
    /// Supporting text colour (a warning for a missing folder); the normal one when `None`.
    pub supporting_color: Option<Color>,
    pub leading: Option<Icon>,
    pub leading_color: Option<Color>,
    pub trailing: Trailing,
    pub action: Option<Icon>,
    pub action_tip: Option<&'a str>,
    pub selected: bool,
    /// Paths: the ellipsis goes in the middle.
    pub middle_ellipsis: bool,
    /// Position `(i, n)` in a connected group: the item is a `surface-container` row with 16 px
    /// outer and 4 px inner corners (the caller leaves `shape::CONNECTED_GAP` between rows).
    pub connected: Option<(usize, usize)>,
    /// The row itself does nothing when clicked (only its action or the controls on it).
    pub passive: bool,
    /// The container of a connected row; `surface-container` when `None`.
    pub ground: Option<Color>,
    /// Width kept free left of the trailing control, for controls the caller draws there.
    pub reserve: f32,
}

impl<'a> ListItem<'a> {
    pub fn new(id: Id, headline: &'a str) -> ListItem<'a> {
        ListItem {
            id,
            headline,
            supporting: None,
            supporting_color: None,
            leading: None,
            leading_color: None,
            trailing: Trailing::None,
            action: None,
            action_tip: None,
            selected: false,
            middle_ellipsis: false,
            connected: None,
            passive: false,
            ground: None,
            reserve: 0.0,
        }
    }
    pub fn ground(mut self, c: Color) -> Self {
        self.ground = Some(c);
        self
    }
    pub fn reserve(mut self, w: f32) -> Self {
        self.reserve = w;
        self
    }
    pub fn passive(mut self) -> Self {
        self.passive = true;
        self
    }
    pub fn connected(mut self, i: usize, n: usize) -> Self {
        self.connected = Some((i, n));
        self
    }
    pub fn supporting(mut self, s: &'a str) -> Self {
        self.supporting = Some(s);
        self
    }
    pub fn supporting_color(mut self, c: Color) -> Self {
        self.supporting_color = Some(c);
        self
    }
    pub fn leading(mut self, i: Icon) -> Self {
        self.leading = Some(i);
        self
    }
    pub fn leading_color(mut self, c: Color) -> Self {
        self.leading_color = Some(c);
        self
    }
    pub fn trailing(mut self, t: Trailing) -> Self {
        self.trailing = t;
        self
    }
    pub fn action(mut self, i: Icon, tip: &'a str) -> Self {
        self.action = Some(i);
        self.action_tip = Some(tip);
        self
    }
    pub fn selected(mut self, s: bool) -> Self {
        self.selected = s;
        self
    }
    pub fn middle_ellipsis(mut self) -> Self {
        self.middle_ellipsis = true;
        self
    }
    /// 56 with one line, 72 with supporting text; 64 for a connected one line row.
    pub fn height(&self) -> f32 {
        if self.supporting.is_some() {
            72.0
        } else if self.connected.is_some() {
            64.0
        } else {
            56.0
        }
    }
}

pub struct ListResponse {
    pub row: Response,
    pub action: Response,
}

/// What a text field shows around its input.
pub struct FieldOpts<'a> {
    /// The floating label (empty: none; the field's placeholder shows instead).
    pub label: &'a str,
    pub error: Option<&'a str>,
    pub supporting: Option<&'a str>,
    pub leading: Option<Icon>,
    pub trailing: Option<Icon>,
}

impl<'a> FieldOpts<'a> {
    pub fn new(label: &'a str) -> FieldOpts<'a> {
        FieldOpts { label, error: None, supporting: None, leading: None, trailing: None }
    }
    pub fn error(mut self, e: Option<&'a str>) -> Self {
        self.error = e;
        self
    }
    pub fn supporting(mut self, s: &'a str) -> Self {
        self.supporting = Some(s);
        self
    }
    pub fn leading(mut self, i: Icon) -> Self {
        self.leading = Some(i);
        self
    }
    pub fn trailing(mut self, i: Icon) -> Self {
        self.trailing = Some(i);
        self
    }
}

/// The M3 Expressive "soft burst" shape: a circle whose radius waves `lobes` times around,
/// `r(θ) = r (1 + depth cos(lobes (θ - turn)))`, centred on `(cx, cy)` (logical px). Coverage is
/// worked out per pixel from the shape's own distance field into a mask on the stack, so a
/// frame draws it at any size, scale or turn without allocating; pixels well inside or outside
/// skip the trigonometry.
#[allow(clippy::too_many_arguments)]
pub fn fill_burst(p: &mut crate::paint::Painter, cx: f32, cy: f32, r: f32, lobes: f32, depth: f32, turn: f32, c: Color) {
    const MAX: usize = 192;
    if r <= 0.0 || c.alpha() == 0 {
        return;
    }
    let s = p.scale();
    let (rp, pcx, pcy) = (r * s, cx * s, cy * s);
    let outer = rp * (1.0 + depth.abs()) + 1.0;
    let inner = rp * (1.0 - depth.abs()) - 1.0;
    let size = ((outer * 2.0).ceil() as usize + 2).min(MAX);
    let x0 = (pcx - size as f32 / 2.0).floor() as i32;
    let y0 = (pcy - size as f32 / 2.0).floor() as i32;
    let mut mask = [0u8; MAX * MAX];
    for j in 0..size {
        let dy = y0 as f32 + j as f32 + 0.5 - pcy;
        for i in 0..size {
            let dx = x0 as f32 + i as f32 + 0.5 - pcx;
            let d = dx.hypot(dy);
            let cov = if d <= inner {
                1.0
            } else if d >= outer {
                0.0
            } else {
                let k = lobes * (dy.atan2(dx) - turn);
                let edge = rp * (1.0 + depth * k.cos());
                // the slope of the edge along the circle widens the antialiasing ramp
                let slope = rp * depth * lobes * k.sin() / d.max(1.0);
                ((edge - d) / (1.0 + slope * slope).sqrt() + 0.5).clamp(0.0, 1.0)
            };
            mask[j * size + i] = (cov * 255.0 + 0.5) as u8;
        }
    }
    p.blit_a8(x0, y0, size, size, &mask[..size * size], c);
}

impl Ui<'_, '_> {
    /// An M3 switch whose track is `r` (52 x 32 is the M3 size). The handle grows from 16 to 24
    /// when on and to 28 while pressed; track and handle are rounded squares. Returns the click.
    pub fn switch(&mut self, id: Id, r: Rect, on: bool) -> Response {
        let pal = self.pal;
        let resp = self.control(id, r);
        if resp.hovered {
            self.set_cursor(Cursor::Pointer);
        }
        let t = self.animate(id ^ 0x5357_4348, if on { 1.0 } else { 0.0 }, Motion::SPATIAL_FAST);
        let tc = t.clamp(0.0, 1.0);
        let track = pal.surface_container_highest.lerp(pal.primary, tc);
        self.p.fill_rounded_rect(r, r.h / 2.0, track);
        if tc < 1.0 {
            self.p.stroke_rounded_rect_w(r, r.h / 2.0, 2.0, pal.outline.fade(1.0 - tc));
        }
        let want = if resp.held { 28.0 } else if on { 24.0 } else { 16.0 };
        let size = self.animate(id ^ 0x5357_4853, want, Motion::SPATIAL_FAST).max(8.0);
        let travel = r.w - 32.0;
        let cx = r.x + 16.0 + travel * t;
        let handle = Rect::new(cx - size / 2.0, r.y + (r.h - size) / 2.0, size, size);
        let area = Rect::new(cx - 20.0, r.y + (r.h - 40.0) / 2.0, 40.0, 40.0);
        self.state_layer(&resp, area, 20.0, if on { pal.primary } else { pal.on_surface });
        let hot = resp.hovered || resp.held;
        let off_c = if hot { pal.on_surface_variant } else { pal.outline };
        let on_c = if hot { pal.primary_container } else { pal.on_primary };
        self.p.fill_rounded_rect(handle, size / 2.0, off_c.lerp(on_c, tc));
        if tc > 0.3 {
            self.icon_sized(handle, Icon::Check, 16.0, pal.on_primary_container.fade(tc), false);
        }
        self.focus_ring(id, r, r.h / 2.0);
        resp
    }

    /// An M3 radio button in the 40 px hit area `r`: a 20 px ring and a 10 px dot.
    pub fn radio(&mut self, id: Id, r: Rect, selected: bool) -> Response {
        let pal = self.pal;
        let resp = self.control(id, r);
        if resp.hovered {
            self.set_cursor(Cursor::Pointer);
        }
        let col = if selected {
            pal.primary
        } else if resp.hovered {
            pal.on_surface
        } else {
            pal.on_surface_variant
        };
        self.state_layer(&resp, r.centered(40.0, 40.0), 20.0, col);
        let c = r.centered(20.0, 20.0);
        self.radio_mark(id, c, selected, col);
        self.focus_ring(id, c, 10.0);
        resp
    }

    /// The ring and dot of a radio button in the 20 px square `c` (no hit area of its own).
    pub fn radio_mark(&mut self, id: Id, c: Rect, selected: bool, col: Color) {
        self.p.stroke_rounded_rect_w(c, 10.0, 2.0, col);
        let dot = self.animate(id ^ 0x5244_4F54, if selected { 10.0 } else { 0.0 }, Motion::SPATIAL_FAST).max(0.0);
        if dot > 0.5 {
            self.p.fill_rounded_rect(c.centered(dot, dot), dot / 2.0, col);
        }
    }

    /// One M3 list item filling `r`.
    pub fn list_item(&mut self, r: Rect, it: ListItem) -> ListResponse {
        let pal = self.pal;
        let row = if it.passive { self.interact(it.id, r) } else { self.control(it.id, r) };
        if row.hovered && !it.passive {
            self.set_cursor(Cursor::Pointer);
        }
        let radii = match it.connected {
            Some((i, n)) => self.connected_radii(it.id, i, n, row.hovered && !it.passive),
            None => [if it.selected { shape::LARGE } else { shape::MEDIUM }; 4],
        };
        if it.selected || it.connected.is_some() {
            self.p.fill_rounded_rect4(r, radii, if it.selected { pal.secondary_container } else { it.ground.unwrap_or(pal.surface_container) });
        }
        let ink = if it.selected { pal.on_secondary_container } else { pal.on_surface };
        let ink2 = if it.selected { pal.on_secondary_container } else { pal.on_surface_variant };
        if !it.passive {
            self.state_layer4(&row, r, radii, ink);
        }
        self.focus_ring_inset(it.id, r, radii[0]);

        let mut left = r.x + 16.0;
        if let Some(i) = it.leading {
            let c = it.leading_color.unwrap_or(ink2);
            self.icon_sized(Rect::new(left, r.y, 24.0, r.h), i, 24.0, c, false);
            left += 40.0;
        }
        let mut right = r.right() - 16.0;
        let mut action = Response::default();
        if let Some(i) = it.action {
            let b = Rect::new(r.right() - 48.0, r.y + (r.h - 40.0) / 2.0, 40.0, 40.0);
            action = self.icon_button(it.id ^ 0x4143_5449, b, i, false, true);
            if let Some(t) = it.action_tip {
                self.tooltip(&action, t);
            }
            right = b.x - 4.0;
        }
        match it.trailing {
            Trailing::None => {}
            Trailing::Check => {
                if it.selected {
                    self.icon_sized(Rect::new(right - 24.0, r.y, 24.0, r.h), Icon::Check, 24.0, pal.on_secondary_container, false);
                }
                right -= 40.0;
            }
            Trailing::Radio(on) => {
                // drawn without its own hit area: the row is the target
                let c = Rect::new(right - 20.0, r.y + (r.h - 20.0) / 2.0, 20.0, 20.0);
                let col = if on { pal.primary } else { pal.on_surface_variant };
                self.radio_mark(it.id, c, on, col);
                right -= 36.0;
            }
            Trailing::Switch(on) => {
                let t = Rect::new(right - 52.0, r.y + (r.h - 32.0) / 2.0, 52.0, 32.0);
                // the switch is a separate target on top of the row; both toggle the same value
                let stops = self.stops();
                let s = self.switch(it.id ^ 0x5357_4954, t, on);
                self.drop_stops_after(stops);
                if s.clicked {
                    return ListResponse { row: Response { clicked: true, ..row }, action };
                }
                right -= 68.0;
            }
        }
        let w = (right - left - it.reserve).max(0.0);
        let (hs, ss) = (ty::BODY_LARGE.s, ty::BODY_SMALL.s);
        if let Some(sup) = it.supporting {
            let (hy, sy) = (r.y + (r.h - 42.0) / 2.0, r.y + (r.h - 42.0) / 2.0 + 24.0);
            self.list_text(it.headline, left, hy, w, 24.0, &hs, ink, it.middle_ellipsis);
            let sc = it.supporting_color.unwrap_or(ink2);
            self.list_text(sup, left, sy, w, 18.0, &ss, sc, it.middle_ellipsis);
        } else {
            self.list_text(it.headline, left, r.y + (r.h - 24.0) / 2.0, w, 24.0, &hs, ink, it.middle_ellipsis);
        }
        ListResponse { row, action }
    }

    #[allow(clippy::too_many_arguments)]
    fn list_text(&mut self, s: &str, x: f32, y: f32, w: f32, h: f32, st: &TextStyle, c: Color, middle: bool) {
        if middle {
            let b = self.tx.baseline_in(y, h, st);
            self.tx.draw_middle_ellipsis(self.p, s, x, b, w, st, c);
        } else {
            self.text(Rect::new(x, y, w, h), s, st, c, Align::Left);
        }
    }

    /// A filled M3 text field 56 px high in `r` with a floating label and error text below
    /// (the common case of `text_field_m3`).
    pub fn labeled_field(&mut self, id: Id, r: Rect, label: &str, f: &mut TextField, error: Option<&str>) -> FieldAction {
        self.text_field_m3(id, r, f, &FieldOpts::new(label).error(error))
    }

    /// An M3 filled text field in `r`: the label rests in the field and floats
    /// up when focused or filled; supporting or error text goes below; icons at 24.
    pub fn text_field_m3(&mut self, id: Id, r: Rect, f: &mut TextField, o: &FieldOpts) -> FieldAction {
        let pal = self.pal;
        let focused = self.is_focused(id);
        let hov = self.hovered(id);
        let has_text = !f.text().is_empty();
        let floated = focused || has_text;
        let ft = self.animate(id ^ 0x464C_4F54, if floated { 1.0 } else { 0.0 }, Motion::EFFECTS_FAST).clamp(0.0, 1.0);
        let bw = self.animate(id ^ 0x4642_5744, if focused { 2.0 } else { 1.0 }, Motion::EFFECTS_FAST);
        let err = o.error.is_some();
        let rad = shape::EXTRA_SMALL;
        let lead_pad: f32 = if o.leading.is_some() { 48.0 } else { 16.0 };
        let trail_pad: f32 = if o.trailing.is_some() { 48.0 } else { 16.0 };

        // container and indicator line
        self.p.fill_rounded_rect4(r, [rad, rad, 0.0, 0.0], pal.surface_container_highest);
        if hov && !focused {
            self.p.fill_rounded_rect4(r, [rad, rad, 0.0, 0.0], pal.on_surface.fade(state::HOVER));
        }
        let (lc, lw) = if err {
            (pal.error, bw)
        } else if focused {
            (pal.primary, bw)
        } else {
            (if hov { pal.on_surface } else { pal.on_surface_variant }, 1.0)
        };
        self.p.fill_rect(Rect::new(r.x, r.bottom() - lw, r.w, lw), lc);

        // input: with a label the text sits in the lower half
        let labeled = !o.label.is_empty();
        let ir = if labeled { Rect::new(r.x, r.y + 24.0, r.w, 24.0) } else { r };
        let style = FieldStyle {
            text: ty::BODY_LARGE.s,
            color: pal.on_surface,
            placeholder: if labeled && !floated { Color::TRANSPARENT } else { pal.on_surface_variant },
            selection: pal.primary.fade(0.38),
            caret: pal.primary,
            bg: Color::TRANSPARENT,
            border: Color::TRANSPARENT,
            border_focus: Color::TRANSPARENT,
            radius: rad,
            pad: lead_pad.max(trail_pad),
        };
        // the whole container is the hit area
        if labeled {
            self.interact(id, r);
        }
        let act = self.text_field(id, ir, f, &style);

        // label: body-large resting in the field, body-small floated (switched at the halfway point)
        if labeled {
            let (rest_y, up_y) = (r.y + r.h / 2.0, r.y + 16.0);
            let cy = rest_y + (up_y - rest_y) * ft;
            let (st, lh) = if ft > 0.5 { (ty::BODY_SMALL.s, 16.0) } else { (ty::BODY_LARGE.s, 24.0) };
            let lx = r.x + 16.0 + if o.leading.is_some() && ft < 0.5 { 32.0 } else { 0.0 };
            self.text(Rect::new(lx, cy - lh / 2.0, (r.w - 32.0).max(0.0), lh), o.label, &st, if err { pal.error } else if focused { pal.primary } else { pal.on_surface_variant }, Align::Left);
        }
        if let Some(i) = o.leading {
            self.icon_sized(Rect::new(r.x + 12.0, r.y, 24.0, r.h), i, 24.0, pal.on_surface_variant, false);
        }
        if let Some(i) = o.trailing {
            self.icon_sized(Rect::new(r.right() - 36.0, r.y, 24.0, r.h), i, 24.0, if err { pal.error } else { pal.on_surface_variant }, false);
        }
        if let Some(msg) = o.error.or(o.supporting) {
            let c = if err { pal.error } else { pal.on_surface_variant };
            self.text(Rect::new(r.x + 16.0, r.bottom() + 4.0, r.w - 16.0, 16.0), msg, &ty::BODY_SMALL.s, c, Align::Left);
        }
        act
    }
}
