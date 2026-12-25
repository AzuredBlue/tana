//! An egui-style immediate-mode layer over the painter, text engine and hit list.
//!
//! Events only update the input snapshot (`UiState::event`) and request a redraw. `UiState::run`
//! then executes the screen code once: widgets draw themselves and return a [`Response`] computed
//! from this frame's input and the hovered id resolved from the PREVIOUS frame's hit list
//! (topmost wins: widgets registered later are on top). One-shot input (clicks, wheel, keys)
//! is cleared when the frame ends. When something that was only knowable during the frame changed
//! (hover under the new layout, a clamped scroll offset) one more redraw is requested; at rest
//! nothing runs. A click consumed in `run` usually changes app state, so apps request a redraw
//! after applying the resulting actions.

use std::time::Duration;

use crate::app::{Cursor, Cx, Event, ImeEvent, Key, KeyEvent, MouseButton};
use crate::icons::{Icon, icon};
use crate::paint::{Color, Painter, Rect};
use crate::text::{Text, TextStyle};
use crate::widgets::{FieldAction, FieldStyle, Id, Scroll, TextField};

/// A stable id from a name and an index, so screens never number widgets by hand.
pub fn id(name: &str, i: u32) -> Id {
    let mut h: u32 = 0x811c_9dc5;
    for b in name.bytes().chain(i.to_le_bytes()) {
        h = (h ^ b as u32).wrapping_mul(0x0100_0193);
    }
    h.max(1)
}

// ---- layout --------------------------------------------------------------------------------

impl Rect {
    /// `(top of height h, the rest)`.
    pub fn split_top(self, h: f32) -> (Rect, Rect) {
        let h = h.clamp(0.0, self.h);
        (Rect::new(self.x, self.y, self.w, h), Rect::new(self.x, self.y + h, self.w, self.h - h))
    }
    /// A `w` x `h` rectangle centred in `self`.
    pub fn centered(self, w: f32, h: f32) -> Rect {
        Rect::new(self.x + (self.w - w) / 2.0, self.y + (self.h - h) / 2.0, w, h)
    }
}

/// A cursor that hands out consecutive rectangles in a row or a column.
pub struct Flow {
    pub x: f32,
    pub y: f32,
    pub gap: f32,
    horizontal: bool,
}

impl Flow {
    pub fn row(x: f32, y: f32, gap: f32) -> Flow {
        Flow { x, y, gap, horizontal: true }
    }
    pub fn column(x: f32, y: f32, gap: f32) -> Flow {
        Flow { x, y, gap, horizontal: false }
    }
    /// The next `w` x `h` slot; the cursor moves past it and the gap.
    pub fn next(&mut self, w: f32, h: f32) -> Rect {
        let r = Rect::new(self.x, self.y, w, h);
        if self.horizontal {
            self.x += w + self.gap;
        } else {
            self.y += h + self.gap;
        }
        r
    }
    pub fn skip(&mut self, d: f32) {
        if self.horizontal {
            self.x += d;
        } else {
            self.y += d;
        }
    }
}

/// Fixed-size cells in columns whose gaps stretch to fill the width (the spec's justified grid).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Grid {
    pub cols: usize,
    pub gap: f32,
    pub x0: f32,
    pub item_w: f32,
    pub item_h: f32,
    pub row_gap: f32,
}

impl Grid {
    /// `n = max(1, floor((avail + min_gap) / (item_w + min_gap)))`, `gap = (avail - n w) / (n - 1)`
    /// rounded down (the remainder stays on the right).
    pub fn justified(x0: f32, avail: f32, item_w: f32, item_h: f32, min_gap: f32, row_gap: f32) -> Grid {
        let cols = (((avail + min_gap) / (item_w + min_gap)).floor() as usize).max(1);
        let gap = if cols > 1 { ((avail - item_w * cols as f32) / (cols - 1) as f32).floor().max(0.0) } else { 0.0 };
        Grid { cols, gap, x0, item_w, item_h, row_gap }
    }
    /// Cell `i` with the grid's first row starting at `y0`.
    pub fn cell(&self, i: usize, y0: f32) -> Rect {
        let (c, r) = ((i % self.cols) as f32, (i / self.cols) as f32);
        Rect::new(self.x0 + c * (self.item_w + self.gap), y0 + r * (self.item_h + self.row_gap), self.item_w, self.item_h)
    }
    pub fn rows(&self, n: usize) -> usize {
        n.div_ceil(self.cols)
    }
    /// Height of `n` cells (no trailing row gap).
    pub fn height(&self, n: usize) -> f32 {
        match self.rows(n) {
            0 => 0.0,
            r => r as f32 * self.item_h + (r - 1) as f32 * self.row_gap,
        }
    }
}

// ---- state ---------------------------------------------------------------------------------

pub use crate::tokens::Palette;
use crate::tokens::{shape, state, ty};

/// An M3 spring: `stiffness` (1/s^2) and `damping` as a ratio (1.0 = no overshoot).
#[derive(Clone, Copy, Debug)]
pub struct Motion {
    pub stiffness: f32,
    pub damping: f32,
}

impl Motion {
    /// M3 spatial springs (position, size, shape): damping 0.9, a hint of overshoot.
    pub const SPATIAL_FAST: Motion = Motion { stiffness: 1400.0, damping: 0.9 };
    pub const SPATIAL_DEFAULT: Motion = Motion { stiffness: 700.0, damping: 0.9 };
    /// Effects springs (colour, opacity) never overshoot.
    pub const EFFECTS_FAST: Motion = Motion { stiffness: 3800.0, damping: 1.0 };
    pub const EFFECTS_DEFAULT: Motion = Motion { stiffness: 1600.0, damping: 1.0 };
    pub const EFFECTS_SLOW: Motion = Motion { stiffness: 800.0, damping: 1.0 };
}

struct Anim {
    value: f32,
    vel: f32,
    touched: bool,
    /// The target the spring was last heading for, and how far it had to go then.
    target: f32,
    span: f32,
}

impl Anim {
    fn new(value: f32) -> Anim {
        Anim { value, vel: 0.0, touched: false, target: value, span: 0.0 }
    }

    /// Settled once the remaining distance is under 0.5 px, or under 1% of the distance the
    /// animation had to cover (0..1 values), and what is left of the motion is imperceptible.
    fn settled(&self, target: f32) -> bool {
        let tol = (0.01 * self.span).clamp(0.0005, 0.5);
        (self.value - target).abs() < tol && self.vel.abs() < tol * 10.0
    }
}

/// Advances a spring by `dt` seconds (semi-implicit Euler in 1 ms steps).
fn spring_step(a: &mut Anim, target: f32, m: Motion, dt: f32) {
    let c = 2.0 * m.damping * m.stiffness.sqrt();
    let mut left = dt;
    while left > 0.0 {
        let h = left.min(0.001);
        a.vel += (m.stiffness * (target - a.value) - c * a.vel) * h;
        a.value += a.vel * h;
        left -= h;
    }
}

#[derive(Default)]
struct Input {
    mouse: (f32, f32),
    down: bool,
    pressed: bool,
    released: bool,
    press_count: u32,
    click: Option<u32>,
    /// Where the right button was released this frame.
    context: Option<Id>,
    wheel: (f32, f32),
    shift: bool,
    keys: Vec<KeyEvent>,
    ime: Vec<ImeEvent>,
}

const TIP_TOKEN: u64 = 0x7100_0000_0000;

/// What survives between frames.
pub struct UiState {
    input: Input,
    hits: Vec<(Rect, Id)>,
    next: Vec<(Rect, Id)>,
    hovered: Option<Id>,
    press_id: Option<Id>,
    click_id: Option<Id>,
    /// A press inside a horizontal strip: (strip key, pointer x at the press, strip target then,
    /// moved past the click threshold).
    drag: Option<(Id, f32, f32, bool)>,
    focus: Option<Id>,
    /// This frame's tab stops in paint order, with the layer that was current when they drew.
    order: Vec<(u8, Id)>,
    layer: u8,
    /// Modals drawn so far this frame, and in the whole last one.
    traps: usize,
    traps_before: usize,
    /// This frame's keys, kept from the widgets behind a modal until it draws.
    held_keys: Vec<KeyEvent>,
    /// The keyboard moved the focus: the focused widget scrolls itself into view this frame.
    focus_moved: bool,
    moved_next: bool,
    reveal: Option<Rect>,
    pub pal: Palette,
    cursor: Cursor,
    ime_on: bool,
    ime_want: Option<Rect>,
    tip_epoch: u64,
    tip_target: Option<Id>,
    tip_shown: Option<Id>,
    tip_req: Option<(Id, Rect, String)>,
    again: bool,
    anims: std::collections::HashMap<Id, Anim>,
    moving: bool,
    moving_prev: bool,
    last_frame: Option<std::time::Instant>,
    /// Seconds this frame advances the springs by.
    dt: f32,
    fixed_dt: bool,
    /// Seconds of animation time, advanced while something is looping (indeterminate progress).
    clock: f32,
    /// Every animation jumps to its target ("Reduce motion").
    pub reduce_motion: bool,
    /// Set while a modal is up: scroll areas under it ignore the wheel (the modal draws later).
    pub wheel_blocked: bool,
    wheel_moved: bool,
}

impl UiState {
    pub fn new(pal: Palette) -> UiState {
        UiState {
            input: Input { mouse: (-1.0, -1.0), ..Default::default() },
            hits: Vec::new(),
            next: Vec::new(),
            hovered: None,
            press_id: None,
            click_id: None,
            drag: None,
            focus: None,
            order: Vec::new(),
            layer: 0,
            traps: 0,
            traps_before: 0,
            held_keys: Vec::new(),
            focus_moved: false,
            moved_next: false,
            reveal: None,
            pal,
            cursor: Cursor::Default,
            ime_on: false,
            ime_want: None,
            tip_epoch: 0,
            tip_target: None,
            tip_shown: None,
            tip_req: None,
            again: false,
            anims: Default::default(),
            moving: false,
            moving_prev: false,
            last_frame: None,
            dt: 1.0 / 60.0,
            fixed_dt: false,
            clock: 0.0,
            reduce_motion: false,
            wheel_blocked: false,
            wheel_moved: false,
        }
    }

    /// Fixes the time step of the next frames (tests).
    pub fn set_dt(&mut self, dt: f32) {
        self.dt = dt;
        self.fixed_dt = true;
    }

    /// A strip is being dragged sideways (the press moved past the click threshold).
    fn dragging(&self) -> bool {
        self.drag.is_some_and(|d| d.3)
    }

    /// Where the widget `id` was hit-tested in the last frame (its visible part).
    pub fn hit_rect(&self, id: Id) -> Option<Rect> {
        self.hits.iter().rev().find(|(_, i)| *i == id).map(|(r, _)| *r)
    }

    fn at(&self, p: (f32, f32)) -> Option<Id> {
        self.hits.iter().rev().find(|(r, _)| r.contains(p.0, p.1)).map(|(_, i)| *i)
    }

    /// Feeds one kit event into the input snapshot; requests a redraw when it matters.
    pub fn event<M: Send + 'static>(&mut self, cx: &mut Cx<M>, ev: &Event<M>) {
        if self.feed(ev, cx.mods().shift) {
            cx.request_redraw();
        }
    }

    /// `event` without a window: returns true when a redraw is needed.
    pub fn feed<M>(&mut self, ev: &Event<M>, shift: bool) -> bool {
        self.input.shift = shift;
        let mut redraw = true;
        match ev {
            Event::MouseMove { x, y } => {
                self.input.mouse = (*x, *y);
                let h = self.at((*x, *y));
                redraw = h != self.hovered || self.input.down;
                if !self.dragging() {
                    self.hovered = h;
                }
            }
            Event::MouseLeave => {
                self.input.mouse = (-1.0, -1.0);
                redraw = self.hovered.take().is_some();
            }
            Event::MouseDown { button: MouseButton::Left, x, y, count } => {
                self.input.mouse = (*x, *y);
                self.input.down = true;
                self.input.pressed = true;
                self.input.press_count = *count;
                self.press_id = self.at((*x, *y));
                self.hovered = self.press_id;
                self.tip_shown = None;
            }
            Event::MouseUp { button: MouseButton::Left, .. } => {
                self.input.down = false;
                self.input.released = true;
            }
            Event::Click { button: MouseButton::Left, x, y, count } => {
                self.input.click = Some(*count);
                self.click_id = self.at((*x, *y));
            }
            Event::MouseUp { button: MouseButton::Right, x, y } => {
                self.input.mouse = (*x, *y);
                self.input.context = self.at((*x, *y));
                self.tip_shown = None;
            }
            Event::Scroll { dx, dy } => {
                if self.input.shift {
                    self.input.wheel.0 += dx + dy;
                } else {
                    self.input.wheel.0 += dx;
                    self.input.wheel.1 += dy;
                }
            }
            Event::KeyDown(k) => self.input.keys.push(k.clone()),
            Event::Ime(i) => self.input.ime.push(i.clone()),
            Event::Timer(t) if *t == TIP_TOKEN | (self.tip_epoch & 0xFFFF_FFFF) => self.tip_shown = self.tip_target,
            _ => redraw = false,
        }
        redraw
    }

    /// Runs `f` as one frame: widgets paint into `p` and return their responses.
    pub fn run<M: Send + 'static>(&mut self, cx: &mut Cx<M>, p: &mut Painter, f: impl FnOnce(&mut Ui)) {
        let (size, scale) = (cx.size(), cx.scale());
        let wheel = self.input.wheel != (0.0, 0.0);
        let fx = self.frame(size, scale, p, &mut cx.text, f);
        // A wheel step at a boundary (or outside a scroll area) has no tail.
        cx.stop_wheel = wheel && !self.wheel_moved;
        cx.set_cursor(fx.cursor);
        if let Some(on) = fx.ime_allowed {
            cx.set_ime_allowed(on);
        }
        if let Some(r) = fx.ime_area {
            cx.set_ime_area(r);
        }
        if let Some(token) = fx.tooltip_timer {
            cx.after(Duration::from_millis(600), token);
        }
        if fx.redraw {
            cx.request_redraw();
        }
    }

    /// `run` without a window: returns what the window should do afterwards.
    pub fn frame(&mut self, size: (f32, f32), scale: f32, p: &mut Painter, tx: &mut Text, f: impl FnOnce(&mut Ui)) -> Effects {
        self.next.clear();
        self.wheel_moved = false;
        self.order.clear();
        self.layer = 0;
        self.traps_before = std::mem::take(&mut self.traps);
        if self.traps_before > 0 {
            std::mem::swap(&mut self.held_keys, &mut self.input.keys);
        }
        let now = std::time::Instant::now();
        if !self.fixed_dt {
            // After an idle gap the first step is one nominal frame, not the whole gap.
            self.dt = match (self.moving_prev, self.last_frame) {
                (true, Some(l)) => (now - l).as_secs_f32().clamp(0.001, 0.05),
                _ => 1.0 / 60.0,
            };
        }
        self.last_frame = Some(now);
        self.clock += self.dt;
        self.moving = false;
        {
            let pal = self.pal;
            let mut ui = Ui { st: self, p, tx, pal, size, scale };
            f(&mut ui);
            ui.draw_tooltip();
        }
        self.end()
    }

    /// Tab and Shift+Tab: focus moves to the next or previous tab stop in paint order (stops
    /// are grouped by layer, the bar before the content). Past either end it wraps.
    fn tab_focus(&mut self) {
        let Some(i) = self.input.keys.iter().position(|k| k.key == Key::Tab && !k.mods.ctrl && !k.mods.alt) else { return };
        let back = self.input.keys.remove(i).mods.shift;
        let mut stops = self.order.clone();
        stops.sort_by_key(|s| s.0);
        let n = stops.len();
        if n == 0 {
            return;
        }
        let at = self.focus.and_then(|f| stops.iter().position(|s| s.1 == f));
        let to = match (at, back) {
            (Some(a), false) => (a + 1) % n,
            (Some(a), true) => (a + n - 1) % n,
            (None, false) => 0,
            (None, true) => n - 1,
        };
        self.focus = Some(stops[to].1);
        self.focus_moved = true;
        self.again = true;
    }

    fn end(&mut self) -> Effects {
        std::mem::swap(&mut self.hits, &mut self.next);
        if !self.input.down {
            self.drag = None;
        }
        let h = if self.dragging() { None } else { self.at(self.input.mouse) };
        if h != self.hovered {
            self.hovered = h;
            self.again = true;
        }
        if self.input.released {
            self.press_id = None;
        }
        self.click_id = None;
        self.focus_moved = std::mem::take(&mut self.moved_next);
        self.reveal = None;
        self.tab_focus();
        let inp = &mut self.input;
        (inp.pressed, inp.released, inp.click, inp.context, inp.wheel) = (false, false, None, None, (0.0, 0.0));
        inp.keys.clear();
        inp.ime.clear();
        if !self.held_keys.is_empty() {
            // The modal they were kept for is gone: the next frame has them.
            std::mem::swap(&mut self.held_keys, &mut inp.keys);
            self.again = true;
        }
        let mut fx = Effects { cursor: std::mem::replace(&mut self.cursor, Cursor::Default), ..Default::default() };
        let want = self.ime_want.take();
        if want.is_some() != self.ime_on {
            self.ime_on = want.is_some();
            fx.ime_allowed = Some(self.ime_on);
        }
        fx.ime_area = want;
        let target = self.tip_req.take().map(|t| t.0);
        if target != self.tip_target {
            self.tip_target = target;
            self.tip_shown = None;
            self.tip_epoch += 1;
            if target.is_some() {
                fx.tooltip_timer = Some(TIP_TOKEN | (self.tip_epoch & 0xFFFF_FFFF));
            }
        }
        self.anims.retain(|_, a| std::mem::take(&mut a.touched));
        self.moving_prev = self.moving;
        fx.redraw = std::mem::take(&mut self.again) || self.moving;
        fx
    }
}

/// What a frame asks of the window (applied by `UiState::run`).
#[derive(Default)]
pub struct Effects {
    pub cursor: Cursor,
    pub ime_allowed: Option<bool>,
    pub ime_area: Option<Rect>,
    /// Arm a 600 ms timer that delivers this token.
    pub tooltip_timer: Option<u64>,
    pub redraw: bool,
}

// ---- widgets -------------------------------------------------------------------------------

#[derive(Clone, Copy, Debug, Default)]
pub struct Response {
    pub id: Id,
    pub rect: Rect,
    pub hovered: bool,
    /// The press started on this frame, on this widget.
    pub pressed: bool,
    /// The button is held and the press started here.
    pub held: bool,
    pub clicked: bool,
    pub double_clicked: bool,
    /// The right button was released over the widget.
    pub context_clicked: bool,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Align {
    Left,
    Center,
    Right,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum ButtonStyle {
    Primary,
    Secondary,
    Ghost,
}

/// M3 button variants. Round at rest; pressed buttons and checked toggles use the square shape.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ButtonVariant {
    Filled,
    Tonal,
    Outlined,
    Text,
    /// No shadows exist here: drawn like Tonal.
    Elevated,
}

/// M3 Expressive sizes, shared by buttons and icon buttons: extra small to extra large.
#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum ButtonSize {
    XS,
    S,
    M,
    L,
    XL,
}

/// The token row of one size.
#[derive(Clone, Copy)]
pub struct SizeSpec {
    pub height: f32,
    pub pad: f32,
    pub icon: f32,
    pub gap: f32,
    pub label: crate::tokens::Ty,
    /// Corner radius of the square shape at rest, and while pressed (the Expressive morph).
    pub square: f32,
    pub pressed: f32,
    pub outline: f32,
}

impl ButtonSize {
    pub fn spec(self) -> SizeSpec {
        use shape::*;
        match self {
            ButtonSize::XS => SizeSpec { height: 32.0, pad: 12.0, icon: 20.0, gap: 4.0, label: ty::LABEL_LARGE, square: MEDIUM, pressed: SMALL, outline: 1.0 },
            ButtonSize::S => SizeSpec { height: 40.0, pad: 16.0, icon: 20.0, gap: 8.0, label: ty::LABEL_LARGE, square: MEDIUM, pressed: SMALL, outline: 1.0 },
            ButtonSize::M => SizeSpec { height: 56.0, pad: 24.0, icon: 24.0, gap: 8.0, label: ty::TITLE_MEDIUM, square: LARGE, pressed: SMALL, outline: 1.0 },
            ButtonSize::L => SizeSpec { height: 96.0, pad: 48.0, icon: 32.0, gap: 12.0, label: ty::HEADLINE_SMALL, square: EXTRA_LARGE, pressed: SMALL, outline: 2.0 },
            ButtonSize::XL => SizeSpec { height: 136.0, pad: 64.0, icon: 40.0, gap: 16.0, label: ty::HEADLINE_LARGE, square: EXTRA_LARGE, pressed: SMALL, outline: 3.0 },
        }
    }
}

pub struct MenuItem<'a> {
    pub label: &'a str,
    pub icon: Option<Icon>,
    pub enabled: bool,
    /// The current choice: drawn on `secondary-container` with a check.
    pub selected: bool,
    /// The item starts a new group: a separate container under the previous one.
    pub group: bool,
    /// The item is the menu's main action: its icon and label take `primary`.
    pub primary: bool,
}

impl<'a> MenuItem<'a> {
    pub fn new(label: &'a str) -> MenuItem<'a> {
        MenuItem { label, icon: None, enabled: true, selected: false, group: false, primary: false }
    }
    pub fn group(mut self) -> Self {
        self.group = true;
        self
    }
    pub fn primary(mut self) -> Self {
        self.primary = true;
        self
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    pub fn selected(mut self, s: bool) -> Self {
        self.selected = s;
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
pub enum MenuResult {
    Open,
    Chosen(usize),
    Dismissed,
}

/// Logical px a press must move before it is a drag instead of a click.
const DRAG_THRESHOLD: f32 = 5.0;

/// Horizontal scroll state of a row.
#[derive(Default)]
pub struct HScroll {
    /// Where the content is drawn now (follows `target` with a spatial spring).
    pub offset: f32,
    /// Where the scroll is going (arrows and wheel move this).
    pub target: f32,
    pub content: f32,
    pub view: f32,
}

impl HScroll {
    pub fn max(&self) -> f32 {
        (self.content - self.view).max(0.0)
    }
    /// Sets the target offset; returns true when it changed.
    pub fn to(&mut self, off: f32) -> bool {
        let o = off.clamp(0.0, self.max());
        let ch = (o - self.target).abs() > 0.01;
        self.target = o;
        ch
    }
    pub fn by(&mut self, dx: f32) -> bool {
        self.to(self.target + dx)
    }
}

/// Button builder: `Button::new(id, "Play").icon(Icon::Play).variant(ButtonVariant::Filled).show(ui, rect)`.
/// `toggle(selected)` makes it a toggle button (selected: the stronger container).
pub struct Button<'a> {
    id: Id,
    label: &'a str,
    icon: Option<Icon>,
    trailing: Option<Icon>,
    style: ButtonVariant,
    enabled: bool,
    size: ButtonSize,
    h: f32,
    pad: f32,
    toggle: Option<bool>,
}

impl<'a> Button<'a> {
    pub fn new(id: Id, label: &'a str) -> Button<'a> {
        let s = ButtonSize::XS.spec();
        Button { id, label, icon: None, trailing: None, style: ButtonVariant::Tonal, enabled: true, size: ButtonSize::XS, h: s.height, pad: s.pad, toggle: None }
    }
    /// A toggle button in its `selected` state.
    pub fn toggle(mut self, selected: bool) -> Self {
        self.toggle = Some(selected);
        self
    }
    pub fn icon(mut self, i: Icon) -> Self {
        self.icon = Some(i);
        self
    }
    /// An icon after the label (a menu button's chevron).
    pub fn trailing_icon(mut self, i: Icon) -> Self {
        self.trailing = Some(i);
        self
    }
    pub fn variant(mut self, v: ButtonVariant) -> Self {
        self.style = v;
        self
    }
    pub fn size(mut self, s: ButtonSize) -> Self {
        let sp = s.spec();
        (self.size, self.h, self.pad) = (s, sp.height, sp.pad);
        self
    }
    /// The older three-way style: Primary is Filled, Secondary Tonal, Ghost Text.
    pub fn style(mut self, s: ButtonStyle) -> Self {
        self.style = match s {
            ButtonStyle::Primary => ButtonVariant::Filled,
            ButtonStyle::Secondary => ButtonVariant::Tonal,
            ButtonStyle::Ghost => ButtonVariant::Text,
        };
        self
    }
    pub fn enabled(mut self, e: bool) -> Self {
        self.enabled = e;
        self
    }
    pub fn height(mut self, h: f32) -> Self {
        self.h = h;
        self
    }
    pub fn pad(mut self, p: f32) -> Self {
        self.pad = p;
        self
    }
    fn tstyle(&self) -> TextStyle {
        self.size.spec().label.s
    }
    /// Width the button wants (label, icons and padding).
    pub fn width(&self, ui: &mut Ui) -> f32 {
        let ts = self.tstyle();
        let sp = self.size.spec();
        let t = if self.label.is_empty() { 0.0 } else { ui.tx.measure(self.label, &ts) };
        let gap = if t > 0.0 { sp.gap } else { 0.0 };
        let lead = if self.icon.is_some() { sp.icon + gap } else { 0.0 };
        let trail = if self.trailing.is_some() { sp.icon + gap } else { 0.0 };
        2.0 * self.pad + t + lead + trail
    }
    /// Container, content and outline colours (M3-TOKENS section 5), before disabling.
    fn colors(&self, pal: &Palette) -> (Color, Color, Option<Color>) {
        variant_colors(self.style, self.toggle, pal)
    }
}

/// Colours of a button variant; `sel` is the toggle state (`None`: not a toggle).
pub(crate) fn variant_colors(style: ButtonVariant, sel: Option<bool>, pal: &Palette) -> (Color, Color, Option<Color>) {
    {
        match style {
            ButtonVariant::Filled => match sel {
                Some(false) => (pal.surface_container, pal.on_surface_variant, None),
                _ => (pal.primary, pal.on_primary, None),
            },
            ButtonVariant::Tonal => match sel {
                Some(true) => (pal.secondary, pal.on_secondary, None),
                _ => (pal.secondary_container, pal.on_secondary_container, None),
            },
            ButtonVariant::Elevated => match sel {
                Some(true) => (pal.primary, pal.on_primary, None),
                _ => (pal.surface_container_low, pal.primary, None),
            },
            ButtonVariant::Outlined => match sel {
                Some(true) => (pal.inverse_surface, pal.inverse_on_surface, None),
                _ => (Color::TRANSPARENT, pal.on_surface_variant, Some(pal.outline_variant)),
            },
            ButtonVariant::Text => (Color::TRANSPARENT, pal.primary, None),
        }
    }
}

impl Button<'_> {
    /// At `(x, y)`, as wide as its content.
    pub fn show_at(self, ui: &mut Ui, x: f32, y: f32) -> Response {
        let w = self.width(ui);
        let r = Rect::new(x, y, w, self.h);
        self.show(ui, r)
    }
    pub fn show(self, ui: &mut Ui, r: Rect) -> Response {
        let pal = ui.pal;
        let resp = if self.enabled { ui.control(self.id, r) } else { Response { id: self.id, rect: r, ..Default::default() } };
        if resp.hovered && self.enabled {
            ui.set_cursor(Cursor::Pointer);
        }
        // M3: a container colour, with the state layer of the content colour on top. The corner
        // radius is the square shape and springs to the smaller pressed shape while held.
        let sp = self.size.spec();
        let (bg, content, outline) = self.colors(&pal);
        // default shape: round (full); pressed morphs to the small square, a selected toggle
        // rests on the squarer shape
        let rest = if self.toggle == Some(true) { sp.square } else { r.h / 2.0 };
        let target = if resp.held && self.enabled { sp.pressed } else { rest };
        let rad = ui.animate(self.id ^ 0x5348_4150, target, Motion::SPATIAL_FAST).max(0.0);
        if self.enabled {
            ui.p.fill_rounded_rect(r, rad, bg);
        } else if self.style != ButtonVariant::Text && self.style != ButtonVariant::Outlined {
            ui.p.fill_rounded_rect(r, rad, pal.on_surface.fade(state::DISABLED_CONTAINER));
        }
        if let Some(o) = outline {
            let o = if self.enabled { o } else { pal.on_surface.fade(0.12) };
            ui.p.stroke_rounded_rect_w(r, rad, sp.outline, o);
        }
        let fg = if self.enabled { content } else { pal.on_surface.fade(state::DISABLED_CONTENT) };
        if self.enabled {
            ui.state_layer(&resp, r, rad, content);
            ui.focus_ring(self.id, r, rad);
        }
        let ts = self.tstyle();
        let tw = if self.label.is_empty() { 0.0 } else { ui.tx.measure(self.label, &ts) };
        let gap = if tw > 0.0 { sp.gap } else { 0.0 };
        let lead = if self.icon.is_some() { sp.icon + gap } else { 0.0 };
        let trail = if self.trailing.is_some() { sp.icon + gap } else { 0.0 };
        let mut x = r.x + (r.w - tw - lead - trail) / 2.0;
        if let Some(i) = self.icon {
            ui.icon_sized(Rect::new(x, r.y, sp.icon, r.h), i, sp.icon, fg, false);
            x += lead;
        }
        if tw > 0.0 {
            let b = ui.tx.baseline_in(r.y, r.h, &ts);
            ui.tx.draw(ui.p, self.label, x, b, &ts, fg);
            x += tw + gap;
        }
        if let Some(i) = self.trailing {
            ui.icon_sized(Rect::new(x, r.y, sp.icon, r.h), i, sp.icon, fg, false);
        }
        resp
    }
}

/// One frame's drawing and input surface.
pub struct Ui<'a, 'b> {
    st: &'a mut UiState,
    pub p: &'a mut Painter<'b>,
    pub tx: &'a mut Text,
    pub pal: Palette,
    /// Logical window size.
    pub size: (f32, f32),
    pub scale: f32,
}

impl Ui<'_, '_> {
    // -- input --

    pub fn mouse(&self) -> (f32, f32) {
        self.st.input.mouse
    }
    pub fn hovered(&self, id: Id) -> bool {
        self.st.hovered == Some(id)
    }
    pub fn hover_any(&self, ids: &[Id]) -> bool {
        self.st.hovered.is_some_and(|h| ids.contains(&h))
    }
    /// The button is held down and the press started on `id`.
    pub fn held_id(&self, id: Id) -> bool {
        self.st.input.down && self.st.press_id == Some(id)
    }
    pub fn press_count(&self) -> u32 {
        self.st.input.press_count
    }
    pub fn set_cursor(&mut self, c: Cursor) {
        self.st.cursor = c;
    }
    /// Asks for another frame (state changed during this one).
    pub fn request_redraw(&mut self) {
        self.st.again = true;
    }
    /// A spring-animated value following `target` (see [`Motion`]). The first call with an id
    /// starts at `target`; once settled it snaps and stops asking for frames, so idle stays free.
    pub fn animate(&mut self, key: Id, target: f32, m: Motion) -> f32 {
        self.animate_from(key, target, target, m)
    }

    /// Like `animate`, but a new animation starts at `from` (e.g. a sheet sliding in).
    pub fn animate_from(&mut self, key: Id, from: f32, target: f32, m: Motion) -> f32 {
        let dt = self.st.dt;
        let reduce = self.st.reduce_motion;
        let a = self.st.anims.entry(key).or_insert_with(|| Anim::new(if reduce { target } else { from }));
        a.touched = true;
        if a.target != target {
            (a.target, a.span) = (target, (target - a.value).abs());
        }
        if reduce {
            (a.value, a.vel) = (target, 0.0);
        } else {
            spring_step(a, target, m, dt);
        }
        if a.settled(target) {
            (a.value, a.vel) = (target, 0.0);
        } else {
            self.st.moving = true;
        }
        a.value
    }

    /// While on, scroll areas ignore the wheel: call it around the page under a modal sheet.
    pub fn block_wheel(&mut self, on: bool) {
        self.st.wheel_blocked = on;
    }

    /// Jumps an animation to `value` with no motion (e.g. after a wheel scroll).
    pub fn snap(&mut self, key: Id, value: f32) {
        self.st.anims.insert(key, Anim { touched: true, ..Anim::new(value) });
    }

    /// Draws the M3 state layer of a widget: `content` over `r` at 8% (hover) or 10% (focus,
    /// pressed), faded with an effects spring. Returns the animated amount: 1.0 at hover, 1.25
    /// when pressed or focused.
    pub fn state_layer(&mut self, resp: &Response, r: Rect, radius: f32, content: Color) -> f32 {
        let on = if resp.held || (self.is_focused(resp.id) && !resp.hovered) { state::PRESSED / state::HOVER } else if resp.hovered { 1.0 } else { 0.0 };
        let t = self.animate(resp.id ^ 0x5157_4C59, on, Motion::EFFECTS_FAST);
        if t > 0.01 {
            self.p.fill_rounded_rect(r, radius, content.fade(state::HOVER * t));
        }
        t
    }

    /// `state_layer` over a shape with four different corner radii `[tl, tr, br, bl]`.
    pub fn state_layer4(&mut self, resp: &Response, r: Rect, radii: [f32; 4], content: Color) -> f32 {
        let on = if resp.held || (self.is_focused(resp.id) && !resp.hovered) { state::PRESSED / state::HOVER } else if resp.hovered { 1.0 } else { 0.0 };
        let t = self.animate(resp.id ^ 0x5157_4C59, on, Motion::EFFECTS_FAST);
        if t > 0.01 {
            self.p.fill_rounded_rect4(r, radii, content.fade(state::HOVER * t));
        }
        t
    }

    /// The M3 focus indicator (3 px `secondary`, 2 px outside the container) while `id` has focus.
    pub fn focus_ring(&mut self, id: Id, r: Rect, radius: f32) {
        if self.is_focused(id) {
            let c = self.pal.secondary;
            self.p.stroke_rounded_rect_w(r.inset(-5.0), radius + 5.0, 3.0, c);
        }
    }

    /// Corner radii of row `i` of `n` in a connected list: 16 outer, 4 inner. A `raised`
    /// (hovered, clickable) row springs its inner corners to 12.
    pub fn connected_radii(&mut self, id: Id, i: usize, n: usize, raised: bool) -> [f32; 4] {
        let want = if raised { shape::MEDIUM } else { shape::EXTRA_SMALL };
        let inner = self.animate(id ^ 0x434F_524E, want, Motion::SPATIAL_FAST).max(0.0);
        shape::connected(i, n, shape::LARGE, inner)
    }

    /// Seconds on the looping clock (advances while a widget calls `keep_animating`).
    pub fn clock(&self) -> f32 {
        self.st.clock
    }
    /// Asks for a frame after this one (indeterminate progress and the loading indicator).
    pub fn keep_animating(&mut self) {
        self.st.moving = true;
    }

    /// A focusable widget: `interact` plus a tab stop (in paint order). While focused, Enter
    /// and Space click it and a keyboard focus change scrolls it into view.
    pub fn control(&mut self, id: Id, r: Rect) -> Response {
        let mut resp = self.interact(id, r);
        if self.visible(r) {
            self.st.order.push((self.st.layer, id));
        }
        if self.is_focused(id) {
            if self.st.focus_moved {
                self.scroll_into_view(r);
            }
            if self.key(Key::Enter, false, false) || self.key(Key::Char(' '), false, false) {
                resp.clicked = true;
            }
        }
        resp
    }

    /// Tab stops registered from now on sort after those of lower layers (the title bar is
    /// layer 0, the content layer 1).
    pub fn focus_layer(&mut self, layer: u8) {
        self.st.layer = layer;
    }

    /// Number of tab stops so far this frame, and `drop_stops_after(n)` to forget the ones added
    /// since (a widget inside another focusable one, e.g. a switch in a list row).
    pub(crate) fn stops(&self) -> usize {
        self.st.order.len()
    }
    pub(crate) fn drop_stops_after(&mut self, n: usize) {
        self.st.order.truncate(n);
    }

    /// The focus ring inside the container (for controls flush with other content or clipped).
    pub fn focus_ring_inset(&mut self, id: Id, r: Rect, radius: f32) {
        if self.is_focused(id) {
            let c = self.pal.secondary;
            self.p.stroke_rounded_rect_w(r, radius, 3.0, c);
        }
    }

    /// A modal (sheet, dialog, menu) draws from here on: widgets behind it are no longer tab stops
    /// and, while it stays up, get no keys.
    pub fn trap_focus(&mut self) {
        self.st.order.clear();
        self.st.traps += 1;
        // The topmost modal takes the keys.
        if self.st.traps == self.st.traps_before {
            self.st.input.keys.append(&mut self.st.held_keys);
        }
    }

    /// A modal drew this frame.
    pub fn trapped(&self) -> bool {
        self.st.traps > 0
    }

    /// Moves the focus by keyboard (arrows): the focus ring shows and the widget scrolls into
    /// view when it draws.
    pub fn focus_by_key(&mut self, id: Id) {
        self.st.focus = Some(id);
        self.st.moved_next = true;
        self.st.again = true;
    }

    /// Asks the enclosing scroll areas to bring `r` into view (this frame only).
    pub fn scroll_into_view(&mut self, r: Rect) {
        self.st.reveal = Some(r);
    }

    pub fn focus(&self) -> Option<Id> {
        self.st.focus
    }
    pub fn is_focused(&self, id: Id) -> bool {
        self.st.focus == Some(id)
    }
    pub fn set_focus(&mut self, id: Option<Id>) {
        self.st.focus = id;
    }
    /// Consumes a key press (ctrl and alt must match exactly, shift is ignored).
    pub fn key(&mut self, key: Key, ctrl: bool, alt: bool) -> bool {
        let keys = &mut self.st.input.keys;
        match keys.iter().position(|k| k.key == key && k.mods.ctrl == ctrl && k.mods.alt == alt) {
            Some(i) => {
                keys.remove(i);
                true
            }
            None => false,
        }
    }

    /// Skip looking up the focused card in large collections on pointer-only frames.
    pub fn arrow_pending(&self) -> bool {
        self.st.input.keys.iter().any(|k| matches!(k.key, Key::Left | Key::Right | Key::Up | Key::Down))
    }
    /// The part of `r` the current clip leaves visible.
    pub fn visible_rect(&self, r: Rect) -> Rect {
        r.intersect(&self.p.clip_rect())
    }
    pub fn visible(&self, r: Rect) -> bool {
        !self.visible_rect(r).is_empty()
    }

    /// Registers `r` (limited to the clip) as a hit target and reports what happened to it.
    pub fn interact(&mut self, id: Id, r: Rect) -> Response {
        let vis = self.visible_rect(r);
        let mut resp = Response { id, rect: r, ..Default::default() };
        if vis.is_empty() {
            return resp;
        }
        self.st.next.push((vis, id));
        let s = &*self.st;
        resp.hovered = s.hovered == Some(id);
        resp.pressed = s.input.pressed && s.press_id == Some(id);
        resp.held = s.input.down && s.press_id == Some(id);
        resp.context_clicked = s.input.context == Some(id);
        if let Some(count) = s.input.click {
            resp.clicked = s.press_id == Some(id) && s.click_id == Some(id);
            resp.double_clicked = resp.clicked && count >= 2;
        }
        resp
    }

    // -- text and icons --

    pub fn measure(&mut self, s: &str, st: &TextStyle) -> f32 {
        self.tx.measure(s, st)
    }
    /// One line centred vertically in `r`, end ellipsis at `r.w`. Returns the drawn width.
    pub fn text(&mut self, r: Rect, s: &str, st: &TextStyle, c: Color, a: Align) -> f32 {
        if !self.visible(r) {
            return 0.0;
        }
        let b = self.tx.baseline_in(r.y, r.h, st);
        if a == Align::Left {
            return self.tx.draw_ellipsis(self.p, s, r.x, b, r.w, st, c);
        }
        let t = self.tx.fit_end(s, r.w, st);
        let w = self.tx.measure(&t, st);
        let x = if a == Align::Right { r.right() - w } else { r.x + (r.w - w) / 2.0 };
        self.tx.draw(self.p, &t, x, b, st, c)
    }
    /// Word-wrapped text from the top-left of `r`, wrapped at `r.w`; returns the number of lines.
    pub fn text_wrapped(&mut self, r: Rect, max_lines: usize, lh: f32, s: &str, st: &TextStyle, c: Color) -> usize {
        self.tx.draw_wrapped(self.p, s, r.x, r.y, r.w, max_lines, lh, st, c)
    }
    /// An icon of 16 px centred in `r` (`mirror` flips it horizontally,
    /// which is how chevron-right is made).
    pub fn icon(&mut self, r: Rect, i: Icon, c: Color, mirror: bool) {
        self.icon_sized(r, i, 16.0, c, mirror);
    }
    /// An icon centred in `r` at the nearest of 16, 20 and 24 logical px.
    pub fn icon_sized(&mut self, r: Rect, i: Icon, size: f32, c: Color, mirror: bool) {
        let m = icon(i, size as u32, self.scale);
        if mirror {
            self.p.draw_mask_flipped(&m, r, c);
        } else {
            self.p.draw_mask(&m, r, c);
        }
    }

    // -- widgets --

    /// A standard (container-less) icon button filling `r`; the size row follows `r.h`.
    pub fn icon_button(&mut self, id: Id, r: Rect, i: Icon, mirror: bool, enabled: bool) -> Response {
        crate::components::IconButton::new(id, i).mirror(mirror).enabled(enabled).fit(r.h).show(self, r)
    }

    /// An M3 checkbox: 18 px box, corner 2, in the 40 px hit and state area `r` (centred). Pass
    /// `r` of any size; the box is always 18.
    pub fn checkbox(&mut self, id: Id, r: Rect, checked: bool) -> Response {
        let pal = self.pal;
        let resp = self.control(id, r);
        if resp.hovered {
            self.set_cursor(Cursor::Pointer);
        }
        let on = if checked { 1.0 } else { 0.0 };
        let t = self.animate(id ^ 0x4348_4B58, on, Motion::EFFECTS_FAST).clamp(0.0, 1.0);
        let area = r.centered(40.0, 40.0);
        let ink = if checked { pal.primary } else { pal.on_surface_variant.lerp(pal.on_surface, if resp.hovered { 1.0 } else { 0.0 }) };
        self.state_layer(&resp, area, 20.0, ink);
        let b = r.centered(18.0, 18.0);
        if t < 1.0 {
            self.p.stroke_rounded_rect_w(b, 2.0, 2.0, ink.fade(1.0 - t));
        }
        if t > 0.0 {
            self.p.fill_rounded_rect(b, 2.0, pal.primary.fade(t));
            self.icon_sized(b, Icon::Check, 16.0, pal.on_primary.fade(t), false);
        }
        self.focus_ring(id, b, 2.0);
        resp
    }

    /// `[-] value [+]` at `(x, y)`; returns true when `value` changed.
    pub fn stepper(&mut self, (minus, plus): (Id, Id), x: f32, y: f32, value: &mut i32, min: i32, max: i32) -> bool {
        let st = ty::LABEL_LARGE.s;
        let (m, v, pl) = (Rect::new(x, y, 32.0, 32.0), Rect::new(x + 32.0, y, 56.0, 32.0), Rect::new(x + 88.0, y, 32.0, 32.0));
        let before = *value;
        if self.icon_button(minus, m, Icon::Minus, false, *value > min).clicked {
            *value -= 1;
        }
        if self.icon_button(plus, pl, Icon::Plus, false, *value < max).clicked {
            *value += 1;
        }
        let c = self.pal.on_surface;
        self.text(v, &value.to_string(), &st, c, Align::Center);
        *value != before
    }

    /// A single-line field with focus handling: click focuses, a click elsewhere blurs, keys and
    /// IME go to it while focused. Returns what the keyboard asked for (`Submit`, `Escape`, ...).
    pub fn text_field(&mut self, id: Id, r: Rect, f: &mut TextField, style: &FieldStyle) -> FieldAction {
        let resp = self.interact(id, r);
        if self.visible(r) {
            self.st.order.push((self.st.layer, id));
        }
        if resp.hovered {
            self.set_cursor(Cursor::Text);
        }
        let (mx, shift) = (self.st.input.mouse.0, self.st.input.shift);
        if self.st.input.pressed {
            if resp.pressed {
                self.st.focus = Some(id);
                f.mouse_down(self.tx, r, style, mx, shift, self.st.input.press_count);
            } else if self.is_focused(id) {
                self.st.focus = None;
            }
        }
        let mut act = FieldAction::None;
        let focused = self.is_focused(id);
        if focused {
            if self.st.input.down {
                if f.mouse_drag(self.tx, r, style, mx) {
                    act = FieldAction::Changed;
                }
            } else if f.is_dragging() {
                f.mouse_up();
            }
            let keys = std::mem::take(&mut self.st.input.keys);
            for k in keys {
                if k.key == Key::Tab {
                    self.st.input.keys.push(k);
                    continue;
                }
                match f.key(&k) {
                    FieldAction::None => self.st.input.keys.push(k),
                    a => act = a,
                }
            }
            for e in std::mem::take(&mut self.st.input.ime) {
                if f.ime(&e) {
                    act = FieldAction::Changed;
                }
            }
            if act == FieldAction::Escape {
                self.st.focus = None;
            }
        }
        let focused = self.is_focused(id);
        f.draw(self.p, self.tx, r, style, focused);
        if focused {
            self.st.ime_want = Some(f.caret_rect());
        }
        act
    }

    /// Wheel-scrolled horizontal strip. `f` gets the content origin (view.x - offset, view.y).
    pub fn hscroll(&mut self, key: Id, view: Rect, s: &mut HScroll, content_w: f32, f: impl FnOnce(&mut Ui, Rect)) {
        s.content = content_w;
        s.view = view.w;
        let akey = key ^ 0x4853_4352;
        if !self.st.wheel_blocked && view.contains(self.st.input.mouse.0, self.st.input.mouse.1) {
            let dx = std::mem::take(&mut self.st.input.wheel.0);
            if dx != 0.0 {
                // the wheel is already smoothed by the kit: follow it exactly
                self.st.wheel_moved |= s.by(dx);
                s.offset = s.target;
                self.snap(akey, s.target);
            }
        }
        // press and drag: the strip follows the pointer 1:1; a short press stays a click
        if self.st.input.pressed && !self.st.wheel_blocked && s.max() > 0.0 && view.contains(self.st.input.mouse.0, self.st.input.mouse.1) {
            self.st.drag = Some((key, self.st.input.mouse.0, s.target, false));
        }
        if let Some((k, x0, t0, moved)) = self.st.drag.filter(|d| d.0 == key) {
            let dx = x0 - self.st.input.mouse.0;
            if !moved && self.st.input.down && dx.abs() > DRAG_THRESHOLD {
                // it is a drag now: the card under the pointer neither hovers nor gets the click
                self.st.drag = Some((k, x0, t0, true));
                self.st.press_id = None;
                self.st.hovered = None;
            }
            if self.st.drag.is_some_and(|d| d.3) && self.st.input.down {
                s.to(t0 + dx);
                s.offset = s.target;
                self.snap(akey, s.target);
                self.set_cursor(Cursor::Grab);
            }
        }
        s.to(s.target);
        let max = s.max();
        s.offset = self.animate(akey, s.target, Motion::SPATIAL_DEFAULT).clamp(0.0, max);
        self.p.push_clip(view);
        f(self, Rect::new(view.x - s.offset, view.y, content_w, view.h));
        self.p.pop_clip();
        // a focused item outside the strip scrolls it (the vertical area takes its turn next)
        if let Some(r) = self.st.reveal.filter(|r| r.y < view.bottom() && r.bottom() > view.y) {
            // compared with where the strip is going, not where it is drawn right now
            let margin = 32.0_f32.min(view.w / 4.0);
            let (left, right) = (r.x - view.x + s.offset, r.right() - view.x + s.offset);
            if left < s.target + margin {
                s.to(left - margin);
            } else if right > s.target + view.w - margin {
                s.to(right - view.w + margin);
            }
        }
    }

    /// The two 32x32 tonal round arrow buttons of a row (8 apart, 72 wide), right edge at
    /// `right`; scrolls `s` by `page`. Callers draw them only while the row can scroll.
    pub fn arrows(&mut self, key: u32, right: f32, y: f32, s: &mut HScroll, page: f32) {
        use crate::components::{IconButton, IconVariant};
        let l = Rect::new(right - 72.0, y, 32.0, 32.0);
        let r = Rect::new(right - 32.0, y, 32.0, 32.0);
        let at_start = s.target <= 0.5;
        let at_end = s.target >= s.max() - 0.5;
        let tonal = |id: Id, icon: Icon, mirror: bool| IconButton::new(id, icon).variant(IconVariant::Tonal).fit(32.0).mirror(mirror);
        if tonal(id("arrow-l", key), Icon::ChevronLeft, false).enabled(!at_start).show(self, l).clicked {
            s.by(-page);
        }
        if tonal(id("arrow-r", key), Icon::ChevronLeft, true).enabled(!at_end).show(self, r).clicked {
            s.by(page);
        }
    }

    /// Vertical scroll area: wheel, thumb drag, clip and scrollbar. `f(ui, origin_y)` draws the
    /// content from `origin_y` and returns its height.
    pub fn vscroll(&mut self, key: Id, view: Rect, s: &mut Scroll, f: impl FnOnce(&mut Ui, f32) -> f32) {
        self.vscroll_inset(key, view, 0.0, s, f);
    }

    /// `vscroll` whose scrollbar starts `top` px below the top of the view (under a rounded
    /// corner).
    pub fn vscroll_inset(&mut self, key: Id, view: Rect, top: f32, s: &mut Scroll, f: impl FnOnce(&mut Ui, f32) -> f32) {
        let (mx, my) = self.st.input.mouse;
        if !self.st.wheel_blocked && view.contains(mx, my) {
            let dy = std::mem::take(&mut self.st.input.wheel.1);
            self.st.wheel_moved |= s.by(dy);
        }
        let used = s.offset;
        self.p.push_clip(view);
        let h = f(self, view.y - used);
        self.p.pop_clip();
        s.set_metrics(h, view.h);
        if let Some(r) = self.st.reveal.filter(|r| r.x < view.right() && r.right() > view.x) {
            self.st.reveal = None;
            let margin = 16.0_f32.min(view.h / 4.0);
            if r.y < view.y + margin {
                s.by(r.y - view.y - margin);
            } else if r.bottom() > view.bottom() - margin {
                s.by(r.bottom() - view.bottom() + margin);
            }
        }
        if (s.offset - used).abs() > 0.01 {
            self.st.again = true;
        }
        if s.max() > 0.0 {
            let track = Scroll::track(view.split_top(top).1);
            let resp = self.interact(key, track);
            if resp.pressed {
                s.mouse_down(mx, my, track);
                self.st.again = true;
            }
            if s.is_dragging() {
                if self.st.input.down {
                    s.mouse_move(my, track);
                } else {
                    s.mouse_up();
                }
                self.st.again = true;
            }
            let c = self.pal.on_surface_variant.fade(if resp.hovered || s.is_dragging() { 0.6 } else { 0.35 });
            s.draw_scrollbar(self.p, track, c);
        }
    }

    /// Shows `label` under the widget after the pointer rested on it for 600 ms.
    pub fn tooltip(&mut self, r: &Response, label: &str) {
        if r.hovered {
            self.st.tip_req = Some((r.id, r.rect, label.to_string()));
        }
    }

    fn draw_tooltip(&mut self) {
        let Some((tid, anchor, label)) = self.st.tip_req.clone() else { return };
        if self.st.tip_shown != Some(tid) {
            return;
        }
        // plain tooltip: inverse surface, BodySmall, 8 x 4 padding, at least 40 x 24
        let ts = ty::BODY_SMALL.s;
        let w = (self.tx.measure(&label, &ts) + 16.0).max(40.0);
        let h = 24.0;
        let (ww, wh) = self.size;
        let mut y = anchor.bottom() + 4.0;
        if y + h > wh {
            y = anchor.y - h - 4.0;
        }
        let x = (anchor.x + (anchor.w - w) / 2.0).clamp(4.0, (ww - w - 4.0).max(4.0));
        let r = Rect::new(x, y, w, h);
        let pal = self.pal;
        let a = self.animate_from(0x544F_4F4C ^ tid, 0.0, 1.0, Motion::EFFECTS_FAST).clamp(0.0, 1.0);
        self.p.fill_rounded_rect(r, shape::EXTRA_SMALL, pal.inverse_surface.fade(a));
        self.text(r, &label, &ts, pal.inverse_on_surface.fade(a), Align::Center);
    }

    /// A popup under `anchor` (right edges aligned, flipped above when it does not fit) over a
    /// click-away scrim. Esc or a click outside dismisses.
    pub fn menu(&mut self, key: &str, anchor: Rect, width: f32, items: &[MenuItem]) -> MenuResult {
        self.menu_aligned(key, anchor, width, items, false)
    }

    /// `menu`, with the left edges aligned instead of the right ones when `left` is set.
    pub fn menu_aligned(&mut self, key: &str, anchor: Rect, width: f32, items: &[MenuItem], left: bool) -> MenuResult {
        self.menu_full(key, anchor, width, items, left, None)
    }

    /// `menu` with a header naming what it acts on: `title` and one line under it.
    pub fn menu_headed(&mut self, key: &str, anchor: Rect, width: f32, header: (&str, &str), items: &[MenuItem]) -> MenuResult {
        self.menu_full(key, anchor, width, items, false, Some(header))
    }

    fn menu_full(&mut self, key: &str, anchor: Rect, width: f32, items: &[MenuItem], left: bool, header: Option<(&str, &str)>) -> MenuResult {
        let pal = self.pal;
        let (ww, wh) = self.size;
        let scrim = self.interact(id(key, 0xFFFF), Rect::new(0.0, 0.0, ww, wh));
        self.trap_focus();
        // Up and Down walk the items
        let step = self.key(Key::Down, false, false) as i32 - self.key(Key::Up, false, false) as i32;
        if step != 0 && !items.is_empty() {
            let n = items.len() as i32;
            let at = (0..items.len()).position(|i| self.is_focused(id(key, i as u32)));
            let to = match at {
                Some(a) => (a as i32 + step).rem_euclid(n),
                None if step > 0 => 0,
                None => n - 1,
            };
            self.focus_by_key(id(key, to as u32));
        }
        // M3 Expressive segmented menu: groups of 48 px items 2 px apart, each group its own
        // `surface-container-high` container (8 px padding) 4 px under the previous one; the
        // menu's outer corners are 24, the corners between groups 8, an item's state layer is a
        // 16 px shape. An optional header (title and a line) opens the first group. It opens
        // with a spatial slide and an effects fade. When an item is chosen, every item keeps a
        // 32 px slot for its check.
        const PAD: f32 = 8.0;
        const GROUP_GAP: f32 = 4.0;
        const HEAD_H: f32 = 52.0;
        let n = items.len();
        let choice = items.iter().any(|it| it.selected);
        let groups = 1 + items.iter().skip(1).filter(|it| it.group).count();
        let head_h = if header.is_some() { HEAD_H } else { 0.0 };
        let h = n as f32 * 48.0 + (n - groups.min(n)) as f32 * 2.0 + groups as f32 * (2.0 * PAD) + (groups - 1) as f32 * GROUP_GAP + head_h;
        let mut y = anchor.bottom() + 4.0;
        let flip = y + h > wh;
        if flip {
            y = (anchor.y - h - 4.0).max(4.0);
        }
        let kid = id(key, 0xFFFD);
        let slide = self.animate_from(kid, if flip { 8.0 } else { -8.0 }, 0.0, Motion::SPATIAL_FAST);
        let a = self.animate_from(kid ^ 1, 0.0, 1.0, Motion::EFFECTS_FAST).clamp(0.0, 1.0);
        y += slide;
        let x = if left { anchor.x } else { anchor.right() - width }.clamp(8.0, (ww - width - 8.0).max(8.0));
        let panel = Rect::new(x, y, width, h);
        self.interact(id(key, 0xFFFE), panel);
        // the group containers, top to bottom, on the menu's own darker container (what shows
        // between groups, rather than whatever is under the menu)
        if groups > 1 {
            self.p.fill_rounded_rect(panel, shape::EXTRA_LARGE - 4.0, pal.surface_container_lowest.fade(a));
        }
        let mut gy = y;
        let mut start = 0;
        for g in 0..groups {
            let end = (start + 1..n).find(|&j| items[j].group).unwrap_or(n);
            let k = (end - start) as f32;
            let gh = k * 48.0 + (k - 1.0).max(0.0) * 2.0 + 2.0 * PAD + if g == 0 { head_h } else { 0.0 };
            let radii = shape::connected(g, groups, shape::EXTRA_LARGE - 4.0, shape::SMALL);
            self.p.fill_rounded_rect4(Rect::new(x, gy, width, gh), radii, pal.surface_container_high.fade(a));
            gy += gh + GROUP_GAP;
            start = end;
        }
        if let Some((title, line)) = header {
            let tw = width - 2.0 * PAD - 32.0;
            let b = self.tx.baseline_in(y + PAD + 8.0, 20.0, &ty::TITLE_SMALL.s);
            self.tx.draw_ellipsis(self.p, title, x + PAD + 16.0, b, tw, &ty::TITLE_SMALL.s, pal.on_surface.fade(a));
            let b = self.tx.baseline_in(y + PAD + 28.0, 16.0, &ty::BODY_SMALL.s);
            self.tx.draw_ellipsis(self.p, line, x + PAD + 16.0, b, tw, &ty::BODY_SMALL.s, pal.on_surface_variant.fade(a));
        }
        let ts = ty::BODY_LARGE.s;
        let mut out = MenuResult::Open;
        let mut ry = y + PAD + head_h;
        for (i, it) in items.iter().enumerate() {
            if i > 0 {
                ry += if it.group { 48.0 + 2.0 * PAD + GROUP_GAP } else { 50.0 };
            }
            let row = Rect::new(x + PAD, ry, width - 2.0 * PAD, 48.0);
            let resp = if it.enabled { self.control(id(key, i as u32), row) } else { Response::default() };
            if resp.hovered {
                self.set_cursor(Cursor::Pointer);
            }
            let ink = if it.selected {
                pal.on_secondary_container
            } else if it.primary {
                pal.primary
            } else {
                pal.on_surface
            };
            let radii = [shape::LARGE; 4];
            if it.selected {
                self.p.fill_rounded_rect(row, shape::LARGE, pal.secondary_container.fade(a));
            }
            if it.enabled {
                self.state_layer4(&resp, row, radii, ink);
                self.focus_ring_inset(resp.id, row, radii[0]);
            }
            let c = if it.enabled { ink } else { pal.on_surface.fade(state::DISABLED_CONTENT) };
            let c = c.fade(a);
            let mut tx = row.x + 16.0;
            if choice {
                if it.selected {
                    self.icon_sized(Rect::new(tx, row.y, 20.0, row.h), Icon::Check, 20.0, c, false);
                }
                tx += 32.0;
            }
            if let Some(ic) = it.icon {
                let ic_c = if it.enabled && !it.selected && !it.primary { pal.on_surface_variant.fade(a) } else { c };
                self.icon_sized(Rect::new(tx, row.y, 24.0, row.h), ic, 24.0, ic_c, false);
                tx += 36.0;
            }
            self.text(Rect::new(tx, row.y, row.right() - tx - 16.0, row.h), it.label, &ts, c, Align::Left);
            if resp.clicked {
                out = MenuResult::Chosen(i);
            }
        }
        if out == MenuResult::Open && (scrim.clicked || self.key(Key::Escape, false, false)) {
            out = MenuResult::Dismissed;
            self.request_redraw();
        }
        out
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn justified_grid_matches_the_spec() {
        let g = Grid::justified(32.0, 1280.0 - 64.0, 180.0, 340.0, 20.0, 28.0);
        assert_eq!((g.cols, g.gap), (6, 27.0));
        let g = Grid::justified(32.0, 900.0 - 64.0, 180.0, 340.0, 20.0, 28.0);
        assert_eq!((g.cols, g.gap), (4, 38.0));
        let g = Grid::justified(32.0, 100.0, 180.0, 340.0, 20.0, 28.0);
        assert_eq!((g.cols, g.gap), (1, 0.0));
        assert_eq!(g.cell(2, 10.0), Rect::new(32.0, 10.0 + 2.0 * 368.0, 180.0, 340.0));
        let g = Grid::justified(32.0, 1216.0, 180.0, 340.0, 20.0, 28.0);
        assert_eq!(g.cell(7, 0.0), Rect::new(32.0 + 207.0, 368.0, 180.0, 340.0));
        assert_eq!((g.rows(7), g.height(7), g.height(0)), (2, 708.0, 0.0));
    }

    fn pal() -> Palette {
        Palette::flat(Color::rgb(0x808080))
    }

    /// Runs one frame with a single button at (10, 10, 80, 32) and returns its response.
    fn frame(ui: &mut UiState, tx: &mut Text, buf: &mut [u32], extra: impl FnOnce(&mut Ui)) -> (Response, Effects) {
        let mut out = Response::default();
        let mut p = Painter::new(buf, 200, 100, 1.0);
        let fx = ui.frame((200.0, 100.0), 1.0, &mut p, tx, |ui| {
            out = Button::new(id("b", 0), "Go").show(ui, Rect::new(10.0, 10.0, 80.0, 32.0));
            extra(ui);
        });
        (out, fx)
    }

    fn ev(e: Event<()>, ui: &mut UiState) -> bool {
        ui.feed(&e, false)
    }

    #[test]
    fn a_click_is_seen_by_the_widget_pressed_and_released_on_it() {
        let (mut ui, mut tx, mut buf) = (UiState::new(pal()), Text::new(1.0), vec![0u32; 200 * 100]);
        frame(&mut ui, &mut tx, &mut buf, |_| {});
        // hover resolves from the previous frame's hit list, and asks for a redraw
        assert!(ev(Event::MouseMove { x: 20.0, y: 20.0 }, &mut ui));
        let (r, _) = frame(&mut ui, &mut tx, &mut buf, |_| {});
        assert!(r.hovered && !r.clicked);
        // nothing changes while the pointer moves inside the same widget
        assert!(!ev(Event::MouseMove { x: 22.0, y: 21.0 }, &mut ui));
        ev(Event::MouseDown { button: MouseButton::Left, x: 22.0, y: 21.0, count: 1 }, &mut ui);
        ev(Event::MouseUp { button: MouseButton::Left, x: 22.0, y: 21.0 }, &mut ui);
        ev(Event::Click { button: MouseButton::Left, x: 22.0, y: 21.0, count: 1 }, &mut ui);
        let (r, _) = frame(&mut ui, &mut tx, &mut buf, |_| {});
        assert!(r.clicked && r.pressed && !r.double_clicked);
        // consumed: the next frame sees no click
        let (r, _) = frame(&mut ui, &mut tx, &mut buf, |_| {});
        assert!(!r.clicked && r.hovered);
        // pressed on the button, released elsewhere: no click
        ev(Event::MouseDown { button: MouseButton::Left, x: 22.0, y: 21.0, count: 1 }, &mut ui);
        ev(Event::MouseMove { x: 150.0, y: 80.0 }, &mut ui);
        ev(Event::MouseUp { button: MouseButton::Left, x: 150.0, y: 80.0 }, &mut ui);
        let (r, _) = frame(&mut ui, &mut tx, &mut buf, |_| {});
        assert!(!r.clicked && !r.hovered);
    }

    #[test]
    fn hit_rect_is_the_visible_box_of_the_last_frame() {
        let (mut ui, mut tx, mut buf) = (UiState::new(pal()), Text::new(1.0), vec![0u32; 200 * 100]);
        frame(&mut ui, &mut tx, &mut buf, |ui| {
            ui.p.push_clip(Rect::new(0.0, 0.0, 200.0, 70.0));
            ui.interact(id("low", 1), Rect::new(20.0, 60.0, 40.0, 40.0));
            ui.p.pop_clip();
        });
        assert_eq!(ui.hit_rect(id("low", 1)), Some(Rect::new(20.0, 60.0, 40.0, 10.0)));
        assert_eq!(ui.hit_rect(id("low", 2)), None);
    }

    #[test]
    fn a_hovered_connected_row_raises_only_its_inner_corners() {
        let (mut ui, mut tx, mut buf) = (UiState::new(pal()), Text::new(1.0), vec![0u32; 200 * 100]);
        ui.reduce_motion = true;
        let mut got = [[0.0; 4]; 2];
        frame(&mut ui, &mut tx, &mut buf, |ui| got = [ui.connected_radii(1, 0, 3, false), ui.connected_radii(2, 1, 3, true)]);
        assert_eq!(got, [[16.0, 16.0, 4.0, 4.0], [12.0; 4]]);
    }

    #[test]
    fn later_widgets_are_on_top_and_clipped_ones_do_not_hit() {
        let (mut ui, mut tx, mut buf) = (UiState::new(pal()), Text::new(1.0), vec![0u32; 200 * 100]);
        let both = |ui: &mut Ui| {
            let over = ui.interact(id("over", 0), Rect::new(0.0, 0.0, 50.0, 50.0));
            ui.p.push_clip(Rect::new(0.0, 0.0, 200.0, 100.0));
            let hidden = ui.interact(id("hidden", 0), Rect::new(0.0, 200.0, 50.0, 50.0));
            ui.p.pop_clip();
            assert!(!hidden.hovered);
            let _ = over;
        };
        frame(&mut ui, &mut tx, &mut buf, both);
        ev(Event::MouseMove { x: 20.0, y: 20.0 }, &mut ui);
        frame(&mut ui, &mut tx, &mut buf, |ui| {
            // the button was registered first inside `frame`; `over` comes after and wins
            let over = ui.interact(id("over", 0), Rect::new(0.0, 0.0, 50.0, 50.0));
            assert!(over.hovered);
        });
    }

    #[test]
    fn animation_settles_and_stops_asking_for_frames() {
        let (mut ui, mut tx, mut buf) = (UiState::new(pal()), Text::new(1.0), vec![0u32; 200 * 100]);
        ui.set_dt(1.0 / 60.0);
        let mut run = |ui: &mut UiState, target: f32| {
            let mut v = 0.0;
            let mut p = Painter::new(&mut buf, 200, 100, 1.0);
            let fx = ui.frame((200.0, 100.0), 1.0, &mut p, &mut tx, |u| v = u.animate(7, target, Motion::EFFECTS_DEFAULT));
            (v, fx.redraw)
        };
        assert_eq!(run(&mut ui, 0.0), (0.0, false)); // first sight: starts at the target
        let (v, again) = run(&mut ui, 1.0);
        assert!(v > 0.0 && v < 1.0 && again);
        let mut last = (v, again);
        for _ in 0..120 {
            let next = run(&mut ui, 1.0);
            assert!(next.0 >= last.0 - 1e-6 && next.0 <= 1.0 + 1e-6, "effects springs do not overshoot");
            last = next;
        }
        assert_eq!(last, (1.0, false), "snapped and idle");
    }

    #[test]
    fn sheet_motion_tracks_elapsed_time_and_reverses_at_high_refresh() {
        let mut reference = None;
        for hz in [60, 120, 144, 240] {
            let mut ui = UiState::new(pal());
            ui.set_dt(1.0 / hz as f32);
            let mut tx = Text::new(1.0);
            let mut pixels = [0; 4];
            let mut step = |target| {
                let mut p = Painter::new(&mut pixels, 2, 2, 1.0);
                let mut x = 0.0;
                let fx = ui.frame((2.0, 2.0), 1.0, &mut p, &mut tx, |u| {
                    x = u.animate_from(7, 0.0, target, Motion::SPATIAL_DEFAULT);
                });
                (x, fx.redraw)
            };
            let mut x = 0.0;
            for _ in 0..hz / 12 {
                let (next, moving) = step(1.0);
                assert!(moving && next > x && next < 1.0);
                x = next;
            }
            // Same point 83 ms into the slide, independent of the number of frames.
            assert!((x - *reference.get_or_insert(x)).abs() < 0.002);
            let (reversed, moving) = step(0.0);
            assert!(moving && (reversed - x).abs() < 0.15);
            for _ in 0..hz / 2 {
                step(0.0);
            }
            assert_eq!(step(0.0), (0.0, false));
        }
    }

    #[test]
    fn reduce_motion_jumps_to_the_target() {
        let (mut ui, mut tx, mut buf) = (UiState::new(pal()), Text::new(1.0), vec![0u32; 200 * 100]);
        ui.set_dt(1.0 / 60.0);
        ui.reduce_motion = true;
        let mut run = |ui: &mut UiState, from: f32, target: f32| {
            let mut v = 0.0;
            let mut p = Painter::new(&mut buf, 200, 100, 1.0);
            let fx = ui.frame((200.0, 100.0), 1.0, &mut p, &mut tx, |u| v = u.animate_from(9, from, target, Motion::SPATIAL_DEFAULT));
            (v, fx.redraw)
        };
        assert_eq!(run(&mut ui, 0.0, 1.0), (1.0, false), "a new animation starts at its target");
        assert_eq!(run(&mut ui, 0.0, 5.0), (5.0, false), "and a change lands at once, with no frames asked for");
    }

    #[test]
    fn a_modal_keeps_the_keys_from_what_is_behind_it() {
        let (mut ui, mut tx, mut buf) = (UiState::new(pal()), Text::new(1.0), vec![0u32; 200 * 100]);
        let press = |key: Key, ui: &mut UiState| {
            ev(Event::KeyDown(KeyEvent { key, text: None, mods: Default::default(), repeat: false }), ui);
        };
        let menu = |ui: &mut Ui| ui.menu("m", Rect::new(0.0, 0.0, 20.0, 10.0), 150.0, &[MenuItem::new("One"), MenuItem::new("Two")]);
        ui.focus = Some(id("b", 0));
        press(Key::Enter, &mut ui);
        assert!(frame(&mut ui, &mut tx, &mut buf, |_| {}).0.clicked, "no modal: the focused button has the key");
        frame(&mut ui, &mut tx, &mut buf, |ui| drop(menu(ui)));
        press(Key::Enter, &mut ui);
        assert!(!frame(&mut ui, &mut tx, &mut buf, |ui| drop(menu(ui))).0.clicked);
        // the menu itself still has them
        press(Key::Down, &mut ui);
        frame(&mut ui, &mut tx, &mut buf, |ui| drop(menu(ui)));
        press(Key::Enter, &mut ui);
        frame(&mut ui, &mut tx, &mut buf, |ui| assert!(matches!(menu(ui), MenuResult::Chosen(0))));
        // a key pressed as the menu goes is not lost: the frame after has it
        ui.focus = Some(id("b", 0));
        press(Key::Enter, &mut ui);
        let (r, fx) = frame(&mut ui, &mut tx, &mut buf, |_| {});
        assert!(!r.clicked && fx.redraw);
        assert!(frame(&mut ui, &mut tx, &mut buf, |_| {}).0.clicked);
    }

    #[test]
    fn splits_flows_and_ids() {
        let r = Rect::new(10.0, 20.0, 100.0, 50.0);
        let (a, b) = r.split_top(10.0);
        assert_eq!((a.h, b.y, b.h), (10.0, 30.0, 40.0));
        assert_eq!(r.centered(20.0, 10.0), Rect::new(50.0, 40.0, 20.0, 10.0));
        let mut f = Flow::row(0.0, 5.0, 4.0);
        let (x, y) = (f.next(10.0, 8.0), f.next(6.0, 8.0));
        assert_eq!((x.x, y.x, y.y), (0.0, 14.0, 5.0));
        let mut c = Flow::column(1.0, 0.0, 2.0);
        c.skip(3.0);
        assert_eq!(c.next(5.0, 5.0).y, 3.0);
        assert_eq!(c.next(5.0, 5.0).y, 10.0);
        assert_ne!(id("card", 1), id("card", 2));
    }
}
