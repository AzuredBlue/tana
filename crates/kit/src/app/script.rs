//! `TANA_SCRIPT=<file>`: scripted end-to-end runs. No window, no event loop: a script feeds the
//! app the same `Event`s the winit runner would, paints into an in-memory buffer, and checks
//! the result. Time is virtual (see [`clock`]): `wait` skips time instead of sleeping, so a
//! 3 s toast or a 600 ms tooltip delay costs milliseconds. Image decodes and the engine thread
//! run for real in the background and are pumped on every step.
//!
//! One command per line; `#` starts a comment; `$VAR` / `${VAR}` expand from the environment.
//! Coordinates are logical px. After every input the runner paints up to 2-3 frames so hit
//! boxes of the new layout exist before the next command (animations only advance in `wait`).
//!
//! ```text
//! size 1280x800            window size (logical)          scale 1.5       display scale
//! engine on|off            allow the app to start its engine thread (real scan/link/progress)
//! move X Y                 click X Y [left|right|back]    dclick X Y
//! tap NAME [N]             click the middle of the widget `id(NAME, N)` (N defaults to 0)
//! rtap NAME [N]            the same with the right button
//! down X Y                press the left button      up X Y      release it (a click if it hardly moved)
//!                          `move` while pressed drags
//! wheel LINES              smooth wheel, + scrolls down   wheelpx DY      raw pixel scroll
//! key NAME [ctrl] [shift] [alt]    Enter Escape Backspace Delete Tab Left Right Up Down Home
//!                          End PageUp PageDown F1..F12 Space or one character
//! type TEXT...             one key press per character (rest of the line, verbatim)
//! wait MS                  advance the virtual clock (16 ms frames), pumping messages
//! wait_idle                until no redraw/timer/animation/message is pending (3 s real cap;
//!                          hitting the cap is a FAIL: something keeps asking for frames)
//! wait_real MS             really sleep while pumping (engine round trips)
//! shot FILE.png            write the last frame     snap NAME   remember the last frame
//! expect_diff NAME [X Y W H]   the frame differs from snap NAME (in the region)
//! expect_same NAME [X Y W H]   the frame equals snap NAME
//! expect_pixel X Y RRGGBB [TOL]
//! expect_gt KEY N          app state KEY is a number above N      expect_lt KEY N   below N
//! wait_for KEY TEXT [MS]   real-time poll until app state KEY contains TEXT (default 5000 ms)
//! expect KEY TEXT          app state KEY (see App::script_query) contains TEXT
//! expect_eq KEY TEXT       ... equals TEXT           expect_not KEY TEXT   does not contain
//! expect_route NAME        same as `expect route NAME`
//! expect_file PATH TEXT    file contains TEXT        expect_no_file PATH
//! expect_idle              nothing pending (clock ticks, `Cx::after_tick`, do not count)
//! mark / expect_frames MAX  at most MAX frames painted since `mark`
//! expect_resize | expect_no_resize   the last left press landed on a resize edge (or not)
//! expect_exit              the app asked to exit      print KEY | rss | expect_rss MAX_MB | echo ...
//! ```
//! Failures print `FAIL file:line: ...` on stderr and the process exits 1 at the end.

use std::collections::HashMap;

use super::*;

pub(super) fn run<A: App>(mut app: A, opts: WindowOpts, path: String) {
    app.script_mode();
    let text = match std::fs::read_to_string(&path) {
        Ok(t) => t,
        Err(e) => {
            eprintln!("tana-kit: cannot read script {path}: {e}");
            std::process::exit(2);
        }
    };
    VIRTUAL_NS.store(0, std::sync::atomic::Ordering::Relaxed);
    let queue = Arc::new(Mutex::new(Vec::new()));
    let size = (opts.size.0 as f32, opts.size.1 as f32);
    let mut cx = Cx {
        window: None,
        proxy: Proxy { inner: ProxyInner::Queue(queue.clone()) },
        text: Text::new(1.0),
        scale: 1.0,
        size,
        redraw: true,
        stop_wheel: false,
        cursor: Cursor::Default,
        mods: Mods::default(),
        mouse: (-1.0, -1.0),
        exit: false,
        timer: None,
        script: true,
        vtimers: Vec::new(),
        vticks: Vec::new(),
        engine_on: false,
    };
    app.init(&mut cx);
    let mut s = Script {
        app,
        cx,
        queue,
        opts,
        buf: Vec::new(),
        wheel: Wheel::default(),
        snaps: HashMap::new(),
        last_click: None,
        press: None,
        edge: None,
        edge_press: false,
        pass: 0,
        fail: 0,
        frames: 0,
        events: 0,
        mark: 0,
        file: path.clone(),
        line: 0,
    };
    s.settle(3);
    for (i, raw) in text.lines().enumerate() {
        s.line = i + 1;
        let line = expand(raw.trim());
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        s.command(&line);
    }
    s.dispatch(Event::CloseRequested);
    if s.cx.engine_on {
        // let the engine flush its saves
        std::thread::sleep(Duration::from_millis(300));
    }
    println!("SCRIPT {}: {} passed, {} failed", path, s.pass, s.fail);
    std::process::exit(if s.fail > 0 { 1 } else { 0 });
}

/// `$NAME` and `${NAME}` from the environment (unset: empty).
fn expand(line: &str) -> String {
    let mut out = String::new();
    let mut rest = line;
    while let Some(i) = rest.find('$') {
        out.push_str(&rest[..i]);
        rest = &rest[i + 1..];
        let (name, after) = if let Some(r) = rest.strip_prefix('{') {
            match r.split_once('}') {
                Some((n, a)) => (n, a),
                None => ("", rest),
            }
        } else {
            let end = rest.find(|c: char| !(c.is_ascii_alphanumeric() || c == '_')).unwrap_or(rest.len());
            (&rest[..end], &rest[end..])
        };
        out.push_str(&std::env::var(name).unwrap_or_default());
        rest = after;
    }
    out.push_str(rest);
    out
}

struct Script<A: App> {
    app: A,
    cx: Cx<A::Msg>,
    queue: Arc<Mutex<Vec<UserEvent<A::Msg>>>>,
    opts: WindowOpts,
    buf: Vec<u32>,
    wheel: Wheel,
    snaps: HashMap<String, Vec<u32>>,
    last_click: Option<(Instant, f32, f32, u32)>,
    /// Where `down` pressed the left button, until `up`.
    press: Option<(f32, f32)>,
    edge: Option<ResizeDirection>,
    edge_press: bool,
    pass: u32,
    fail: u32,
    frames: u64,
    events: u64,
    mark: u64,
    file: String,
    line: usize,
}

fn advance(d: Duration) {
    VIRTUAL_NS.fetch_add(d.as_nanos() as u64, std::sync::atomic::Ordering::Relaxed);
}

fn parse_key(name: &str, shift: bool) -> Option<(Key, Option<String>)> {
    let named = match name.to_ascii_lowercase().as_str() {
        "enter" | "return" => Some(Key::Enter),
        "escape" | "esc" => Some(Key::Escape),
        "backspace" => Some(Key::Backspace),
        "delete" | "del" => Some(Key::Delete),
        "tab" => Some(Key::Tab),
        "left" => Some(Key::Left),
        "right" => Some(Key::Right),
        "up" => Some(Key::Up),
        "down" => Some(Key::Down),
        "home" => Some(Key::Home),
        "end" => Some(Key::End),
        "pageup" => Some(Key::PageUp),
        "pagedown" => Some(Key::PageDown),
        "menu" => Some(Key::Menu),
        "space" => return Some((Key::Char(' '), Some(" ".into()))),
        n if n.len() >= 2 && n.starts_with('f') && n[1..].parse::<u8>().is_ok_and(|v| (1..=12).contains(&v)) => {
            Some(Key::F(n[1..].parse().unwrap()))
        }
        _ => None,
    };
    if let Some(k) = named {
        return Some((k, None));
    }
    let mut cs = name.chars();
    let c = cs.next()?;
    if cs.next().is_some() {
        return None;
    }
    let low = c.to_lowercase().next().unwrap_or(c);
    let shown = if shift { c.to_uppercase().next().unwrap_or(c) } else { c };
    Some((Key::Char(low), Some(shown.to_string())))
}

impl<A: App> Script<A> {
    fn pw(&self) -> usize {
        (self.cx.size.0 * self.cx.scale).round() as usize
    }
    fn ph(&self) -> usize {
        (self.cx.size.1 * self.cx.scale).round() as usize
    }

    fn fail(&mut self, cmd: &str, why: String) {
        self.fail += 1;
        eprintln!("FAIL {}:{}: {cmd} -- {why}", self.file, self.line);
    }
    fn ok(&mut self, cmd: &str) {
        self.pass += 1;
        if std::env::var_os("TANA_SCRIPT_VERBOSE").is_some() {
            println!("ok   {}:{}: {cmd}", self.file, self.line);
        }
    }
    fn check(&mut self, cmd: &str, cond: bool, why: impl FnOnce() -> String) {
        if cond {
            self.ok(cmd);
        } else {
            let w = why();
            self.fail(cmd, w);
        }
    }

    fn dispatch(&mut self, ev: Event<A::Msg>) {
        self.events += 1;
        self.app.event(&mut self.cx, ev);
    }

    /// Delivers what other threads queued. True when anything arrived.
    fn pump(&mut self) -> bool {
        let evs: Vec<UserEvent<A::Msg>> = std::mem::take(&mut *self.queue.lock().unwrap());
        let any = !evs.is_empty();
        for e in evs {
            self.dispatch(match e {
                UserEvent::Msg(m) => Event::User(m),
                UserEvent::Timer(t) => Event::Timer(t),
                UserEvent::Wake => Event::Wake,
            });
        }
        any
    }

    fn fire_timers(&mut self) -> bool {
        let now = clock();
        let mut due = Vec::new();
        for list in [&mut self.cx.vtimers, &mut self.cx.vticks] {
            list.retain(|t| {
                if t.0 <= now {
                    due.push(*t);
                    false
                } else {
                    true
                }
            });
        }
        due.sort();
        let any = !due.is_empty();
        for (_, tok) in due {
            self.dispatch(Event::Timer(tok));
        }
        any
    }

    /// One frame when something asked for it (smooth wheel steps first, like the real runner).
    fn paint(&mut self) -> bool {
        if let Some((dx, dy)) = self.wheel.step() {
            self.dispatch(Event::Scroll { dx, dy });
            self.cx.redraw = true;
        }
        if !self.cx.redraw {
            return false;
        }
        self.cx.redraw = false;
        let (pw, ph) = (self.pw(), self.ph());
        if self.buf.len() != pw * ph {
            self.buf = vec![0; pw * ph];
        }
        let trace = trace_frames();
        let start = trace.then(Instant::now);
        let mut p = Painter::new(&mut self.buf, pw, ph, self.cx.scale);
        self.app.paint(&mut self.cx, &mut p);
        self.wheel.finish_frame(&mut self.cx);
        if let Some(start) = start {
            self.frames += 1;
            trace_frame(self.frames, Duration::ZERO, start.elapsed(), Duration::ZERO, 0, (pw, ph));
        } else {
            self.frames += 1;
        }
        true
    }

    /// Up to `n` frames, stopping as soon as nothing wants one.
    fn settle(&mut self, n: usize) {
        for _ in 0..n {
            self.pump();
            if !self.paint() {
                break;
            }
        }
        self.pump();
    }

    /// One virtual step: `dt` of clock, due timers, queued messages, a frame if asked for.
    /// True when anything happened.
    fn step(&mut self, dt: Duration) -> bool {
        advance(dt);
        let t = self.fire_timers();
        let m = self.pump();
        let p = self.paint();
        t || m || p
    }

    fn wait(&mut self, ms: u64) {
        let steps = ms.div_ceil(16).max(1);
        for _ in 0..steps {
            self.step(Duration::from_millis(16));
            std::thread::sleep(Duration::from_millis(1));
        }
    }

    fn busy(&self) -> bool {
        self.cx.redraw || self.wheel.active || !self.queue.lock().unwrap().is_empty()
    }

    /// True when the cap was hit with work still pending.
    fn wait_idle(&mut self) -> bool {
        let start = Instant::now();
        let need = Duration::from_millis(if self.cx.engine_on { 300 } else { 120 });
        let mut quiet = Instant::now();
        loop {
            if start.elapsed() > Duration::from_secs(3) {
                return true;
            }
            if self.busy() {
                if self.step(Duration::from_millis(16)) {
                    quiet = Instant::now();
                }
                std::thread::sleep(Duration::from_millis(1));
                continue;
            }
            if let Some(t) = self.cx.vtimers.iter().map(|t| t.0).min() {
                // nothing to draw but a timer is armed: jump to it
                advance(t.saturating_duration_since(clock()));
                self.step(Duration::ZERO);
                quiet = Instant::now();
                continue;
            }
            if quiet.elapsed() >= need {
                return false;
            }
            std::thread::sleep(Duration::from_millis(2));
            if self.pump() {
                quiet = Instant::now();
            }
        }
    }

    fn wait_real(&mut self, ms: u64) {
        let end = Instant::now() + Duration::from_millis(ms);
        while Instant::now() < end {
            self.step(Duration::from_millis(2));
            std::thread::sleep(Duration::from_millis(2));
        }
    }

    // ---- input ---------------------------------------------------------------------------

    fn mouse_move(&mut self, x: f32, y: f32) {
        self.cx.mouse = (x, y);
        let (w, h) = self.cx.size;
        let b = if self.opts.decorations { 0.0 } else { self.opts.resize_border };
        let edge = if b > 0.0 { edge_at(x, y, w, h, b) } else { None };
        let was = self.edge.is_some();
        self.edge = edge;
        if edge.is_some() {
            if !was {
                self.dispatch(Event::MouseLeave);
            }
        } else {
            self.dispatch(Event::MouseMove { x, y });
        }
        self.settle(2);
    }

    fn click(&mut self, x: f32, y: f32, button: MouseButton) {
        self.mouse_move(x, y);
        if button == MouseButton::Left {
            self.edge_press = self.edge.is_some();
            if self.edge_press {
                return; // the real runner starts a window resize here
            }
        }
        let now = clock();
        let count = match self.last_click {
            Some((t, lx, ly, c)) if now.saturating_duration_since(t) < Duration::from_millis(400) && (lx - x).abs() < 5.0 && (ly - y).abs() < 5.0 => {
                (c + 1).min(3)
            }
            _ => 1,
        };
        if button == MouseButton::Left {
            self.last_click = Some((now, x, y, count));
        }
        self.dispatch(Event::MouseDown { button, x, y, count });
        self.settle(1);
        self.dispatch(Event::MouseUp { button, x, y });
        if button == MouseButton::Left {
            self.dispatch(Event::Click { button, x, y, count });
        }
        self.settle(3);
    }

    fn key(&mut self, key: Key, text: Option<String>, mods: Mods) {
        self.cx.mods = mods;
        let ke = KeyEvent { key, text, mods, repeat: false };
        self.dispatch(Event::KeyDown(ke.clone()));
        self.settle(2);
        self.dispatch(Event::KeyUp(ke));
        self.cx.mods = Mods::default();
        self.settle(1);
    }

    // ---- checks --------------------------------------------------------------------------

    fn region(&self, args: &[&str]) -> Option<(usize, usize, usize, usize)> {
        let (pw, ph, s) = (self.pw(), self.ph(), self.cx.scale);
        if args.len() < 4 {
            return Some((0, 0, pw, ph));
        }
        let v: Vec<f32> = args[..4].iter().filter_map(|a| a.parse().ok()).collect();
        if v.len() != 4 {
            return None;
        }
        let x0 = ((v[0] * s) as usize).min(pw);
        let y0 = ((v[1] * s) as usize).min(ph);
        Some((x0, y0, (((v[0] + v[2]) * s) as usize).min(pw), (((v[1] + v[3]) * s) as usize).min(ph)))
    }

    fn diff_count(&self, name: &str, args: &[&str]) -> Result<usize, String> {
        let snap = self.snaps.get(name).ok_or_else(|| format!("no snap named {name}"))?;
        let (x0, y0, x1, y1) = self.region(args).ok_or("bad region")?;
        let pw = self.pw();
        if snap.len() != self.buf.len() {
            return Err("snap has another size".into());
        }
        let mut n = 0;
        for y in y0..y1 {
            for x in x0..x1 {
                if (snap[y * pw + x] ^ self.buf[y * pw + x]) & 0xFFFFFF != 0 {
                    n += 1;
                }
            }
        }
        Ok(n)
    }

    fn query(&mut self, key: &str) -> String {
        self.settle(3);
        self.app.script_query(key).unwrap_or_else(|| format!("<unknown key {key}>"))
    }

    fn command(&mut self, line: &str) {
        let mut it = line.split_whitespace();
        let cmd = it.next().unwrap_or("");
        let args: Vec<&str> = it.collect();
        let rest = line[cmd.len()..].trim().to_string();
        let num = |i: usize| args.get(i).and_then(|a| a.parse::<f32>().ok());
        match cmd {
            "size" => match rest.split_once('x').and_then(|(w, h)| Some((w.trim().parse::<f32>().ok()?, h.trim().parse::<f32>().ok()?))) {
                Some(sz) => {
                    self.cx.size = sz;
                    self.dispatch(Event::Resized { w: sz.0, h: sz.1 });
                    self.cx.redraw = true;
                    self.settle(3);
                }
                None => self.fail(cmd, "usage: size WxH".into()),
            },
            "scale" => match num(0) {
                Some(sc) if sc > 0.0 => {
                    self.cx.scale = sc;
                    self.cx.text.set_scale(sc);
                    self.dispatch(Event::ScaleChanged(sc));
                    self.cx.redraw = true;
                    self.settle(3);
                }
                _ => self.fail(cmd, "usage: scale N".into()),
            },
            "engine" => {
                self.cx.engine_on = args.first() == Some(&"on");
                self.cx.redraw = true;
                self.settle(3);
            }
            "move" => match (num(0), num(1)) {
                (Some(x), Some(y)) => self.mouse_move(x, y),
                _ => self.fail(cmd, "usage: move X Y".into()),
            },
            "click" | "dclick" => match (num(0), num(1)) {
                (Some(x), Some(y)) => {
                    let b = match args.get(2).copied() {
                        None | Some("left") => MouseButton::Left,
                        Some("right") => MouseButton::Right,
                        Some("back") => MouseButton::Back,
                        Some("middle") => MouseButton::Middle,
                        Some(o) => {
                            self.fail(cmd, format!("unknown button {o}"));
                            return;
                        }
                    };
                    self.click(x, y, b);
                    if cmd == "dclick" {
                        self.click(x, y, b);
                    }
                }
                _ => self.fail(cmd, "usage: click X Y [left|right|back]".into()),
            },
            "tap" | "rtap" => {
                let n = match args.get(1) {
                    Some(a) => a.parse::<u32>().ok(),
                    None => Some(0),
                };
                let (Some(name), Some(n)) = (args.first(), n) else {
                    self.fail(cmd, "usage: tap NAME [N]".into());
                    return;
                };
                self.settle(3);
                match self.app.script_hit(crate::ui::id(name, n)) {
                    Some(r) => {
                        let button = if cmd == "tap" { MouseButton::Left } else { MouseButton::Right };
                        self.click(r.x + r.w / 2.0, r.y + r.h / 2.0, button);
                    }
                    None => self.fail(cmd, format!("no widget {name} {n} in the frame")),
                }
            }
            "down" => match (num(0), num(1)) {
                (Some(x), Some(y)) => {
                    self.mouse_move(x, y);
                    self.press = Some((x, y));
                    self.dispatch(Event::MouseDown { button: MouseButton::Left, x, y, count: 1 });
                    self.settle(2);
                }
                _ => self.fail(cmd, "usage: down X Y".into()),
            },
            "up" => match (num(0), num(1)) {
                (Some(x), Some(y)) => {
                    self.mouse_move(x, y);
                    self.dispatch(Event::MouseUp { button: MouseButton::Left, x, y });
                    // like the runner: a release close to the press is a click
                    if let Some((px, py)) = self.press.take()
                        && (px - x).abs() < 6.0
                        && (py - y).abs() < 6.0
                    {
                        self.dispatch(Event::Click { button: MouseButton::Left, x, y, count: 1 });
                    }
                    self.settle(3);
                }
                _ => self.fail(cmd, "usage: up X Y".into()),
            },
            "wheel" | "wheelpx" => match num(0) {
                Some(d) if cmd == "wheel" => {
                    self.wheel.dy += d * LINE_PX;
                    self.wheel.active = true;
                    self.settle(1);
                }
                Some(d) => {
                    self.dispatch(Event::Scroll { dx: 0.0, dy: d });
                    self.settle(3);
                }
                None => self.fail(cmd, "usage: wheel LINES".into()),
            },
            "key" => {
                let Some(name) = args.first() else {
                    self.fail(cmd, "usage: key NAME [ctrl] [shift] [alt]".into());
                    return;
                };
                let mut mods = Mods::default();
                for m in &args[1..] {
                    match *m {
                        "ctrl" => mods.ctrl = true,
                        "shift" => mods.shift = true,
                        "alt" => mods.alt = true,
                        "super" | "logo" => mods.logo = true,
                        o => {
                            self.fail(cmd, format!("unknown modifier {o}"));
                            return;
                        }
                    }
                }
                match parse_key(name, mods.shift) {
                    Some((k, t)) => {
                        // like winit: no text while ctrl or alt is held
                        let t = if mods.ctrl || mods.alt || mods.logo { None } else { t };
                        self.key(k, t, mods);
                    }
                    None => self.fail(cmd, format!("unknown key {name}")),
                }
            }
            "type" => {
                for c in rest.chars() {
                    let mods = Mods { shift: c.is_uppercase(), ..Default::default() };
                    let low = c.to_lowercase().next().unwrap_or(c);
                    self.key(Key::Char(low), Some(c.to_string()), mods);
                }
            }
            "wait" => match num(0) {
                Some(ms) => self.wait(ms as u64),
                None => self.fail(cmd, "usage: wait MS".into()),
            },
            "wait_real" => match num(0) {
                Some(ms) => self.wait_real(ms as u64),
                None => self.fail(cmd, "usage: wait_real MS".into()),
            },
            "wait_idle" => {
                if self.wait_idle() {
                    self.fail(cmd, "still busy after 3 s (a redraw, timer or message keeps coming)".into());
                }
            }
            "shot" => {
                self.settle(3);
                let (pw, ph) = (self.pw(), self.ph());
                match args.first() {
                    Some(f) => {
                        if let Err(e) = std::fs::write(f, crate::png::encode(pw as u32, ph as u32, &self.buf)) {
                            self.fail(cmd, format!("cannot write {f}: {e}"));
                        }
                    }
                    None => self.fail(cmd, "usage: shot FILE.png".into()),
                }
            }
            "snap" => {
                self.settle(3);
                match args.first() {
                    Some(n) => {
                        self.snaps.insert(n.to_string(), self.buf.clone());
                    }
                    None => self.fail(cmd, "usage: snap NAME".into()),
                }
            }
            "expect_diff" | "expect_same" => {
                self.settle(3);
                let Some(name) = args.first() else {
                    self.fail(cmd, "usage: expect_diff NAME [X Y W H]".into());
                    return;
                };
                match self.diff_count(name, &args[1..]) {
                    Ok(n) if cmd == "expect_diff" => self.check(cmd, n > 0, || format!("frame equals snap {name}")),
                    Ok(n) => self.check(cmd, n == 0, || format!("{n} pixels differ from snap {name}")),
                    Err(e) => self.fail(cmd, e),
                }
            }
            "expect_pixel" => {
                self.settle(3);
                let want = args.get(2).and_then(|h| u32::from_str_radix(h.trim_start_matches('#'), 16).ok());
                match (num(0), num(1), want) {
                    (Some(x), Some(y), Some(want)) => {
                        let tol = num(3).unwrap_or(8.0) as i32;
                        let (px, py) = ((x * self.cx.scale) as usize, (y * self.cx.scale) as usize);
                        if px >= self.pw() || py >= self.ph() {
                            self.fail(cmd, "pixel outside the frame".into());
                            return;
                        }
                        let got = self.buf[py * self.pw() + px] & 0xFFFFFF;
                        let d = |s: u32| ((got >> s) & 0xFF) as i32 - ((want >> s) & 0xFF) as i32;
                        self.check(cmd, d(16).abs() <= tol && d(8).abs() <= tol && d(0).abs() <= tol, || format!("pixel ({x},{y}) is {got:06x}, wanted {want:06x}"));
                    }
                    _ => self.fail(cmd, "usage: expect_pixel X Y RRGGBB [TOL]".into()),
                }
            }
            "expect" | "expect_eq" | "expect_not" | "expect_route" => {
                let (key, needle) = if cmd == "expect_route" {
                    ("route", rest.clone())
                } else {
                    let k = args.first().copied().unwrap_or("");
                    (k, rest[k.len()..].trim().trim_matches('"').to_string())
                };
                let got = self.query(key);
                let good = match cmd {
                    "expect_eq" => got == needle,
                    "expect_not" => !got.contains(&needle),
                    _ => got.contains(&needle),
                };
                self.check(cmd, good, || format!("{key} is {got:?}, wanted {}{needle:?}", if cmd == "expect_eq" { "exactly " } else if cmd == "expect_not" { "not containing " } else { "containing " }));
            }
            "expect_gt" | "expect_lt" => match (args.first(), num(1)) {
                (Some(key), Some(n)) => {
                    let got = self.query(key);
                    let v = got.trim().parse::<f32>();
                    let good = v.as_ref().is_ok_and(|v| if cmd == "expect_gt" { *v > n } else { *v < n });
                    self.check(cmd, good, || format!("{key} is {got:?}, wanted {}{n}", if cmd == "expect_gt" { "> " } else { "< " }));
                }
                _ => self.fail(cmd, "usage: expect_gt KEY NUMBER".into()),
            },
            // wait_for KEY TEXT [MS]: pump (real time, for the engine thread) until KEY contains TEXT.
            "wait_for" => {
                let Some(key) = args.first().copied() else {
                    self.fail(cmd, "usage: wait_for KEY TEXT [MS]".into());
                    return;
                };
                // an optional trailing number is the timeout
                let mut needle = rest[key.len()..].trim().to_string();
                let mut ms = 5000u64;
                if let Some((head, tail)) = needle.rsplit_once(' ')
                    && let Ok(v) = tail.parse::<u64>()
                {
                    ms = v;
                    needle = head.trim().to_string();
                }
                let needle = needle.trim_matches('"').to_string();
                let end = Instant::now() + Duration::from_millis(ms);
                let mut got = self.query(key);
                while !got.contains(&needle) && Instant::now() < end {
                    self.step(Duration::from_millis(4));
                    std::thread::sleep(Duration::from_millis(4));
                    got = self.query(key);
                }
                self.check(cmd, got.contains(&needle), || format!("{key} is {got:?}, never contained {needle:?} within {ms} ms"));
            }
            "expect_file" | "expect_no_file" => {
                let p = args.first().copied().unwrap_or("");
                let body = std::fs::read_to_string(p).ok();
                if cmd == "expect_no_file" {
                    self.check(cmd, body.is_none(), || format!("{p} exists"));
                } else {
                    let needle = rest[p.len()..].trim().trim_matches('"').to_string();
                    let shown = body.clone().unwrap_or_else(|| "<missing>".into());
                    self.check(cmd, body.is_some_and(|b| b.contains(&needle)), || format!("{p} is {shown:?}, wanted {needle:?}"));
                }
            }
            "expect_idle" => {
                self.settle(3);
                let (r, w, t) = (self.cx.redraw, self.wheel.active, self.cx.vtimers.len());
                self.check(cmd, !r && !w && t == 0, || format!("redraw={r} wheel={w} timers={t}"));
            }
            "mark" => {
                self.settle(3);
                self.mark = self.frames;
                if trace_frames() {
                    #[cfg(target_os = "linux")]
                    {
                        let mut ts = libc::timespec { tv_sec: 0, tv_nsec: 0 };
                        // SAFETY: ts is writable. Count all app threads, excluding sleeps.
                        if unsafe { libc::clock_gettime(libc::CLOCK_PROCESS_CPUTIME_ID, &mut ts) } == 0 {
                            // the casts widen on targets with a 32-bit time_t
                            #[allow(clippy::unnecessary_cast)]
                            let ns = ts.tv_sec as i64 * 1_000_000_000 + ts.tv_nsec as i64;
                            eprintln!("[cpu_ns] {ns}");
                        }
                    }
                    eprintln!("[mark] {}", self.frames);
                }
            }
            "expect_frames" => {
                let max = num(0).unwrap_or(0.0) as u64;
                let n = self.frames - self.mark;
                self.check(cmd, n <= max, || format!("{n} frames since mark, at most {max}"));
            }
            "expect_resize" | "expect_no_resize" => {
                let want = cmd == "expect_resize";
                let got = self.edge_press;
                self.check(cmd, got == want, || format!("last left press edge={got}"));
            }
            "expect_exit" => {
                self.settle(3);
                let e = self.cx.exit;
                self.check(cmd, e, || "the app did not ask to exit".into());
            }
            "print" => {
                let k = args.first().copied().unwrap_or("route");
                let v = self.query(k);
                println!("{k} = {v}");
            }
            "rss" | "expect_rss" => {
                let status = std::fs::read_to_string("/proc/self/status").unwrap_or_default();
                let field = |name: &str| status.lines().find(|l| l.starts_with(name)).and_then(|l| l.split_whitespace().nth(1)?.parse::<u64>().ok()).unwrap_or(0);
                let kb = field("VmRSS:");
                if cmd == "rss" {
                    println!("rss = {:.1} MB (peak {:.1} MB)", kb as f64 / 1024.0, field("VmHWM:") as f64 / 1024.0);
                } else {
                    let max = num(0).unwrap_or(0.0) as f64;
                    self.check(cmd, (kb as f64 / 1024.0) <= max, || format!("rss {:.1} MB above {max}", kb as f64 / 1024.0));
                }
            }
            "stat" => println!("frames={} events={} (total)", self.frames, self.events),
            "echo" => println!("{rest}"),
            other => self.fail(other, "unknown command".into()),
        }
    }
}
