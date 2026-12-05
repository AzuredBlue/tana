//! More Material 3 components on top of `Ui`: switch, radio, lists with leading icons and
//! supporting text, tonal icon buttons and the outlined text field with a persistent label and
//! error text. Every look lives here (colours come from `Palette`), so a conformance pass with exact
//! M3 tokens restyles all screens from this file and `ui.rs`. Shapes stay in the square Expressive
//! family: switch tracks and handles are rounded squares, not pills.

use crate::app::Cursor;
use crate::icons::Icon;
use crate::paint::{Color, Rect};
use crate::text::{TextStyle, Weight};
use crate::ui::{Align, Motion, Response, Ui};
use crate::widgets::{FieldAction, FieldStyle, Id, TextField};

const BODY: TextStyle = TextStyle::new(Weight::Regular, 14.0);
const SUPPORT: TextStyle = TextStyle::new(Weight::Regular, 13.0);
const LABEL: TextStyle = TextStyle::new(Weight::Medium, 13.0);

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
    /// A path: the ellipsis goes in the middle.
    pub middle_ellipsis: bool,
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
        }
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
    /// 48 with one line, 64 with supporting text.
    pub fn height(&self) -> f32 {
        if self.supporting.is_some() { 64.0 } else { 48.0 }
    }
}

pub struct ListResponse {
    pub row: Response,
    pub action: Response,
}

impl Ui<'_, '_> {
    /// An M3 switch whose track is `r` (52 x 32 is the M3 size). Returns the click.
    pub fn switch(&mut self, id: Id, r: Rect, on: bool) -> Response {
        let pal = self.pal;
        let resp = self.interact(id, r);
        if resp.hovered {
            self.set_cursor(Cursor::Pointer);
        }
        let t = self.animate(id ^ 0x5357_4348, if on { 1.0 } else { 0.0 }, Motion::SPATIAL_FAST);
        let tc = pal.raised2.lerp(pal.ac_strong, t.clamp(0.0, 1.0));
        self.p.fill_rounded_rect(r, 10.0, tc);
        if t < 1.0 {
            self.p.stroke_rounded_rect(r, 10.0, pal.line_field.fade(1.0 - t.clamp(0.0, 1.0)));
        }
        let size = 16.0 + 8.0 * t.clamp(0.0, 1.0);
        let cx = r.x + 16.0 + (r.w - 32.0) * t;
        let handle = Rect::new(cx - size / 2.0, r.y + (r.h - size) / 2.0, size, size);
        self.state_layer(&resp, r, 10.0, if on { pal.ac_ink } else { pal.text });
        self.p.fill_rounded_rect(handle, 6.0, pal.text_3.lerp(pal.ac_ink, t.clamp(0.0, 1.0)));
        if on {
            self.icon(handle, Icon::Check, pal.ac_strong, false);
        }
        resp
    }

    /// An M3 radio button in the 40 px hit area `r`.
    pub fn radio(&mut self, id: Id, r: Rect, selected: bool) -> Response {
        let pal = self.pal;
        let resp = self.interact(id, r);
        if resp.hovered {
            self.set_cursor(Cursor::Pointer);
        }
        let c = Rect::new(r.x + (r.w - 20.0) / 2.0, r.y + (r.h - 20.0) / 2.0, 20.0, 20.0);
        let col = if selected { pal.ac_strong } else { pal.text_3 };
        self.state_layer(&resp, r, 20.0, col);
        self.p.stroke_rounded_rect(c, 10.0, col);
        self.p.stroke_rounded_rect(c.inset(1.0), 9.0, col);
        if selected {
            self.p.fill_rounded_rect(Rect::new(c.x + 5.0, c.y + 5.0, 10.0, 10.0), 5.0, col);
        }
        resp
    }

    /// A 40 px icon button on a tonal container.
    pub fn tonal_icon_button(&mut self, id: Id, r: Rect, i: Icon, enabled: bool) -> Response {
        let pal = self.pal;
        let resp = if enabled { self.interact(id, r) } else { Response { id, rect: r, ..Default::default() } };
        let a = if enabled { 1.0 } else { 0.4 };
        if resp.hovered && enabled {
            self.set_cursor(Cursor::Pointer);
        }
        self.p.fill_rounded_rect(r, pal.radius, pal.selected.fade(a));
        if enabled {
            self.state_layer(&resp, r, pal.radius, pal.on_selected);
        }
        self.icon(r, i, pal.on_selected.fade(a), false);
        resp
    }

    /// One M3 list item filling `r`.
    pub fn list_item(&mut self, r: Rect, it: ListItem) -> ListResponse {
        let pal = self.pal;
        let row = self.interact(it.id, r);
        let clickable = it.trailing != Trailing::None || !it.selected || it.action.is_none();
        if row.hovered && clickable {
            self.set_cursor(Cursor::Pointer);
        }
        if it.selected {
            self.p.fill_rounded_rect(r, 12.0, pal.selected);
        }
        let ink = if it.selected { pal.on_selected } else { pal.text };
        self.state_layer(&row, r, 12.0, ink);

        let mut left = r.x + 16.0;
        if let Some(i) = it.leading {
            let c = it.leading_color.unwrap_or(if it.selected { pal.on_selected } else { pal.text_3 });
            self.icon(Rect::new(left, r.y, 24.0, r.h), i, c, false);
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
                    self.icon(Rect::new(right - 24.0, r.y, 24.0, r.h), Icon::Check, pal.on_selected, false);
                }
                right -= 32.0;
            }
            Trailing::Radio(on) => {
                // drawn without its own hit area: the row is the target
                let c = Rect::new(right - 20.0, r.y + (r.h - 20.0) / 2.0, 20.0, 20.0);
                let col = if on { pal.ac_strong } else { pal.text_3 };
                self.p.stroke_rounded_rect(c, 10.0, col);
                self.p.stroke_rounded_rect(c.inset(1.0), 9.0, col);
                if on {
                    self.p.fill_rounded_rect(Rect::new(c.x + 5.0, c.y + 5.0, 10.0, 10.0), 5.0, col);
                }
                right -= 32.0;
            }
            Trailing::Switch(on) => {
                let t = Rect::new(right - 52.0, r.y + (r.h - 32.0) / 2.0, 52.0, 32.0);
                // the switch is a separate target on top of the row; both toggle the same value
                let s = self.switch(it.id ^ 0x5357_4954, t, on);
                if s.clicked {
                    return ListResponse { row: Response { clicked: true, ..row }, action };
                }
                right -= 64.0;
            }
        }
        let w = (right - left).max(0.0);
        if let Some(sup) = it.supporting {
            let (hy, sy) = (r.y + 10.0, r.y + 32.0);
            self.list_text(it.headline, left, hy, w, 20.0, &BODY, ink, it.middle_ellipsis);
            let sc = it.supporting_color.unwrap_or(if it.selected { pal.on_selected } else { pal.text_3 });
            self.text(Rect::new(left, sy, w, 20.0), sup, &SUPPORT, sc, Align::Left);
        } else {
            self.list_text(it.headline, left, r.y + (r.h - 20.0) / 2.0, w, 20.0, &BODY, ink, it.middle_ellipsis);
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

    /// An M3 outlined text field, 56 px high in `r`, with its label above (always visible, never
    /// the placeholder) and error text below. Esc, Enter and edits come back as the kit
    /// reports them.
    pub fn labeled_field(&mut self, id: Id, r: Rect, label: &str, f: &mut TextField, error: Option<&str>) -> FieldAction {
        let pal = self.pal;
        let focused = self.is_focused(id);
        let lc = if error.is_some() {
            pal.error
        } else if focused {
            pal.ac
        } else {
            pal.text_3
        };
        self.text(Rect::new(r.x, r.y - 22.0, r.w, 18.0), label, &LABEL, lc, Align::Left);
        let hov = self.hovered(id);
        let border = if error.is_some() { pal.error } else { pal.line_field };
        let style = FieldStyle {
            text: BODY,
            color: pal.text,
            placeholder: pal.text_3,
            selection: pal.ac.fade(0.38),
            caret: pal.text,
            bg: Color::TRANSPARENT,
            border: if hov && error.is_none() { pal.text_3 } else { border },
            border_focus: if error.is_some() { pal.error } else { pal.ac },
            radius: 12.0,
            pad: 16.0,
        };
        let act = self.text_field(id, r, f, &style);
        if self.is_focused(id) {
            // 2 px focus outline
            self.p.stroke_rounded_rect(r.inset(1.0), 11.0, style.border_focus);
        }
        if let Some(e) = error {
            self.text(Rect::new(r.x + 16.0, r.bottom() + 4.0, r.w - 16.0, 18.0), e, &SUPPORT, pal.error, Align::Left);
        }
        act
    }
}
