//! Throwaway demo for tana-kit (will be replaced by the real app).

use std::path::PathBuf;
use std::time::Duration;

use tana_kit::*;

const BG: Color = Color::rgb(0x0F1118);
const BAR: Color = Color::rgb(0x141720);
const SURFACE: Color = Color::rgb(0x1A1E29);
const BORDER: Color = Color::rgb(0x2A2F3D);
const FG: Color = Color::rgb(0xEEF0F6);
const DIM: Color = Color::rgb(0xA6A7AD);
const HOVER: Color = Color::rgb(0xB8C8FF);

const TITLE_H: f32 = 36.0;
const TOOL_H: f32 = 48.0;
const CW: f32 = 180.0;
const CH: f32 = 270.0;
const GAP_X: f32 = 24.0;
const GAP_Y: f32 = 24.0;
const TEXT_H: f32 = 44.0;
const PAD: f32 = 32.0;
const N_CARDS: usize = 60;

const ID_MIN: Id = 1;
const ID_MAX: Id = 2;
const ID_CLOSE: Id = 3;
const ID_DRAG: Id = 4;
const ID_FIELD: Id = 5;
const ID_GEAR: Id = 6;
const ID_BAR: Id = 7;
const ID_CARD: Id = 100;

const TOK_AUTO: u64 = 1000;
const TOK_TIP: u32 = 7;

const TITLES: [&str; 10] = [
    "Sousou no Frieren",
    "Dungeon Meshi",
    "Kusuriya no Hitorigoto",
    "葬送のフリーレン",
    "Shingeki no Kyojin: The Final Season Part 2",
    "Bocchi the Rock!",
    "Oshi no Ko",
    "Spy x Family Season 2",
    "Tensei shitara Slime Datta Ken 3rd Season",
    "Cowboy Bebop",
];

struct Demo {
    hits: Hits,
    scroll: Scroll,
    field: TextField,
    focus: bool,
    tip: Tooltip,
    cache: Option<ImageCache>,
    files: Vec<PathBuf>,
    gear: Rect,
    field_rect: Rect,
    auto: bool,
    auto_n: u32,
}

fn field_style() -> FieldStyle {
    FieldStyle {
        text: TextStyle::new(Weight::Regular, 14.0),
        color: FG,
        placeholder: DIM,
        selection: Color::rgba(0x7B93FF, 0x60),
        caret: FG,
        bg: SURFACE,
        border: BORDER,
        border_focus: Color::rgb(0x7B93FF),
        radius: 8.0,
        pad: 12.0,
    }
}

impl App for Demo {
    type Msg = ();

    fn init(&mut self, cx: &mut Cx<()>) {
        let dir = PathBuf::from(std::env::var("HOME").unwrap_or_default()).join(".cache/tana/posters");
        if let Ok(rd) = std::fs::read_dir(&dir) {
            self.files = rd.filter_map(|e| e.ok()).map(|e| e.path()).filter(|p| p.extension().is_some_and(|e| e == "jpg")).collect();
            self.files.sort();
        }
        self.cache = Some(ImageCache::new(24 << 20, cx.proxy().waker()));
        if self.auto {
            cx.after(Duration::from_millis(400), TOK_AUTO);
        }
    }

    fn event(&mut self, cx: &mut Cx<()>, ev: Event<()>) {
        match ev {
            Event::MouseMove { x, y } => {
                let mut redraw = self.hits.mouse_move(x, y);
                let fs = field_style();
                if self.field.mouse_drag(&mut cx.text, self.field_rect, &fs, x) {
                    redraw = true;
                }
                let bar = Scroll::track(self.viewport(cx));
                if self.scroll.mouse_move(y, bar) {
                    redraw = true;
                }
                let h = self.hits.hover();
                cx.set_cursor(match h {
                    Some(ID_FIELD) => Cursor::Text,
                    Some(ID_MIN | ID_MAX | ID_CLOSE | ID_GEAR) => Cursor::Pointer,
                    Some(i) if i >= ID_CARD => Cursor::Pointer,
                    _ => Cursor::Default,
                });
                redraw |= self.tip.hover(cx, h.filter(|&i| i == ID_GEAR || i == ID_MAX));
                if redraw {
                    cx.request_redraw();
                }
            }
            Event::MouseLeave => {
                self.hits.leave();
                self.tip.hover(cx, None);
                cx.request_redraw();
            }
            Event::MouseDown { x, y, count, .. } => {
                self.tip.hide();
                let id = self.hits.down(x, y);
                let bar = Scroll::track(self.viewport(cx));
                if self.scroll.mouse_down(x, y, bar) {
                    cx.request_redraw();
                    return;
                }
                match id {
                    Some(ID_FIELD) => {
                        self.focus = true;
                        cx.set_ime_allowed(true);
                        let fs = field_style();
                        let shift = cx.mods().shift;
                        self.field.mouse_down(&mut cx.text, self.field_rect, &fs, x, shift, count);
                    }
                    Some(ID_DRAG) => {
                        self.focus = false;
                        if count == 2 {
                            cx.toggle_maximize();
                        } else {
                            cx.drag_window();
                        }
                    }
                    _ => {
                        if self.focus {
                            self.focus = false;
                            cx.set_ime_allowed(false);
                        }
                    }
                }
                cx.request_redraw();
            }
            Event::MouseUp { x, y, .. } => {
                self.field.mouse_up();
                self.scroll.mouse_up();
                match self.hits.up(x, y) {
                    Some(ID_MIN) => cx.minimize(),
                    Some(ID_MAX) => cx.toggle_maximize(),
                    Some(ID_CLOSE) => cx.exit(),
                    _ => {}
                }
                cx.request_redraw();
            }
            Event::KeyDown(k) => {
                if self.focus {
                    match self.field.key(&k) {
                        FieldAction::Changed => cx.request_redraw(),
                        FieldAction::Escape | FieldAction::Submit => {
                            self.focus = false;
                            cx.set_ime_allowed(false);
                            cx.request_redraw();
                        }
                        FieldAction::None => {}
                    }
                } else if k.key == Key::Char('q') && k.mods.ctrl {
                    cx.exit();
                }
            }
            Event::Ime(i) => {
                if self.focus && self.field.ime(&i) {
                    cx.request_redraw();
                }
            }
            Event::Scroll { dy, .. } => {
                if self.scroll.by(dy) {
                    cx.request_redraw();
                }
            }
            Event::Wake => {
                if let Some(c) = &mut self.cache {
                    let k = c.poll();
                    if !k.is_empty() {
                        cx.request_redraw();
                    }
                }
            }
            Event::Timer(t) => {
                if t == TOK_AUTO {
                    self.auto_n += 1;
                    let n = self.auto_n;
                    let dir = if n < 60 { 18.0 } else { -18.0 };
                    self.scroll.by(dir);
                    let (x, y) = (100.0 + (n * 37 % 1000) as f32, 120.0 + (n * 53 % 600) as f32);
                    self.hits.mouse_move(x, y);
                    cx.request_redraw();
                    if n < 120 {
                        cx.after(Duration::from_millis(16), TOK_AUTO);
                    }
                } else if self.tip.on_timer(t) {
                    cx.request_redraw();
                }
            }
            Event::Resized { .. } | Event::ScaleChanged(_) => cx.request_redraw(),
            Event::CloseRequested => cx.exit(),
            _ => {}
        }
    }

    fn paint(&mut self, cx: &mut Cx<()>, p: &mut Painter) {
        let (w, h) = p.size();
        let scale = p.scale();
        p.clear(BG);
        self.hits.begin();
        let maxi = cx.is_maximized();
        let text = &mut cx.text;

        // ---- grid (painted first, chrome on top) ----
        let view = Rect::new(0.0, TITLE_H + TOOL_H, w, h - TITLE_H - TOOL_H);
        let cols = (((w - 2.0 * PAD + GAP_X) / (CW + GAP_X)) as usize).max(1);
        let rows = N_CARDS.div_ceil(cols);
        let row_h = CH + TEXT_H + GAP_Y;
        self.scroll.set_metrics(rows as f32 * row_h + 16.0, view.h);
        p.push_clip(view);
        let title_st = TextStyle::new(Weight::Medium, 14.0);
        let sub_st = TextStyle::new(Weight::Regular, 12.0);
        let (iw, ih) = ((CW * scale).round() as u32, (CH * scale).round() as u32);
        for i in 0..N_CARDS {
            let (c, r) = (i % cols, i / cols);
            let x = PAD + c as f32 * (CW + GAP_X);
            let y = view.y + 16.0 + r as f32 * row_h - self.scroll.offset;
            if y + row_h < view.y || y > view.bottom() {
                continue;
            }
            let card = Rect::new(x, y, CW, CH);
            let k = i % self.files.len().max(1);
            let mut drawn = false;
            if let (Some(cache), Some(f)) = (&mut self.cache, self.files.get(k)) {
                if let Some(img) = cache.get(k as u64) {
                    p.draw_image(&img, card, 6.0, 1.0, false);
                    drawn = true;
                } else {
                    cache.request(k as u64, Source::File(f.clone()), iw, ih);
                }
            }
            if !drawn {
                p.fill_rounded_rect(card, 6.0, SURFACE);
            }
            let id = ID_CARD + i as u32;
            self.hits.add_clipped(Rect::new(x, y, CW, CH + TEXT_H), view, id);
            let hov = self.hits.is_hover(id);
            if hov {
                p.fill_rounded_rect(card, 6.0, Color::rgba(0x000000, 0x66));
                let c = Rect::new(x + CW / 2.0 - 24.0, y + CH / 2.0 - 24.0, 48.0, 48.0);
                p.fill_rounded_rect(c, 24.0, Color::rgba(0xFFFFFF, 0x30));
                p.draw_mask(&icon(Icon::Play, 24, scale), c, FG);
            }
            p.stroke_rounded_rect(card, 6.0, Color::rgba(0xFFFFFF, 0x14));
            let col = if hov { HOVER } else { FG };
            let b = text.baseline_in(y + CH + 8.0, 20.0, &title_st);
            text.draw_ellipsis(p, TITLES[i % TITLES.len()], x, b, CW, &title_st, col);
            let b2 = text.baseline_in(y + CH + 28.0, 16.0, &sub_st);
            text.draw(p, &format!("{} / 12", 1 + i % 12), x, b2, &sub_st, DIM);
        }
        p.pop_clip();
        let track = Scroll::track(view);
        self.hits.add(track, ID_BAR);
        self.scroll.draw_scrollbar(p, track, Color::rgba(0xFFFFFF, 0x40));

        // ---- title bar ----
        p.fill_rect(Rect::new(0.0, 0.0, w, TITLE_H), BAR);
        p.hline(0.0, w, TITLE_H - 1.0, BORDER);
        self.hits.add(Rect::new(0.0, 0.0, w - 138.0, TITLE_H), ID_DRAG);
        let tb = text.baseline_in(0.0, TITLE_H, &TextStyle::new(Weight::SemiBold, 14.0));
        text.draw(p, "tana", 14.0, tb, &TextStyle::new(Weight::SemiBold, 14.0), FG);
        for (n, (id, ic)) in [
            (ID_MIN, Icon::WinMinimize),
            (ID_MAX, if maxi { Icon::WinRestore } else { Icon::WinMaximize }),
            (ID_CLOSE, Icon::Close),
        ]
        .into_iter()
        .enumerate()
        {
            let r = Rect::new(w - 46.0 * (3 - n) as f32, 0.0, 46.0, TITLE_H);
            self.hits.add(r, id);
            if self.hits.is_hover(id) {
                p.fill_rect(r, if id == ID_CLOSE { Color::rgb(0xE5484D) } else { Color::rgba(0xFFFFFF, 0x18) });
            }
            p.draw_mask(&icon(ic, 16, scale), r, FG);
        }

        // ---- toolbar ----
        let ty = TITLE_H;
        p.fill_rect(Rect::new(0.0, ty, w, TOOL_H), BG);
        p.hline(0.0, w, ty + TOOL_H - 1.0, BORDER);
        self.field_rect = Rect::new(PAD, ty + 8.0, 360.0, 32.0);
        self.hits.add(self.field_rect, ID_FIELD);
        self.field.placeholder = "Search your shelf".into();
        let fs = field_style();
        self.field.draw(p, text, self.field_rect, &fs, self.focus);
        p.draw_mask(&icon(Icon::Search, 16, scale), Rect::new(self.field_rect.right() - 30.0, self.field_rect.y, 24.0, 32.0), DIM);
        self.gear = Rect::new(w - PAD - 32.0, ty + 8.0, 32.0, 32.0);
        self.hits.add(self.gear, ID_GEAR);
        if self.hits.is_hover(ID_GEAR) {
            p.fill_rounded_rect(self.gear, 8.0, Color::rgba(0xFFFFFF, 0x18));
        }
        p.draw_mask(&icon(Icon::Gear, 20, scale), self.gear, FG);
        let sub = TextStyle::new(Weight::Regular, 13.0);
        let label = format!("{N_CARDS} titles");
        let lw = text.measure(&label, &sub);
        let lb = text.baseline_in(ty, TOOL_H, &sub);
        text.draw(p, &label, self.gear.x - 16.0 - lw, lb, &sub, DIM);

        // ---- tooltip ----
        if let Some(id) = self.tip.visible() {
            let anchor = if id == ID_GEAR { self.gear } else { Rect::new(w - 92.0, 0.0, 46.0, TITLE_H) };
            let st = TooltipStyle { text: TextStyle::new(Weight::Regular, 12.0), color: FG, bg: Color::rgb(0x23283A), border: BORDER };
            self.tip.draw(p, text, anchor, if id == ID_GEAR { "Settings" } else { "Maximise" }, &st);
        }

        if self.focus {
            cx.set_ime_area(self.field.caret_rect());
        }
        if self.hits.refresh() {
            cx.request_redraw();
        }
    }
}

fn main() {
    let app = Demo {
        hits: Hits::new(),
        scroll: Scroll::default(),
        field: TextField::new(""),
        focus: false,
        tip: Tooltip::new(TOK_TIP),
        cache: None,
        files: Vec::new(),
        gear: Rect::default(),
        field_rect: Rect::default(),
        auto: std::env::var_os("SPIKE_AUTOSCROLL").is_some_and(|v| v == "1"),
        auto_n: 0,
    };
    run(app, WindowOpts { title: "tana".into(), size: (1280.0, 800.0), min_size: (720.0, 480.0), ..Default::default() });
}

impl Demo {
    fn viewport(&self, cx: &Cx<()>) -> Rect {
        let (w, h) = cx.size();
        Rect::new(0.0, TITLE_H + TOOL_H, w, h - TITLE_H - TOOL_H)
    }
}
