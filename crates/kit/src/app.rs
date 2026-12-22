//! Window, event loop and input: winit + softbuffer, redraw only on request.

use std::cmp::Reverse;
use std::collections::BinaryHeap;
use std::io::Write;
use std::num::NonZeroU32;
use std::rc::Rc;
use std::sync::mpsc::{Sender, channel};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use softbuffer::{Context, Surface};
use winit::application::ApplicationHandler;
use winit::dpi::{LogicalSize, PhysicalPosition};
use winit::event::{ElementState, Ime, MouseButton as WButton, MouseScrollDelta, WindowEvent};
use winit::event_loop::{ActiveEventLoop, ControlFlow, EventLoop, EventLoopProxy};
use winit::keyboard::{Key as WKey, NamedKey};
use winit::platform::modifier_supplement::KeyEventExtModifierSupplement;
use winit::window::{CursorIcon, ResizeDirection, Window, WindowId};

use crate::paint::{Painter, Rect};
use crate::text::Text;

static START: OnceLock<Instant> = OnceLock::new();
/// Virtual time added to the real clock by script mode (`wait`), in nanoseconds.
static VIRTUAL_NS: std::sync::atomic::AtomicU64 = std::sync::atomic::AtomicU64::new(0);

/// "Now" for timers, toasts and animations: the real clock plus whatever a `TANA_SCRIPT` run has
/// skipped with `wait`. Identical to `Instant::now()` outside script mode.
pub fn clock() -> Instant {
    Instant::now() + Duration::from_nanos(VIRTUAL_NS.load(std::sync::atomic::Ordering::Relaxed))
}

/// Wall-clock time in Unix seconds, for texts such as "5 min ago". Follows [`clock`]: a
/// `TANA_SCRIPT` run's `wait` moves it forward too.
pub fn wall_clock() -> i64 {
    let virt = Duration::from_nanos(VIRTUAL_NS.load(std::sync::atomic::Ordering::Relaxed));
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| (d + virt).as_secs() as i64).unwrap_or(0)
}

/// Records the "ms since main" origin for TANA_TRACE_STARTUP (called by `run` if you haven't).
pub fn mark_start() {
    START.get_or_init(|| {
        if std::env::var_os("TANA_TRACE_STARTUP").is_some_and(|v| v == "1") {
            let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
            eprintln!("[startup] START_NS={ns}");
        }
        Instant::now()
    });
}

fn trace(what: &str) {
    if std::env::var_os("TANA_TRACE_STARTUP").is_some_and(|v| v == "1") {
        let t = START.get().map(|s| s.elapsed().as_secs_f64() * 1000.0).unwrap_or(0.0);
        eprintln!("[startup] {t:7.2} ms  {what}");
    }
}

/// `TANA_TRACE_FRAMES=1`: print one line per painted frame to stderr. One relaxed load when off.
pub(crate) fn trace_frames() -> bool {
    static ON: OnceLock<bool> = OnceLock::new();
    *ON.get_or_init(|| std::env::var_os("TANA_TRACE_FRAMES").is_some_and(|v| v == "1"))
}

/// One `[frames]` line: `acquire` is softbuffer's `buffer_mut` (it waits for the compositor to
/// release a buffer), `paint` our software render, `present` the swap.
pub(crate) fn trace_frame(frames: u64, acquire: Duration, paint: Duration, present: Duration, faults: u64, (w, h): (usize, usize)) {
    eprintln!(
        "[frames] {frames:6} acquire={:6.2} ms paint={:7.2} ms present={:7.2} ms faults={faults} {w}x{h}",
        acquire.as_secs_f64() * 1000.0,
        paint.as_secs_f64() * 1000.0,
        present.as_secs_f64() * 1000.0
    );
}

mod script;

// ---- public types --------------------------------------------------------------------------

#[derive(Clone, Debug)]
pub struct WindowOpts {
    pub title: String,
    /// Wayland app id / X11 class.
    pub app_id: String,
    /// Initial inner size, logical px.
    pub size: (f64, f64),
    pub min_size: (f64, f64),
    /// OS decorations. Off by default: the app draws its own title bar.
    pub decorations: bool,
    /// Width of the invisible resize border (logical px) when there are no decorations.
    pub resize_border: f32,
    /// Window icon for X11 as square RGBA pixels and the side length. Wayland takes the icon
    /// from the desktop entry that matches `app_id`; Windows loads icon resource 1 of the
    /// executable.
    pub icon_rgba: Option<(&'static [u8], u32)>,
}

impl Default for WindowOpts {
    fn default() -> Self {
        WindowOpts {
            title: "tana".into(),
            app_id: "tana".into(),
            size: (1280.0, 800.0),
            min_size: (640.0, 400.0),
            decorations: false,
            resize_border: 6.0,
            icon_rgba: None,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MouseButton {
    Left,
    Right,
    Middle,
    /// The "back" side button of a mouse.
    Back,
    Other,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Mods {
    pub shift: bool,
    pub ctrl: bool,
    pub alt: bool,
    pub logo: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    /// Lower-case character, ignoring modifiers (space is `Char(' ')`).
    Char(char),
    Enter,
    Escape,
    Backspace,
    Delete,
    Tab,
    Left,
    Right,
    Up,
    Down,
    Home,
    End,
    PageUp,
    PageDown,
    /// The context menu key.
    Menu,
    F(u8),
    Other,
}

#[derive(Clone, Debug)]
pub struct KeyEvent {
    pub key: Key,
    /// Text this key press produces (with modifiers applied), if any.
    pub text: Option<String>,
    pub mods: Mods,
    pub repeat: bool,
}

#[derive(Clone, Debug)]
pub enum ImeEvent {
    Enabled,
    /// Composition text and the cursor range (byte offsets) inside it.
    Preedit(String, Option<(usize, usize)>),
    Commit(String),
    Disabled,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum Cursor {
    #[default]
    Default,
    Pointer,
    Text,
    Grab,
    NotAllowed,
}

pub enum Event<M> {
    /// Logical size changed.
    Resized { w: f32, h: f32 },
    ScaleChanged(f32),
    KeyDown(KeyEvent),
    KeyUp(KeyEvent),
    Ime(ImeEvent),
    MouseMove { x: f32, y: f32 },
    MouseLeave,
    MouseDown { button: MouseButton, x: f32, y: f32, count: u32 },
    MouseUp { button: MouseButton, x: f32, y: f32 },
    /// Press and release within a few px; `count` is 2 for a double click.
    Click { button: MouseButton, x: f32, y: f32, count: u32 },
    /// Smoothed scroll step in logical px; positive `dy` scrolls down (content moves up).
    Scroll { dx: f32, dy: f32 },
    Focus(bool),
    Timer(u64),
    /// From `Proxy::send`.
    User(M),
    /// From `Proxy::wake` (e.g. an `ImageCache` result is ready).
    Wake,
    CloseRequested,
}

pub trait App: 'static {
    type Msg: Send + 'static;
    /// Called once after the window exists, before the first frame.
    fn init(&mut self, _cx: &mut Cx<Self::Msg>) {}
    fn event(&mut self, cx: &mut Cx<Self::Msg>, ev: Event<Self::Msg>);
    /// Paint the whole window. Called only after `cx.request_redraw()` (or a resize/scale change).
    fn paint(&mut self, cx: &mut Cx<Self::Msg>, p: &mut Painter);
    /// `TANA_SCRIPT` runs call this once before `init`: fix animation time steps etc.
    fn script_mode(&mut self) {}
    /// Script `expect <key> <text>`: a short description of some app state, `None` if unknown.
    fn script_query(&mut self, _key: &str) -> Option<String> {
        None
    }
    /// Script `tap`: the visible box of the widget `id` in the last frame.
    fn script_hit(&mut self, _id: u32) -> Option<crate::paint::Rect> {
        None
    }
}

// ---- proxy and timers ----------------------------------------------------------------------

enum UserEvent<M> {
    Msg(M),
    Timer(u64),
    Wake,
}

enum ProxyInner<M: Send + 'static> {
    Loop(Arc<Mutex<EventLoopProxy<UserEvent<M>>>>),
    /// Headless mode: events wait here until the render loop drains them.
    Queue(Arc<Mutex<Vec<UserEvent<M>>>>),
}

/// Wakes the UI from any thread.
pub struct Proxy<M: Send + 'static> {
    inner: ProxyInner<M>,
}

impl<M: Send + 'static> Clone for Proxy<M> {
    fn clone(&self) -> Self {
        Proxy {
            inner: match &self.inner {
                ProxyInner::Loop(l) => ProxyInner::Loop(l.clone()),
                ProxyInner::Queue(q) => ProxyInner::Queue(q.clone()),
            },
        }
    }
}

impl<M: Send + 'static> Proxy<M> {
    fn raw(&self, e: UserEvent<M>) {
        match &self.inner {
            ProxyInner::Loop(l) => {
                let _ = l.lock().unwrap().send_event(e);
            }
            ProxyInner::Queue(q) => q.lock().unwrap().push(e),
        }
    }
    /// Delivers `Event::User(m)` to the app.
    pub fn send(&self, m: M) {
        self.raw(UserEvent::Msg(m));
    }
    /// Delivers `Event::Wake`.
    pub fn wake(&self) {
        self.raw(UserEvent::Wake);
    }
    pub fn waker(&self) -> Arc<dyn Fn() + Send + Sync> {
        let p = self.clone();
        Arc::new(move || p.wake())
    }
}

fn spawn_timer_thread<M: Send + 'static>(proxy: Proxy<M>) -> Option<Sender<(Instant, u64)>> {
    let (tx, rx) = channel::<(Instant, u64)>();
    std::thread::Builder::new()
        .name("kit-timer".into())
        .stack_size(128 * 1024)
        .spawn(move || {
            let mut heap: BinaryHeap<Reverse<(Instant, u64)>> = BinaryHeap::new();
            loop {
                let now = Instant::now();
                while let Some(Reverse((t, tok))) = heap.peek().copied() {
                    if t > now {
                        break;
                    }
                    heap.pop();
                    proxy.raw(UserEvent::Timer(tok));
                }
                let got = match heap.peek() {
                    Some(Reverse((t, _))) => match rx.recv_timeout(t.saturating_duration_since(Instant::now())) {
                        Ok(v) => Some(v),
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) => None,
                        Err(_) => return,
                    },
                    None => match rx.recv() {
                        Ok(v) => Some(v),
                        Err(_) => return,
                    },
                };
                if let Some(v) = got {
                    heap.push(Reverse(v));
                }
            }
        })
        .ok()?;
    Some(tx)
}

// ---- context -------------------------------------------------------------------------------

/// Handle passed to every callback: window control, redraw requests, timers, text engine.
pub struct Cx<M: Send + 'static> {
    /// `None` in headless (screenshot) mode.
    window: Option<Rc<Window>>,
    proxy: Proxy<M>,
    pub text: Text,
    scale: f32,
    size: (f32, f32),
    redraw: bool,
    pub(crate) stop_wheel: bool,
    cursor: Cursor,
    mods: Mods,
    mouse: (f32, f32),
    exit: bool,
    timer: Option<Sender<(Instant, u64)>>,
    /// Script mode: timers wait here for the virtual clock instead of a timer thread.
    script: bool,
    vtimers: Vec<(Instant, u64)>,
    /// Script mode: coarse clock ticks (see [`Cx::after_tick`]).
    vticks: Vec<(Instant, u64)>,
    engine_on: bool,
}

impl<M: Send + 'static> Cx<M> {
    /// Script mode: the script said `engine on`, so the app may start its engine thread even
    /// though there is no window.
    pub fn engine_on(&self) -> bool {
        self.engine_on
    }
    /// True while a `TANA_SCRIPT` run drives the app (no window, virtual clock).
    pub fn scripted(&self) -> bool {
        self.script
    }
    pub fn proxy(&self) -> Proxy<M> {
        self.proxy.clone()
    }
    pub fn scale(&self) -> f32 {
        self.scale
    }
    /// Logical window size.
    pub fn size(&self) -> (f32, f32) {
        self.size
    }
    pub fn mods(&self) -> Mods {
        self.mods
    }
    /// Last known mouse position (logical px).
    pub fn mouse(&self) -> (f32, f32) {
        self.mouse
    }
    pub fn request_redraw(&mut self) {
        self.redraw = true;
    }
    /// Delivers `Event::Timer(token)` after `d`.
    pub fn after(&mut self, d: Duration, token: u64) {
        if self.script {
            self.vtimers.push((clock() + d, token));
            return;
        }
        if self.timer.is_none() {
            self.timer = spawn_timer_thread(self.proxy.clone());
        }
        if let Some(t) = &self.timer {
            let _ = t.send((Instant::now() + d, token));
        }
    }
    /// Like [`Cx::after`], for a slow clock tick that refreshes a text such as "5 min ago". The
    /// runner treats it the same; scripted runs do not count it as pending work when they wait
    /// for the app to go idle, since it fires a minute or more apart.
    pub fn after_tick(&mut self, d: Duration, token: u64) {
        if self.script {
            self.vticks.push((clock() + d, token));
            return;
        }
        self.after(d, token);
    }
    /// Cursor shown while the pointer is over the client area (re-set it on every MouseMove).
    pub fn set_cursor(&mut self, c: Cursor) {
        self.cursor = c;
    }
    /// True in headless screenshot mode (no window, no engine should be started).
    pub fn headless(&self) -> bool {
        self.window.is_none()
    }
    /// The window; only the runner (which always has one) calls this.
    fn win(&self) -> &Window {
        self.window.as_deref().expect("window")
    }
    pub fn drag_window(&self) {
        if let Some(w) = &self.window {
            let _ = w.drag_window();
        }
    }
    pub fn minimize(&self) {
        if let Some(w) = &self.window {
            w.set_minimized(true);
        }
    }
    pub fn is_maximized(&self) -> bool {
        self.window.as_ref().is_some_and(|w| w.is_maximized())
    }
    pub fn toggle_maximize(&self) {
        if let Some(w) = &self.window {
            w.set_maximized(!w.is_maximized());
        }
    }
    pub fn set_title(&self, t: &str) {
        if let Some(w) = &self.window {
            w.set_title(t);
        }
    }
    pub fn exit(&mut self) {
        self.exit = true;
    }
    /// Enable IME (call while a text field has focus).
    pub fn set_ime_allowed(&self, on: bool) {
        if let Some(w) = &self.window {
            w.set_ime_allowed(on);
        }
    }
    /// Where the IME candidate window should appear (logical px).
    pub fn set_ime_area(&self, r: Rect) {
        use winit::dpi::{LogicalPosition, LogicalSize};
        if let Some(w) = &self.window {
            w.set_ime_cursor_area(LogicalPosition::new(r.x as f64, r.y as f64), LogicalSize::new(r.w as f64, r.h as f64));
        }
    }
}

// ---- runner --------------------------------------------------------------------------------

const LINE_PX: f32 = 64.0;
const SCROLL_TAU: f32 = 0.040;

#[derive(Default)]
struct Wheel {
    dx: f32,
    dy: f32,
    last: Option<Instant>,
    active: bool,
}

impl Wheel {
    fn finish_frame(&mut self, cx: &mut Cx<impl Send + 'static>) {
        if std::mem::take(&mut cx.stop_wheel) {
            *self = Self::default();
        }
    }

    /// Advances the smooth scroll by one frame: the step to deliver as `Event::Scroll`.
    fn step(&mut self) -> Option<(f32, f32)> {
        if !self.active {
            return None;
        }
        let now = clock();
        let dt = self.last.map(|l| now.saturating_duration_since(l).as_secs_f32()).unwrap_or(0.016).clamp(0.001, 0.05);
        let f = 1.0 - (-dt / SCROLL_TAU).exp();
        let (mut sx, mut sy) = (self.dx * f, self.dy * f);
        if (self.dx - sx).abs() < 0.5 && (self.dy - sy).abs() < 0.5 {
            sx = self.dx;
            sy = self.dy;
            self.active = false;
            self.last = None;
        } else {
            self.last = Some(now);
        }
        self.dx -= sx;
        self.dy -= sy;
        Some((sx, sy))
    }
}

struct State<M: Send + 'static> {
    cx: Cx<M>,
    surface: Surface<Rc<Window>, Rc<Window>>,
    _ctx: Context<Rc<Window>>,
    wheel: Wheel,
    press: Option<(f32, f32)>,
    last_click: Option<(Instant, f32, f32, u32)>,
    edge: Option<ResizeDirection>,
    applied_cursor: Option<CursorIcon>,
    painted: (u32, u32),
    first_done: bool,
    /// Frames painted (the `TANA_TRACE_FRAMES` counter).
    frames: u64,
    /// Wayland, where the frame buffers are shared memory in a pool the next power of two in size.
    wayland: bool,
    /// Address and byte length of the last frame's buffer (see `huge_extent`). Both this and
    /// `other_buf` are forgotten when the size changes, as the buffers may then be mapped anew.
    prev_buf: Option<(usize, usize)>,
    /// The other buffer's address and length.
    other_buf: Option<(usize, usize)>,
    last_frame: Instant,
    /// An input event arrived: from now on frames keep their buffers (see `TOK_RELEASE`).
    interacted: bool,
    /// A `TOK_RELEASE` timer is in flight.
    release_pending: bool,
    /// The shm pages were dropped since the last frame.
    released: bool,
    /// Frames still to paint into a buffer whose pages were released (see `populate_pages`).
    cold: u8,
    /// Free the hidden buffer's memory when idle (see `PUNCH_REFILL_MAX`).
    punch: bool,
    /// Address of the buffer whose memory was freed and not yet filled again, or 0.
    punched: usize,
    /// Shortest time between the starts of two frames. See `frame_gap`.
    frame_gap: Duration,
    /// The monitor `frame_gap` was read from, `None` until the window system has said which one
    /// shows the window.
    monitor: Option<winit::monitor::MonitorHandle>,
    /// When the last frame started painting.
    frame_began: Instant,
    /// A redraw held back until this time by `frame_gap`.
    redraw_at: Option<Instant>,
    /// Set while a frame is put off until queued input is delivered (see `YIELD_AFTER`): how long
    /// the wait for its buffer took.
    waited: Option<Duration>,
}

/// The shortest time between two frames on `monitor` (60 Hz when its refresh rate is unknown).
/// Presenting does not wait everywhere: not on Windows, not on X11, nor on compositors that release
/// a buffer as soon as it is committed, and there an animation would repaint as fast as the CPU
/// allows (about 1000 frames a second at 1280x800). So frames are spaced one refresh apart. On
/// Wayland the gap is 3/4 of that, so that a compositor which does pace with its buffer releases
/// still picks the exact moment and no refresh is missed.
#[cfg(any(windows, target_os = "linux"))]
fn frame_gap(monitor: Option<&winit::monitor::MonitorHandle>, wayland: bool) -> Duration {
    let mhz = monitor.and_then(|m| m.refresh_rate_millihertz()).filter(|&m| m >= 24_000).unwrap_or(60_000);
    let refresh = Duration::from_nanos(1_000_000_000_000 / mhz as u64);
    if wayland { refresh * 3 / 4 } else { refresh }
}
#[cfg(not(any(windows, target_os = "linux")))]
fn frame_gap(_: Option<&winit::monitor::MonitorHandle>, _: bool) -> Duration {
    Duration::ZERO
}

/// Reads `frame_gap` again if the window is on another monitor than last time.
fn follow_monitor<M: Send + 'static>(st: &mut State<M>) {
    let monitor = st.cx.win().current_monitor();
    if monitor != st.monitor {
        st.frame_gap = frame_gap(monitor.as_ref(), st.wayland);
        st.monitor = monitor;
    }
}

/// Asks for the next frame now, or holds it back until one `frame_gap` after the last frame
/// began (`about_to_wait` wakes the loop then).
fn want_frame<M: Send + 'static>(st: &mut State<M>) {
    let due = st.frame_began + st.frame_gap;
    if Instant::now() >= due {
        st.redraw_at = None;
        st.cx.win().request_redraw();
    } else {
        st.redraw_at = Some(due);
    }
}

/// Filling a freed buffer again delays the first frame after idle. It takes about 0.1 ms with
/// huge pages and 1 ms without at 1080p on a fast machine, but several on a slow one: after one
/// refill longer than this, the run only drops the buffer's page-table entries instead.
const PUNCH_REFILL_MAX: Duration = Duration::from_micros(1500);

/// A wait for a free buffer longer than this may have queued input events the frame should show.
const YIELD_AFTER: Duration = Duration::from_millis(1);

/// Internal timer token (apps use small ones): drop the shm pages after this long without a frame.
const TOK_RELEASE: u64 = u64::MAX;
const RELEASE_AFTER: Duration = Duration::from_millis(1500);
/// Largest buffer (bytes) whose pages are released when idle: 1920x1080 is 8.3 MB.
const RELEASE_MAX_BUF: usize = 9 << 20;

#[cfg(target_os = "linux")]
fn release_pages((ptr, len): (usize, usize)) {
    const PAGE: usize = 4096;
    let start = (ptr + PAGE - 1) & !(PAGE - 1);
    let end = (ptr + len) & !(PAGE - 1);
    if end > start {
        unsafe {
            libc::madvise(start as *mut libc::c_void, end - start, libc::MADV_DONTNEED);
        }
    }
}
/// Windows: the frame's DIB pages are dead once presented. `DiscardVirtualMemory` drops their
/// contents (nothing is written to the page file) and `VirtualUnlock` on pages that were never
/// locked takes them out of the working set; the next frame touches them back in as demand-zero
/// faults.
#[cfg(windows)]
fn release_pages((ptr, len): (usize, usize)) {
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn DiscardVirtualMemory(address: *mut std::ffi::c_void, size: usize) -> u32;
        fn VirtualUnlock(address: *mut std::ffi::c_void, size: usize) -> i32;
    }
    const PAGE: usize = 4096;
    let start = (ptr + PAGE - 1) & !(PAGE - 1);
    let end = (ptr + len) & !(PAGE - 1);
    if end > start {
        // SAFETY: the range lies inside softbuffer's DIB, which stays mapped; its contents are
        // never read again before the next frame repaints every pixel.
        unsafe {
            DiscardVirtualMemory(start as *mut std::ffi::c_void, end - start);
            VirtualUnlock(start as *mut std::ffi::c_void, end - start);
        }
    }
}
#[cfg(not(any(target_os = "linux", windows)))]
fn release_pages(_: (usize, usize)) {}

/// Frees the memory behind a shared buffer whose contents are dead, not only our view of it
/// (`MADV_REMOVE` punches a hole in the file it maps), so it stops counting against the system.
/// Where the buffer is not shared memory the call fails and `release_pages` does what it can.
#[cfg(target_os = "linux")]
fn free_pages(buf: (usize, usize)) {
    const PAGE: usize = 4096;
    let start = (buf.0 + PAGE - 1) & !(PAGE - 1);
    let end = (buf.0 + buf.1) & !(PAGE - 1);
    // SAFETY: the range lies inside a frame buffer that is mapped, and whose contents are never
    // read again before the next frame into it repaints every pixel.
    if end > start && unsafe { libc::madvise(start as *mut libc::c_void, end - start, libc::MADV_REMOVE) } != 0 {
        release_pages(buf);
    }
}
#[cfg(not(target_os = "linux"))]
fn free_pages(buf: (usize, usize)) {
    release_pages(buf);
}

/// Asks for huge pages behind `len` bytes at the start of a frame buffer: refilling a freed
/// 1080p buffer then takes 0.14 ms instead of 0.94 ms. It works for shared memory where
/// `/sys/kernel/mm/transparent_hugepage/shmem_enabled` allows it, and does nothing elsewhere.
#[cfg(target_os = "linux")]
fn advise_huge(ptr: usize, len: usize) {
    if len > 0 {
        // SAFETY: advice only, on a range inside the buffer's mapping (see `huge_extent`).
        unsafe { libc::madvise(ptr as *mut libc::c_void, len, libc::MADV_HUGEPAGE) };
    }
}
#[cfg(not(target_os = "linux"))]
fn advise_huge(_: usize, _: usize) {}

/// How much of a buffer of `len` bytes goes into 2 MB pages. The last one is included when that
/// wastes at most 256 KB and the mapping is `pooled`: softbuffer's Wayland pools are the next
/// power of two of the frame size, so the range is still inside the mapping. Otherwise the length
/// is rounded down.
#[cfg(target_os = "linux")]
fn huge_extent(len: usize, pooled: bool) -> usize {
    const HUGE: usize = 2 << 20;
    let up = len.next_multiple_of(HUGE);
    if pooled && up - len <= 256 << 10 && up <= len.next_power_of_two() { up } else { len / HUGE * HUGE }
}
#[cfg(not(target_os = "linux"))]
fn huge_extent(_: usize, _: bool) -> usize {
    0
}

/// Maps back the pages `release_pages` dropped, in one call: `MADV_POPULATE_WRITE` (Linux 5.14)
/// skips the trap of every first-touch fault, which made the first frame after a release 13 to
/// 15 ms at 1080p and 1440p. Where the kernel lacks it the call fails and the faults happen as
/// before. Returns whether the pages are in.
#[cfg(target_os = "linux")]
fn populate_pages(buf: &mut [u32]) -> bool {
    const PAGE: usize = 4096;
    const MADV_POPULATE_WRITE: libc::c_int = 23;
    let (ptr, len) = (buf.as_mut_ptr() as usize, buf.len() * 4);
    let start = (ptr + PAGE - 1) & !(PAGE - 1);
    let end = (ptr + len) & !(PAGE - 1);
    // SAFETY: the range lies inside `buf`, which is mapped and writable.
    end <= start || unsafe { libc::madvise(start as *mut libc::c_void, end - start, MADV_POPULATE_WRITE) } == 0
}
#[cfg(not(target_os = "linux"))]
fn populate_pages(_: &mut [u32]) -> bool {
    false
}

/// Drops the mapped pages of the executable and its libraries: the code, and the read-only data in
/// front of it (ELF headers and constants). Neither is ever written, so both come back from the
/// page cache when next used. The read-only mapping after the code is left alone: it can hold
/// relocated addresses, which exist nowhere else.
#[cfg(target_os = "linux")]
fn release_code() {
    let Ok(maps) = std::fs::read_to_string("/proc/self/maps") else { return };
    let drop_pages = |a: usize, b: usize| {
        // SAFETY: a file mapping of this process that was never written to.
        unsafe { libc::madvise(a as *mut libc::c_void, b - a, libc::MADV_DONTNEED) };
    };
    // The read-only mapping of a file on the line before: start, end and path.
    let mut before: Option<(usize, usize, &str)> = None;
    for line in maps.lines() {
        let mut f = line.split_ascii_whitespace();
        let (Some(range), Some(perms)) = (f.next(), f.next()) else { continue };
        let previous = before.take();
        let Some(path) = f.nth(3).filter(|p| p.starts_with('/')) else { continue };
        let Some((a, b)) = range.split_once('-') else { continue };
        let (Ok(a), Ok(b)) = (usize::from_str_radix(a, 16), usize::from_str_radix(b, 16)) else { continue };
        match perms {
            "r--p" => before = Some((a, b, path)),
            "r-xp" => {
                if let Some((start, end, of)) = previous
                    && end == a
                    && of == path
                {
                    drop_pages(start, end);
                }
                drop_pages(a, b);
            }
            _ => {}
        }
    }
}
#[cfg(not(target_os = "linux"))]
fn release_code() {}

/// Minor page faults of this thread so far (Linux; 0 elsewhere): `TANA_TRACE_FRAMES` prints the
/// delta per frame, which is what the idle page-release tricks cost.
fn minflt() -> u64 {
    #[cfg(target_os = "linux")]
    {
        let mut ru: libc::rusage = unsafe { std::mem::zeroed() };
        // SAFETY: `ru` is a valid out pointer for the call.
        unsafe { libc::getrusage(libc::RUSAGE_THREAD, &mut ru) };
        ru.ru_minflt as u64
    }
    #[cfg(not(target_os = "linux"))]
    0
}

struct Runner<A: App> {
    app: A,
    opts: WindowOpts,
    proxy: Proxy<A::Msg>,
    st: Option<State<A::Msg>>,
}

fn cursor_icon(c: Cursor) -> CursorIcon {
    match c {
        Cursor::Default => CursorIcon::Default,
        Cursor::Pointer => CursorIcon::Pointer,
        Cursor::Text => CursorIcon::Text,
        Cursor::Grab => CursorIcon::Grabbing,
        Cursor::NotAllowed => CursorIcon::NotAllowed,
    }
}

fn edge_cursor(d: ResizeDirection) -> CursorIcon {
    match d {
        ResizeDirection::North | ResizeDirection::South => CursorIcon::NsResize,
        ResizeDirection::East | ResizeDirection::West => CursorIcon::EwResize,
        ResizeDirection::NorthWest | ResizeDirection::SouthEast => CursorIcon::NwseResize,
        ResizeDirection::NorthEast | ResizeDirection::SouthWest => CursorIcon::NeswResize,
    }
}

fn edge_at(x: f32, y: f32, w: f32, h: f32, b: f32) -> Option<ResizeDirection> {
    let (l, r, t, bt) = (x < b, x >= w - b, y < b, y >= h - b);
    Some(match (l, r, t, bt) {
        (true, _, true, _) => ResizeDirection::NorthWest,
        (_, true, true, _) => ResizeDirection::NorthEast,
        (true, _, _, true) => ResizeDirection::SouthWest,
        (_, true, _, true) => ResizeDirection::SouthEast,
        (true, ..) => ResizeDirection::West,
        (_, true, ..) => ResizeDirection::East,
        (_, _, true, _) => ResizeDirection::North,
        (_, _, _, true) => ResizeDirection::South,
        _ => return None,
    })
}

fn map_button(b: WButton) -> MouseButton {
    match b {
        WButton::Left => MouseButton::Left,
        WButton::Right => MouseButton::Right,
        WButton::Middle => MouseButton::Middle,
        WButton::Back => MouseButton::Back,
        _ => MouseButton::Other,
    }
}

fn map_key(k: &WKey) -> Key {
    match k {
        WKey::Named(n) => match n {
            NamedKey::Enter => Key::Enter,
            NamedKey::Escape => Key::Escape,
            NamedKey::Backspace => Key::Backspace,
            NamedKey::Delete => Key::Delete,
            NamedKey::Tab => Key::Tab,
            NamedKey::ArrowLeft => Key::Left,
            NamedKey::ArrowRight => Key::Right,
            NamedKey::ArrowUp => Key::Up,
            NamedKey::ArrowDown => Key::Down,
            NamedKey::Home => Key::Home,
            NamedKey::End => Key::End,
            NamedKey::PageUp => Key::PageUp,
            NamedKey::PageDown => Key::PageDown,
            NamedKey::Space => Key::Char(' '),
            NamedKey::ContextMenu => Key::Menu,
            NamedKey::F1 => Key::F(1),
            NamedKey::F2 => Key::F(2),
            NamedKey::F3 => Key::F(3),
            NamedKey::F4 => Key::F(4),
            NamedKey::F5 => Key::F(5),
            NamedKey::F6 => Key::F(6),
            NamedKey::F7 => Key::F(7),
            NamedKey::F8 => Key::F(8),
            NamedKey::F9 => Key::F(9),
            NamedKey::F10 => Key::F(10),
            NamedKey::F11 => Key::F(11),
            NamedKey::F12 => Key::F(12),
            _ => Key::Other,
        },
        WKey::Character(s) => s.chars().next().map(|c| Key::Char(c.to_lowercase().next().unwrap_or(c))).unwrap_or(Key::Other),
        _ => Key::Other,
    }
}

impl<A: App> Runner<A> {
    /// Applies what an event handler asked for: cursor, redraw, exit.
    fn flush(&mut self, el: &ActiveEventLoop) {
        let Some(st) = self.st.as_mut() else { return };
        let want = st.edge.map(edge_cursor).unwrap_or_else(|| cursor_icon(st.cx.cursor));
        if st.applied_cursor != Some(want) {
            st.applied_cursor = Some(want);
            st.cx.win().set_cursor(want);
        }
        if st.cx.redraw || st.wheel.active {
            st.cx.redraw = false;
            want_frame(st);
        }
        if st.cx.exit {
            el.exit();
        }
    }

    fn dispatch(&mut self, ev: Event<A::Msg>) {
        if let Some(st) = self.st.as_mut() {
            self.app.event(&mut st.cx, ev);
        }
    }

    fn redraw(&mut self) {
        let Some(st) = self.st.as_mut() else { return };
        let size = st.cx.win().inner_size();
        let (Some(w), Some(h)) = (NonZeroU32::new(size.width), NonZeroU32::new(size.height)) else { return };

        if st.painted != (size.width, size.height) {
            // softbuffer may map the buffers anew: the old addresses must not be advised again.
            st.prev_buf = None;
            st.other_buf = None;
        }
        st.surface.resize(w, h).ok();
        st.painted = (size.width, size.height);
        let first = !st.first_done;
        if first {
            trace("redraw requested");
        }
        let acq_start = Instant::now();
        let flt0 = if trace_frames() { minflt() } else { 0 };
        let Ok(mut buf) = st.surface.buffer_mut() else { return };
        let acquired = acq_start.elapsed();
        if first {
            trace("buffer mapped");
        }
        // On Linux `buffer_mut` blocks until the compositor releases a buffer, up to a whole
        // refresh, and input that arrives meanwhile is only queued. After such a wait this frame
        // is not painted yet: the buffer goes back unpresented (the next call returns it at once)
        // and the redraw is requested again, which winit delivers after the queued events.
        if cfg!(target_os = "linux") && !first && st.waited.is_none() && acquired > YIELD_AFTER {
            st.waited = Some(acquired);
            st.cx.win().request_redraw();
            return;
        }
        let acquired = st.waited.take().unwrap_or_default() + acquired;
        if !st.interacted {
            // Startup, before the first input: the code the previous frame touched is dropped
            // before this one (a minor fault per page, about 0.7 ms), so the launch peak holds
            // one frame's code, not all of startup's. Never once the user is interacting.
            release_code();
        }

        // advance smooth scrolling (events are delivered right before the frame), timed after
        // the wait so the step matches when the frame is shown
        if let Some((sx, sy)) = st.wheel.step() {
            self.app.event(&mut st.cx, Event::Scroll { dx: sx, dy: sy });
        }
        st.frame_began = Instant::now();
        st.redraw_at = None;
        st.cx.redraw = false;

        let (ptr, len) = (buf.as_ptr() as usize, buf.len() * 4);
        let huge = huge_extent(len, st.wayland);
        // What the release below works on: the frame, and the rest of its last huge page.
        let cur = (ptr, len.max(huge));
        if st.prev_buf != Some(cur) && st.other_buf != Some(cur) {
            advise_huge(ptr, huge);
        }
        if st.cold > 0 {
            st.cold -= 1;
            let start = Instant::now();
            let filled = populate_pages(&mut buf);
            // Without the call the refill happens unseen, during the paint.
            let slow = std::mem::take(&mut st.punched) == ptr && start.elapsed() > PUNCH_REFILL_MAX;
            if slow || !filled {
                st.punch = false;
            }
        }
        let paint_start = trace_frames().then(Instant::now);
        {
            let mut p = Painter::new(&mut buf, size.width as usize, size.height as usize, st.cx.scale);
            self.app.paint(&mut st.cx, &mut p);
            st.wheel.finish_frame(&mut st.cx);
        }
        let paint_done = paint_start.map(|_| Instant::now());
        if first {
            trace("painted");
        }
        // No `pre_present_notify()` on purpose: on KWin the frame callback it requests is not
        // answered until a commit that follows the last configure ack, and while one is pending
        // winit holds back every later redraw request (the UI freezes after the first frame).
        // softbuffer's own back-buffer release wait paces us instead.
        if let Err(e) = buf.present() {
            // Once: a backend that cannot present would otherwise repeat this every frame.
            static WARNED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
            if !WARNED.swap(true, std::sync::atomic::Ordering::Relaxed) {
                eprintln!("tana-kit: presenting a frame failed: {e}");
            }
        }
        if let (Some(start), Some(done)) = (paint_start, paint_done) {
            st.frames += 1;
            let end = Instant::now();
            trace_frame(st.frames, acquired, done - start, end - done, minflt() - flt0, (size.width as usize, size.height as usize));
        }

        // softbuffer keeps two shm buffers and we repaint every pixel each frame, so their
        // contents are dead once presented. Dropping our page-table entries for them saves
        // their RSS, but then every frame faults them back in (about 1000 faults and 0.7 ms per
        // 4 MB, measured), so it is done only once the app has been idle for a while
        // (`TOK_RELEASE`), never between the frames of an animation or a hover.
        if st.prev_buf != Some(cur) {
            st.other_buf = st.prev_buf;
            st.prev_buf = Some(cur);
        }
        if !st.interacted && cur.1 <= RELEASE_MAX_BUF {
            // Startup, before the first input: nobody can feel a refault, and this keeps the
            // launch peak (two buffers plus the engine starting) low. Not for the buffers of a
            // window above 1080p: their first frame after the input would stall.
            release_pages(cur);
            if let Some(other) = st.other_buf {
                release_pages(other);
            }
            st.cold = 2;
        }
        // Wayland says which monitor only some time after the first frame is up.
        if st.monitor.is_none() {
            follow_monitor(st);
        }
        st.last_frame = Instant::now();
        st.released = false;
        let idle = !(st.cx.redraw || st.wheel.active);
        if idle && !st.release_pending {
            st.release_pending = true;
            st.cx.after(RELEASE_AFTER, TOK_RELEASE);
        }

        if !st.first_done {
            st.first_done = true;
            trace("first present");
            if std::env::var_os("SPIKE_MEASURE").is_some_and(|v| v == "1") {
                let ns = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_nanos()).unwrap_or(0);
                println!("FIRST_FRAME_NS={ns}");
                let _ = std::io::stdout().flush();
            }
        }
        if st.cx.redraw || st.wheel.active {
            st.cx.redraw = false;
            want_frame(st);
        }
    }
}

impl<A: App> ApplicationHandler<UserEvent<A::Msg>> for Runner<A> {
    fn resumed(&mut self, el: &ActiveEventLoop) {
        if self.st.is_some() {
            return;
        }
        let o = &self.opts;
        #[cfg_attr(not(any(target_os = "linux", windows)), allow(unused_mut))]
        let mut attrs = Window::default_attributes()
            .with_title(o.title.clone())
            .with_inner_size(LogicalSize::new(o.size.0, o.size.1))
            .with_min_inner_size(LogicalSize::new(o.min_size.0, o.min_size.1))
            .with_decorations(o.decorations);
        #[cfg(target_os = "linux")]
        {
            use winit::platform::wayland::WindowAttributesExtWayland;
            use winit::platform::x11::WindowAttributesExtX11;
            attrs = WindowAttributesExtWayland::with_name(attrs, o.app_id.clone(), "");
            attrs = WindowAttributesExtX11::with_name(attrs, o.app_id.clone(), o.app_id.clone());
            if let Some((rgba, side)) = o.icon_rgba
                && let Ok(icon) = winit::window::Icon::from_rgba(rgba.to_vec(), side, side)
            {
                attrs = attrs.with_window_icon(Some(icon));
            }
        }
        #[cfg(windows)]
        {
            use winit::platform::windows::IconExtWindows;
            // Embedded by the binary's build script; no decoding at run time.
            if let Ok(icon) = winit::window::Icon::from_resource(1, None) {
                attrs = attrs.with_window_icon(Some(icon));
            }
            // Windows' default placement cascades from the top-left; center on the
            // primary monitor instead, like most desktop apps.
            if let Some(m) = el.primary_monitor() {
                let s = m.scale_factor();
                let (mw, mh) = (m.size().width as f64, m.size().height as f64);
                let (w, h) = (o.size.0 * s, o.size.1 * s);
                let x = m.position().x as f64 + ((mw - w) / 2.0).max(0.0);
                let y = m.position().y as f64 + ((mh - h) / 2.0).max(0.0);
                attrs = attrs.with_position(winit::dpi::PhysicalPosition::new(x as i32, y as i32));
            }
        }
        let Ok(window) = el.create_window(attrs) else {
            el.exit();
            return;
        };
        trace("window created");
        let window = Rc::new(window);
        let ctx = match Context::new(window.clone()) {
            Ok(c) => c,
            Err(e) => {
                eprintln!("tana-kit: no display backend can present (softbuffer context): {e}");
                el.exit();
                return;
            }
        };
        let surface = match Surface::new(&ctx, window.clone()) {
            Ok(s) => s,
            Err(e) => {
                eprintln!("tana-kit: no display backend can present (softbuffer surface): {e}");
                el.exit();
                return;
            }
        };
        trace("surface ready");
        #[cfg(target_os = "linux")]
        let wayland = {
            use winit::platform::wayland::ActiveEventLoopExtWayland;
            el.is_wayland()
        };
        #[cfg(not(target_os = "linux"))]
        let wayland = false;
        let scale = window.scale_factor() as f32;
        let ps = window.inner_size();
        let mut cx = Cx {
            window: Some(window.clone()),
            proxy: self.proxy.clone(),
            text: Text::new(scale),
            scale,
            size: (ps.width as f32 / scale, ps.height as f32 / scale),
            redraw: true,
            stop_wheel: false,
            cursor: Cursor::Default,
            mods: Mods::default(),
            mouse: (-1.0, -1.0),
            exit: false,
            timer: None,
            script: false,
            vtimers: Vec::new(),
            vticks: Vec::new(),
            engine_on: false,
        };
        trace("text ready");
        self.app.init(&mut cx);
        trace("app init done");
        self.st = Some(State {
            cx,
            surface,
            _ctx: ctx,
            wheel: Wheel::default(),
            press: None,
            last_click: None,
            edge: None,
            applied_cursor: None,
            painted: (0, 0),
            first_done: false,
            frames: 0,
            wayland,
            prev_buf: None,
            other_buf: None,
            last_frame: Instant::now(),
            interacted: false,
            release_pending: false,
            released: false,
            cold: 0,
            // Only Wayland has two shared buffers of which one is known to be free.
            punch: wayland,
            punched: 0,
            frame_gap: frame_gap(None, wayland),
            monitor: None,
            // No frame yet: the first one is never held back.
            frame_began: Instant::now().checked_sub(Duration::from_secs(1)).unwrap_or_else(Instant::now),
            redraw_at: None,
            waited: None,
        });
        self.flush(el);
    }

    fn about_to_wait(&mut self, el: &ActiveEventLoop) {
        let Some(st) = self.st.as_mut() else { return };
        match st.redraw_at {
            Some(at) if Instant::now() >= at => {
                st.redraw_at = None;
                st.cx.win().request_redraw();
                el.set_control_flow(ControlFlow::Wait);
            }
            Some(at) => el.set_control_flow(ControlFlow::WaitUntil(at)),
            None => el.set_control_flow(ControlFlow::Wait),
        }
    }

    fn user_event(&mut self, el: &ActiveEventLoop, ev: UserEvent<A::Msg>) {
        if let UserEvent::Timer(TOK_RELEASE) = ev {
            if let Some(st) = self.st.as_mut() {
                st.release_pending = false;
                let since = st.last_frame.elapsed();
                if since < RELEASE_AFTER {
                    st.release_pending = true;
                    st.cx.after(RELEASE_AFTER - since, TOK_RELEASE);
                } else if !st.released {
                    st.released = true;
                    // Code that ran once (startup, a sync) stops counting; what the next frame
                    // needs comes back as about ten minor faults.
                    release_code();
                    // Wayland sends nothing when the window moves to a monitor of the same scale.
                    follow_monitor(st);
                    // Both softbuffer buffers. The first frame after this fills one of them
                    // again, 0.7 to 1 ms per 8 MB, so only up to 1080p; bigger buffers stay
                    // resident rather than add a stall.
                    //
                    // The one drawn last may still be read by the compositor, so only our view
                    // of it is dropped. The older one was handed back when that frame replaced
                    // it, and every frame repaints every pixel: its memory can be freed.
                    if let Some(shown) = st.prev_buf.filter(|b| b.1 <= RELEASE_MAX_BUF) {
                        release_pages(shown);
                        st.cold = 2;
                    }
                    if let Some(hidden) = st.other_buf.filter(|b| b.1 <= RELEASE_MAX_BUF) {
                        if st.punch {
                            free_pages(hidden);
                            st.punched = hidden.0;
                        } else {
                            release_pages(hidden);
                        }
                        st.cold = 2;
                    }
                }
            }
            return;
        }
        self.dispatch(match ev {
            UserEvent::Msg(m) => Event::User(m),
            UserEvent::Timer(t) => Event::Timer(t),
            UserEvent::Wake => Event::Wake,
        });
        self.flush(el);
    }

    fn window_event(&mut self, el: &ActiveEventLoop, _id: WindowId, ev: WindowEvent) {
        let Some(st) = self.st.as_mut() else { return };
        let scale = st.cx.scale;
        if matches!(
            ev,
            WindowEvent::CursorMoved { .. } | WindowEvent::MouseInput { .. } | WindowEvent::MouseWheel { .. } | WindowEvent::KeyboardInput { .. }
        ) {
            st.interacted = true;
        }
        match ev {
            WindowEvent::CloseRequested => {
                self.dispatch(Event::CloseRequested);
                el.exit();
            }
            WindowEvent::RedrawRequested => {
                self.redraw();
                self.flush(el);
            }
            WindowEvent::Resized(s) => {
                follow_monitor(st);
                st.cx.size = (s.width as f32 / scale, s.height as f32 / scale);
                let (w, h) = st.cx.size;
                if (s.width, s.height) != st.painted {
                    if st.first_done {
                        st.cx.redraw = true;
                    }
                    self.dispatch(Event::Resized { w, h });
                    self.flush(el);
                }
            }
            WindowEvent::Moved(_) => follow_monitor(st),
            WindowEvent::ScaleFactorChanged { scale_factor, .. } => {
                let s = scale_factor as f32;
                st.cx.scale = s;
                st.cx.text.set_scale(s);
                follow_monitor(st);
                if st.first_done {
                    st.cx.redraw = true;
                }
                self.dispatch(Event::ScaleChanged(s));
                self.flush(el);
            }
            WindowEvent::Focused(f) => {
                if !f {
                    st.cx.mods = Mods::default();
                }
                self.dispatch(Event::Focus(f));
                self.flush(el);
            }
            WindowEvent::ModifiersChanged(m) => {
                let s = m.state();
                st.cx.mods = Mods { shift: s.shift_key(), ctrl: s.control_key(), alt: s.alt_key(), logo: s.super_key() };
            }
            WindowEvent::KeyboardInput { event, .. } => {
                let ke = KeyEvent {
                    key: map_key(&event.key_without_modifiers()),
                    text: event.text.as_ref().map(|t| t.to_string()),
                    mods: st.cx.mods,
                    repeat: event.repeat,
                };
                self.dispatch(if event.state == ElementState::Pressed { Event::KeyDown(ke) } else { Event::KeyUp(ke) });
                self.flush(el);
            }
            WindowEvent::Ime(i) => {
                self.dispatch(Event::Ime(match i {
                    Ime::Enabled => ImeEvent::Enabled,
                    Ime::Preedit(s, c) => ImeEvent::Preedit(s, c),
                    Ime::Commit(s) => ImeEvent::Commit(s),
                    Ime::Disabled => ImeEvent::Disabled,
                }));
                self.flush(el);
            }
            WindowEvent::CursorMoved { position, .. } => {
                let (x, y) = (position.x as f32 / scale, position.y as f32 / scale);
                st.cx.mouse = (x, y);
                let (w, h) = st.cx.size;
                // while the left button is held (a drag that may leave the window) there are no resize edges
                let b = if self.opts.decorations || st.press.is_some() || st.cx.win().is_maximized() { 0.0 } else { self.opts.resize_border };
                let edge = if b > 0.0 { edge_at(x, y, w, h, b) } else { None };
                let was_edge = st.edge.is_some();
                st.edge = edge;
                if edge.is_some() {
                    if !was_edge {
                        self.dispatch(Event::MouseLeave);
                    }
                } else {
                    self.dispatch(Event::MouseMove { x, y });
                }
                self.flush(el);
            }
            // a drag keeps the pointer: it is still followed outside and left on release
            WindowEvent::CursorLeft { .. } if st.press.is_some() => {}
            WindowEvent::CursorLeft { .. } => {
                st.edge = None;
                st.cx.mouse = (-1.0, -1.0);
                self.dispatch(Event::MouseLeave);
                self.flush(el);
            }
            WindowEvent::MouseInput { state, button, .. } => {
                let (x, y) = st.cx.mouse;
                let b = map_button(button);
                if state == ElementState::Pressed {
                    if let (Some(dir), MouseButton::Left) = (st.edge, b) {
                        let _ = st.cx.win().drag_resize_window(dir);
                        return;
                    }
                    let now = Instant::now();
                    let count = match st.last_click {
                        Some((t, lx, ly, c)) if now - t < Duration::from_millis(400) && (lx - x).abs() < 5.0 && (ly - y).abs() < 5.0 => (c + 1).min(3),
                        _ => 1,
                    };
                    if b == MouseButton::Left {
                        st.last_click = Some((now, x, y, count));
                        st.press = Some((x, y));
                    }
                    self.dispatch(Event::MouseDown { button: b, x, y, count });
                } else {
                    self.dispatch(Event::MouseUp { button: b, x, y });
                    let st = self.st.as_mut().unwrap();
                    if b == MouseButton::Left
                        && let Some((px, py)) = st.press.take()
                        && (px - x).abs() < 6.0
                        && (py - y).abs() < 6.0
                    {
                        let count = st.last_click.map(|l| l.3).unwrap_or(1);
                        self.dispatch(Event::Click { button: b, x, y, count });
                    }
                    let st = self.st.as_mut().unwrap();
                    let (w, h) = st.cx.size;
                    if b == MouseButton::Left && (!(0.0..w).contains(&x) || !(0.0..h).contains(&y)) {
                        // a drag that ended outside the window
                        st.cx.mouse = (-1.0, -1.0);
                        self.dispatch(Event::MouseLeave);
                    }
                }
                self.flush(el);
            }
            WindowEvent::MouseWheel { delta, .. } => {
                match delta {
                    MouseScrollDelta::LineDelta(x, y) => {
                        st.wheel.dx -= x * LINE_PX;
                        st.wheel.dy -= y * LINE_PX;
                        st.wheel.active = true;
                    }
                    MouseScrollDelta::PixelDelta(PhysicalPosition { x, y }) => {
                        let (dx, dy) = (-(x as f32) / scale, -(y as f32) / scale);
                        self.dispatch(Event::Scroll { dx, dy });
                    }
                }
                self.flush(el);
            }
            _ => {}
        }
    }
}

/// Sets up glibc's allocator for a small resident size; does nothing elsewhere. [`run`] calls it,
/// but it only limits the arenas if it runs before the first thread is started, so an app that
/// starts threads of its own earlier calls it first.
#[cfg(target_os = "linux")]
pub fn tune_malloc() {
    // A fixed mmap threshold stops glibc from growing it after the first big free, so large
    // decode buffers keep being returned to the OS instead of fragmenting the heap.
    unsafe {
        libc::mallopt(libc::M_MMAP_THRESHOLD, 128 * 1024);
        libc::mallopt(libc::M_ARENA_MAX, 1);
    }
}
#[cfg(not(target_os = "linux"))]
pub fn tune_malloc() {}

/// Headless render for screenshots: `TANA_SCREENSHOT=<out.png>` (size `TANA_SCREENSHOT_SIZE=WxH`
/// logical, `TANA_SCREENSHOT_SCALE`, hover `TANA_SCREENSHOT_HOVER=x,y`). No window, no event
/// loop: init, paint until the app is idle (image decodes finished, 2 s cap), write the PNG.
fn run_headless<A: App>(mut app: A, opts: WindowOpts, out: String) {
    let env = |k: &str| std::env::var(k).ok();
    let pair = |s: &str, sep: char| -> Option<(f32, f32)> {
        let (a, b) = s.split_once(sep)?;
        Some((a.trim().parse().ok()?, b.trim().parse().ok()?))
    };
    let size = env("TANA_SCREENSHOT_SIZE").and_then(|s| pair(&s, 'x')).unwrap_or((opts.size.0 as f32, opts.size.1 as f32));
    let scale: f32 = env("TANA_SCREENSHOT_SCALE").and_then(|s| s.parse().ok()).unwrap_or(1.0);
    let hover = env("TANA_SCREENSHOT_HOVER").and_then(|s| pair(&s, ','));
    let queue = Arc::new(Mutex::new(Vec::new()));
    let mut cx = Cx {
        window: None,
        proxy: Proxy { inner: ProxyInner::Queue(queue.clone()) },
        text: Text::new(scale),
        scale,
        size,
        redraw: true,
        stop_wheel: false,
        cursor: Cursor::Default,
        mods: Mods::default(),
        mouse: (-1.0, -1.0),
        exit: false,
        timer: None,
        script: false,
        vtimers: Vec::new(),
        vticks: Vec::new(),
        engine_on: false,
    };
    app.init(&mut cx);
    let (pw, ph) = ((size.0 * scale).round() as usize, (size.1 * scale).round() as usize);
    let mut buf = vec![0u32; pw * ph];
    let mut pending_hover = hover;
    let (start, mut last_event) = (Instant::now(), Instant::now());
    loop {
        // drain what other threads queued (image results, messages)
        let events: Vec<UserEvent<A::Msg>> = std::mem::take(&mut *queue.lock().unwrap());
        if !events.is_empty() {
            last_event = Instant::now();
        }
        for e in events {
            app.event(
                &mut cx,
                match e {
                    UserEvent::Msg(m) => Event::User(m),
                    UserEvent::Timer(t) => Event::Timer(t),
                    UserEvent::Wake => Event::Wake,
                },
            );
        }
        if cx.redraw {
            cx.redraw = false;
            let mut p = Painter::new(&mut buf, pw, ph, scale);
            app.paint(&mut cx, &mut p);
            last_event = Instant::now();
            continue;
        }
        if let Some((x, y)) = pending_hover.take() {
            app.event(&mut cx, Event::MouseMove { x, y });
            cx.redraw = true;
            continue;
        }
        if cx.exit || last_event.elapsed() > Duration::from_millis(300) || start.elapsed() > Duration::from_secs(2) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    if let Err(e) = std::fs::write(&out, crate::png::encode(pw as u32, ph as u32, &buf)) {
        eprintln!("tana-kit: cannot write {out}: {e}");
    }
}

/// Opens the window and runs the event loop until the app exits.
pub fn run<A: App>(app: A, opts: WindowOpts) {
    mark_start();
    tune_malloc();
    if let Some(path) = std::env::var("TANA_SCRIPT").ok().filter(|s| !s.is_empty()) {
        return script::run(app, opts, path);
    }
    if let Some(out) = std::env::var("TANA_SCREENSHOT").ok().filter(|s| !s.is_empty()) {
        return run_headless(app, opts, out);
    }
    let Ok(el) = EventLoop::<UserEvent<A::Msg>>::with_user_event().build() else {
        eprintln!("tana-kit: could not create the event loop");
        return;
    };
    trace("event loop created");
    el.set_control_flow(ControlFlow::Wait);
    let proxy = Proxy { inner: ProxyInner::Loop(Arc::new(Mutex::new(el.create_proxy()))) };
    // `TANA_WINDOW_SIZE=WxH` (logical px): frame measurements at other desktop sizes.
    let mut opts = opts;
    if let Some((w, h)) = std::env::var("TANA_WINDOW_SIZE").ok().and_then(|v| {
        let (w, h) = v.split_once('x')?;
        Some((w.parse::<f64>().ok()?, h.parse::<f64>().ok()?))
    }) {
        opts.size = (w, h);
    }
    let mut r = Runner { app, opts, proxy, st: None };
    let _ = el.run_app(&mut r);
}
