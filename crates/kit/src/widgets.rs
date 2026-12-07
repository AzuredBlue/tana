//! Minimal immediate-mode widgets: hit list, text field, scroll state, tooltip.

use std::time::Duration;

use unicode_segmentation::UnicodeSegmentation;

use crate::app::{Cx, ImeEvent, Key, KeyEvent};
use crate::clipboard;
use crate::paint::{Color, Painter, Rect};
use crate::text::{Text, TextStyle};

pub type Id = u32;

// ---- hits ----------------------------------------------------------------------------------

/// Rectangles registered while painting (later ones are on top), resolved on mouse events.
#[derive(Default)]
pub struct Hits {
    items: Vec<(Rect, Id)>,
    pos: (f32, f32),
    hover: Option<Id>,
    pressed: Option<Id>,
}

impl Hits {
    pub fn new() -> Hits {
        Hits { pos: (-1.0, -1.0), ..Default::default() }
    }
    /// Call at the start of every paint.
    pub fn begin(&mut self) {
        self.items.clear();
    }
    pub fn add(&mut self, r: Rect, id: Id) {
        self.items.push((r, id));
    }
    /// Registers `r` limited to the visible part `clip` (e.g. a scroll viewport).
    pub fn add_clipped(&mut self, r: Rect, clip: Rect, id: Id) {
        let v = r.intersect(&clip);
        if !v.is_empty() {
            self.items.push((v, id));
        }
    }
    pub fn at(&self, x: f32, y: f32) -> Option<Id> {
        self.items.iter().rev().find(|(r, _)| r.contains(x, y)).map(|(_, i)| *i)
    }
    /// Returns true when the hovered id changed (request a redraw).
    pub fn mouse_move(&mut self, x: f32, y: f32) -> bool {
        self.pos = (x, y);
        let h = self.at(x, y);
        let ch = h != self.hover;
        self.hover = h;
        ch
    }
    pub fn leave(&mut self) -> bool {
        self.pos = (-1.0, -1.0);
        let ch = self.hover.is_some();
        self.hover = None;
        ch
    }
    /// Re-resolves hover against the freshly painted list (call at the end of paint). Returns
    /// true if it changed, in which case the app should request another redraw.
    pub fn refresh(&mut self) -> bool {
        let (x, y) = self.pos;
        let h = self.at(x, y);
        let ch = h != self.hover;
        self.hover = h;
        ch
    }
    pub fn down(&mut self, x: f32, y: f32) -> Option<Id> {
        self.pos = (x, y);
        self.pressed = self.at(x, y);
        self.hover = self.pressed.or(self.hover);
        self.pressed
    }
    /// The id that was clicked (pressed and released on the same id), if any.
    pub fn up(&mut self, x: f32, y: f32) -> Option<Id> {
        let p = self.pressed.take();
        let u = self.at(x, y);
        if p.is_some() && p == u { u } else { None }
    }
    pub fn hover(&self) -> Option<Id> {
        self.hover
    }
    pub fn pressed(&self) -> Option<Id> {
        self.pressed
    }
    pub fn is_hover(&self, id: Id) -> bool {
        self.hover == Some(id)
    }
    pub fn is_pressed(&self, id: Id) -> bool {
        self.pressed == Some(id) && self.hover == Some(id)
    }
}

// ---- text field ----------------------------------------------------------------------------

pub struct FieldStyle {
    pub text: TextStyle,
    pub color: Color,
    pub placeholder: Color,
    pub selection: Color,
    pub caret: Color,
    pub bg: Color,
    pub border: Color,
    pub border_focus: Color,
    pub radius: f32,
    pub pad: f32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum FieldAction {
    None,
    /// Text, caret or selection changed (redraw).
    Changed,
    Submit,
    Escape,
}

#[derive(Default)]
pub struct TextField {
    text: String,
    caret: usize,
    anchor: usize,
    preedit: Option<(String, Option<(usize, usize)>)>,
    scroll: f32,
    dragging: bool,
    pub placeholder: String,
    caret_rect: Rect,
}

fn prev_grapheme(s: &str, i: usize) -> usize {
    s[..i].grapheme_indices(true).next_back().map(|(b, _)| b).unwrap_or(0)
}
fn next_grapheme(s: &str, i: usize) -> usize {
    s[i..].graphemes(true).next().map(|g| i + g.len()).unwrap_or(s.len())
}
fn prev_word(s: &str, mut i: usize) -> usize {
    let mut it = s[..i].char_indices().rev().peekable();
    while let Some(&(b, c)) = it.peek() {
        if c.is_whitespace() {
            i = b;
            it.next();
        } else {
            break;
        }
    }
    for (b, c) in it {
        if c.is_whitespace() {
            break;
        }
        i = b;
    }
    i
}
fn next_word(s: &str, mut i: usize) -> usize {
    let mut it = s[i..].char_indices().peekable();
    while let Some(&(_, c)) = it.peek() {
        if c.is_whitespace() {
            it.next();
        } else {
            break;
        }
    }
    let mut end = None;
    for (b, c) in it {
        if c.is_whitespace() {
            end = Some(b);
            break;
        }
    }
    i = end.map(|e| i + e).unwrap_or(s.len());
    i
}

impl TextField {
    pub fn new(placeholder: &str) -> TextField {
        TextField { placeholder: placeholder.into(), ..Default::default() }
    }
    pub fn text(&self) -> &str {
        &self.text
    }
    pub fn set_text(&mut self, s: &str) {
        self.text = s.to_string();
        self.caret = self.text.len();
        self.anchor = self.caret;
        self.preedit = None;
    }
    pub fn clear(&mut self) {
        self.set_text("");
    }
    pub fn selection(&self) -> Option<(usize, usize)> {
        (self.caret != self.anchor).then(|| (self.caret.min(self.anchor), self.caret.max(self.anchor)))
    }
    /// Caret rectangle from the last `draw` (logical window coords), for `Cx::set_ime_area`.
    pub fn caret_rect(&self) -> Rect {
        self.caret_rect
    }

    fn move_to(&mut self, pos: usize, extend: bool) {
        self.caret = pos;
        if !extend {
            self.anchor = pos;
        }
    }
    fn delete_selection(&mut self) -> bool {
        if let Some((a, b)) = self.selection() {
            self.text.replace_range(a..b, "");
            self.caret = a;
            self.anchor = a;
            true
        } else {
            false
        }
    }
    fn insert(&mut self, s: &str) {
        let clean: String = s.chars().map(|c| if c == '\n' || c == '\r' || c == '\t' { ' ' } else { c }).filter(|c| !c.is_control()).collect();
        if clean.is_empty() {
            return;
        }
        self.delete_selection();
        self.text.insert_str(self.caret, &clean);
        self.caret += clean.len();
        self.anchor = self.caret;
    }

    /// Handles a key press. Call only while the field has focus.
    pub fn key(&mut self, ev: &KeyEvent) -> FieldAction {
        let m = ev.mods;
        let sh = m.shift;
        let len = self.text.len();
        let alt_gr = m.ctrl && m.alt;
        let shortcut = m.ctrl && !m.alt;
        match ev.key {
            Key::Enter => return FieldAction::Submit,
            Key::Escape => return FieldAction::Escape,
            Key::Left => {
                if let (Some((a, _)), false) = (self.selection(), sh) {
                    self.move_to(a, false);
                } else {
                    let p = if m.ctrl { prev_word(&self.text, self.caret) } else { prev_grapheme(&self.text, self.caret) };
                    self.move_to(p, sh);
                }
            }
            Key::Right => {
                if let (Some((_, b)), false) = (self.selection(), sh) {
                    self.move_to(b, false);
                } else {
                    let p = if m.ctrl { next_word(&self.text, self.caret) } else { next_grapheme(&self.text, self.caret) };
                    self.move_to(p, sh);
                }
            }
            Key::Home => self.move_to(0, sh),
            Key::End => self.move_to(len, sh),
            Key::Backspace => {
                if !self.delete_selection() && self.caret > 0 {
                    let p = if m.ctrl { prev_word(&self.text, self.caret) } else { prev_grapheme(&self.text, self.caret) };
                    self.text.replace_range(p..self.caret, "");
                    self.caret = p;
                    self.anchor = p;
                }
            }
            Key::Delete => {
                if !self.delete_selection() && self.caret < len {
                    let p = if m.ctrl { next_word(&self.text, self.caret) } else { next_grapheme(&self.text, self.caret) };
                    self.text.replace_range(self.caret..p, "");
                }
            }
            // Windows reports AltGr as Ctrl+Alt: that is a typed character, not a shortcut.
            Key::Char('a') if shortcut => {
                self.anchor = 0;
                self.caret = len;
            }
            Key::Char('c') if shortcut => {
                if let Some((a, b)) = self.selection() {
                    clipboard::set(&self.text[a..b]);
                }
                return FieldAction::None;
            }
            Key::Char('x') if shortcut => {
                if let Some((a, b)) = self.selection() {
                    clipboard::set(&self.text[a..b]);
                    self.delete_selection();
                }
            }
            Key::Char('v') if shortcut => {
                if let Some(s) = clipboard::get() {
                    self.insert(&s);
                }
            }
            _ => {
                if (m.ctrl || m.alt) && !alt_gr || m.logo {
                    return FieldAction::None;
                }
                match &ev.text {
                    Some(t) if !t.chars().all(|c| c.is_control()) => self.insert(t),
                    _ => return FieldAction::None,
                }
            }
        }
        FieldAction::Changed
    }

    /// Handles IME events; returns true when the field changed.
    pub fn ime(&mut self, ev: &ImeEvent) -> bool {
        match ev {
            ImeEvent::Preedit(s, c) => {
                self.preedit = (!s.is_empty()).then(|| (s.clone(), *c));
                true
            }
            ImeEvent::Commit(s) => {
                self.preedit = None;
                self.insert(s);
                true
            }
            ImeEvent::Enabled | ImeEvent::Disabled => {
                let had = self.preedit.take().is_some();
                had
            }
        }
    }

    fn inner(rect: Rect, st: &FieldStyle) -> Rect {
        Rect::new(rect.x + st.pad, rect.y, (rect.w - 2.0 * st.pad).max(0.0), rect.h)
    }

    /// Mouse press inside the field: places the caret (shift extends, double click selects all).
    pub fn mouse_down(&mut self, tx: &mut Text, rect: Rect, st: &FieldStyle, x: f32, shift: bool, count: u32) {
        let inner = Self::inner(rect, st);
        let i = tx.index_at(&self.text, &st.text, x - inner.x + self.scroll);
        if count >= 2 {
            self.anchor = 0;
            self.caret = self.text.len();
        } else {
            self.move_to(i, shift);
            self.dragging = true;
        }
    }
    /// Mouse move while the button is held; returns true if the selection changed.
    pub fn mouse_drag(&mut self, tx: &mut Text, rect: Rect, st: &FieldStyle, x: f32) -> bool {
        if !self.dragging {
            return false;
        }
        let inner = Self::inner(rect, st);
        let i = tx.index_at(&self.text, &st.text, x - inner.x + self.scroll);
        let ch = i != self.caret;
        self.caret = i;
        ch
    }
    pub fn mouse_up(&mut self) {
        self.dragging = false;
    }
    pub fn is_dragging(&self) -> bool {
        self.dragging
    }

    pub fn draw(&mut self, p: &mut Painter, tx: &mut Text, rect: Rect, st: &FieldStyle, focused: bool) {
        p.fill_rounded_rect(rect, st.radius, st.bg);
        p.stroke_rounded_rect(rect, st.radius, if focused { st.border_focus } else { st.border });
        let inner = Self::inner(rect, st);
        let baseline = tx.baseline_in(rect.y, rect.h, &st.text);
        let lh = st.text.size * 1.3;
        let ly = rect.y + (rect.h - lh) / 2.0;

        // display string = text with the preedit spliced in at the caret
        let (disp, pre) = match &self.preedit {
            Some((pt, cur)) => {
                let mut d = String::with_capacity(self.text.len() + pt.len());
                d.push_str(&self.text[..self.caret]);
                d.push_str(pt);
                d.push_str(&self.text[self.caret..]);
                (d, Some((self.caret, pt.len(), *cur)))
            }
            None => (self.text.clone(), None),
        };
        let caret_byte = match pre {
            Some((c, plen, cur)) => c + cur.map(|(_, e)| e.min(plen)).unwrap_or(plen),
            None => self.caret,
        };
        let caret_x = tx.measure(&disp[..caret_byte], &st.text);
        let total = tx.measure(&disp, &st.text);
        if total + 2.0 <= inner.w {
            self.scroll = 0.0;
        } else {
            if caret_x - self.scroll > inner.w - 2.0 {
                self.scroll = caret_x - inner.w + 2.0;
            }
            if caret_x < self.scroll {
                self.scroll = caret_x;
            }
            self.scroll = self.scroll.clamp(0.0, (total - inner.w + 2.0).max(0.0));
        }
        let ox = inner.x - self.scroll;

        p.push_clip(inner);
        if pre.is_none() {
            if let Some((a, b)) = self.selection() {
                let x0 = tx.measure(&self.text[..a], &st.text);
                let x1 = tx.measure(&self.text[..b], &st.text);
                p.fill_rect(Rect::new(ox + x0, ly, x1 - x0, lh), st.selection);
            }
        }
        if disp.is_empty() {
            tx.draw(p, &self.placeholder, inner.x, baseline, &st.text, st.placeholder);
        } else {
            tx.draw(p, &disp, ox, baseline, &st.text, st.color);
        }
        if let Some((c, plen, _)) = pre {
            let x0 = tx.measure(&disp[..c], &st.text);
            let x1 = tx.measure(&disp[..c + plen], &st.text);
            p.hline(ox + x0, ox + x1, baseline + 2.0, st.color);
        }
        if focused {
            p.fill_rect(Rect::new((ox + caret_x).floor(), ly, 1.0, lh), st.caret);
        }
        p.pop_clip();
        self.caret_rect = Rect::new(ox + caret_x, ly, 1.0, lh);
    }
}

// ---- scroll --------------------------------------------------------------------------------

/// Vertical scroll state. Wheel smoothing is done by the kit (`Event::Scroll`); feed its `dy` to `by`.
#[derive(Default)]
pub struct Scroll {
    pub offset: f32,
    pub content: f32,
    pub view: f32,
    drag: Option<f32>,
}

const BAR_W: f32 = 10.0;

impl Scroll {
    pub fn max(&self) -> f32 {
        (self.content - self.view).max(0.0)
    }
    /// Update sizes (e.g. at paint time); keeps the offset in range.
    pub fn set_metrics(&mut self, content: f32, view: f32) {
        self.content = content;
        self.view = view;
        self.offset = self.offset.clamp(0.0, self.max());
    }
    /// Scrolls by `dy` px; returns true if the offset changed.
    pub fn by(&mut self, dy: f32) -> bool {
        self.to(self.offset + dy)
    }
    pub fn to(&mut self, off: f32) -> bool {
        let o = off.clamp(0.0, self.max());
        let ch = (o - self.offset).abs() > 0.01;
        self.offset = o;
        ch
    }
    /// The scrollbar column at the right edge of `view_rect`.
    pub fn track(view_rect: Rect) -> Rect {
        Rect::new(view_rect.right() - BAR_W, view_rect.y, BAR_W, view_rect.h)
    }
    fn thumb(&self, track: Rect) -> Option<Rect> {
        if self.max() <= 0.0 || self.content <= 0.0 {
            return None;
        }
        let th = (track.h * self.view / self.content).clamp(28.0, track.h);
        let ty = track.y + (track.h - th) * (self.offset / self.max());
        Some(Rect::new(track.x + 2.0, ty, track.w - 4.0, th))
    }
    pub fn draw_scrollbar(&self, p: &mut Painter, track: Rect, color: Color) {
        if let Some(t) = self.thumb(track) {
            p.fill_rounded_rect(t, t.w / 2.0, color);
        }
    }
    /// Press on the scrollbar column: starts a thumb drag or jumps a page. Returns true if consumed.
    pub fn mouse_down(&mut self, x: f32, y: f32, track: Rect) -> bool {
        if !track.contains(x, y) {
            return false;
        }
        let Some(t) = self.thumb(track) else { return false };
        if y >= t.y && y < t.bottom() {
            self.drag = Some(y - t.y);
        } else {
            let dir = if y < t.y { -1.0 } else { 1.0 };
            self.by(dir * self.view * 0.9);
        }
        true
    }
    /// Drag move; returns true if the offset changed.
    pub fn mouse_move(&mut self, y: f32, track: Rect) -> bool {
        let Some(grab) = self.drag else { return false };
        let Some(t) = self.thumb(track) else { return false };
        let room = (track.h - t.h).max(1.0);
        let frac = ((y - grab - track.y) / room).clamp(0.0, 1.0);
        self.to(frac * self.max())
    }
    pub fn mouse_up(&mut self) {
        self.drag = None;
    }
    pub fn is_dragging(&self) -> bool {
        self.drag.is_some()
    }
}

// ---- tooltip -------------------------------------------------------------------------------

/// Shows a label after the pointer rests on one target for 600 ms. Timer tokens are
/// `(base << 32) | generation`, so keep your own tokens below 2^32.
pub struct Tooltip {
    base: u64,
    epoch: u64,
    target: Option<Id>,
    shown: bool,
}

pub struct TooltipStyle {
    pub text: TextStyle,
    pub color: Color,
    pub bg: Color,
    pub border: Color,
}

impl Tooltip {
    pub fn new(token_base: u32) -> Tooltip {
        Tooltip { base: token_base as u64, epoch: 0, target: None, shown: false }
    }
    /// Call whenever the hovered id changes. Returns true if a visible tooltip was hidden.
    pub fn hover<M: Send + 'static>(&mut self, cx: &mut Cx<M>, id: Option<Id>) -> bool {
        if id == self.target {
            return false;
        }
        let was = self.shown;
        self.target = id;
        self.shown = false;
        self.epoch += 1;
        if id.is_some() {
            cx.after(Duration::from_millis(600), (self.base << 32) | (self.epoch & 0xFFFF_FFFF));
        }
        was
    }
    /// Call on `Event::Timer`; returns true if the tooltip became visible (redraw).
    pub fn on_timer(&mut self, token: u64) -> bool {
        if token == (self.base << 32) | (self.epoch & 0xFFFF_FFFF) && self.target.is_some() && !self.shown {
            self.shown = true;
            return true;
        }
        false
    }
    pub fn hide(&mut self) -> bool {
        let was = self.shown;
        self.shown = false;
        self.target = None;
        self.epoch += 1;
        was
    }
    /// The id the tooltip is shown for, if visible.
    pub fn visible(&self) -> Option<Id> {
        if self.shown { self.target } else { None }
    }
    /// Draws `label` under `anchor`, flipped above / clamped to the window when needed.
    pub fn draw(&self, p: &mut Painter, tx: &mut Text, anchor: Rect, label: &str, st: &TooltipStyle) {
        let (ww, wh) = p.size();
        let w = tx.measure(label, &st.text) + 16.0;
        let h = st.text.size * 1.3 + 12.0;
        let mut x = anchor.x + (anchor.w - w) / 2.0;
        let mut y = anchor.bottom() + 6.0;
        if y + h > wh {
            y = anchor.y - h - 6.0;
        }
        x = x.clamp(4.0, (ww - w - 4.0).max(4.0));
        let r = Rect::new(x, y, w, h);
        p.fill_rounded_rect(r, 6.0, st.bg);
        p.stroke_rounded_rect(r, 6.0, st.border);
        let b = tx.baseline_in(r.y, r.h, &st.text);
        tx.draw(p, label, r.x + 8.0, b, &st.text, st.color);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app::Mods;

    fn key(k: Key, mods: Mods) -> KeyEvent {
        KeyEvent { key: k, text: None, mods, repeat: false }
    }
    fn typed(s: &str) -> KeyEvent {
        KeyEvent { key: Key::Char(s.chars().next().unwrap()), text: Some(s.into()), mods: Mods::default(), repeat: false }
    }
    const NONE: Mods = Mods { shift: false, ctrl: false, alt: false, logo: false };
    const CTRL: Mods = Mods { shift: false, ctrl: true, alt: false, logo: false };
    const SHIFT: Mods = Mods { shift: true, ctrl: false, alt: false, logo: false };

    #[test]
    fn edit_and_selection() {
        let mut f = TextField::new("");
        for c in ["h", "o", "l", "a"] {
            assert_eq!(f.key(&typed(c)), FieldAction::Changed);
        }
        f.ime(&ImeEvent::Commit(" mundo e\u{301}".into()));
        assert_eq!(f.text(), "hola mundo e\u{301}");
        f.key(&key(Key::Backspace, NONE)); // removes the whole grapheme e + combining acute
        assert_eq!(f.text(), "hola mundo ");
        f.key(&key(Key::Backspace, CTRL)); // word delete eats the trailing space and "mundo"
        assert_eq!(f.text(), "hola ");
        f.key(&key(Key::Home, NONE));
        f.key(&key(Key::Right, SHIFT));
        f.key(&key(Key::Right, SHIFT));
        assert_eq!(f.selection(), Some((0, 2)));
        f.key(&key(Key::Delete, NONE));
        assert_eq!(f.text(), "la ");
        f.key(&key(Key::Char('a'), CTRL));
        assert_eq!(f.selection(), Some((0, 3)));
        f.key(&typed("x"));
        assert_eq!(f.text(), "x");
    }

    #[test]
    fn alt_gr_types_a_character_and_is_no_shortcut() {
        // Windows reports AltGr as Ctrl+Alt: AltGr+2 on a Spanish layout types "@"; AltGr+V is no paste.
        const ALT_GR: Mods = Mods { shift: false, ctrl: true, alt: true, logo: false };
        let mut f = TextField::new("");
        let at = KeyEvent { key: Key::Char('2'), text: Some("@".into()), mods: ALT_GR, repeat: false };
        assert_eq!(f.key(&at), FieldAction::Changed);
        assert_eq!(f.text(), "@");
        let v = KeyEvent { key: Key::Char('v'), text: None, mods: ALT_GR, repeat: false };
        assert_eq!(f.key(&v), FieldAction::None);
        // Plain Ctrl+letter with a control character as text still types nothing.
        let ctrl_b = KeyEvent { key: Key::Char('b'), text: Some("\u{2}".into()), mods: CTRL, repeat: false };
        assert_eq!(f.key(&ctrl_b), FieldAction::None);
        assert_eq!(f.text(), "@");
    }
}
