//! Renders every kit component (rest, hover, pressed, selected) into PNGs, headless:
//! `cargo run --release -p tana --example gallery -- OUT_DIR`. Not part of the app.

#[path = "../src/theme.rs"]
#[allow(dead_code)]
mod theme;

use tana_kit::ui::id;
use tana_kit::*;
use theme::*;

struct Rig {
    ui: UiState,
    tx: Text,
    buf: Vec<u32>,
    w: usize,
    h: usize,
    field: TextField,
    field2: TextField,
    field3: TextField,
    search: TextField,
}

fn draw(ui: &mut Ui, f: &mut TextField, f2: &mut TextField, f3: &mut TextField, search: &mut TextField, snack_key: u32) {
    let pal = ui.pal;
    let label = |ui: &mut Ui, x: f32, y: f32, s: &str| {
        ui.text(Rect::new(x, y, 300.0, 16.0), s, &ty::LABEL_MEDIUM.s, pal.on_surface_variant, Align::Left);
    };
    let mut y = 16.0;

    // buttons: variants x sizes
    label(ui, 24.0, y, "Buttons: filled, tonal, outlined, text, elevated at XS, S, M");
    y += 20.0;
    for (si, size) in [ButtonSize::XS, ButtonSize::S, ButtonSize::M].into_iter().enumerate() {
        let mut x = 24.0;
        for (vi, v) in [ButtonVariant::Filled, ButtonVariant::Tonal, ButtonVariant::Outlined, ButtonVariant::Text, ButtonVariant::Elevated].into_iter().enumerate() {
            let b = Button::new(id("g-btn", (si * 10 + vi) as u32), "Label").icon(Icon::Play).variant(v).size(size);
            let w = b.width(ui);
            b.show(ui, Rect::new(x, y, w, size.spec().height));
            x += w + 12.0;
        }
        y += size.spec().height + 12.0;
    }
    // toggles, disabled, large
    let mut x = 24.0;
    for (i, on) in [false, true].into_iter().enumerate() {
        let b = Button::new(id("g-tog", i as u32), if on { "Selected" } else { "Toggle" }).variant(ButtonVariant::Tonal).size(ButtonSize::S).toggle(on);
        let w = b.width(ui);
        b.show(ui, Rect::new(x, y, w, 40.0));
        x += w + 12.0;
    }
    for (i, v) in [ButtonVariant::Filled, ButtonVariant::Outlined].into_iter().enumerate() {
        let b = Button::new(id("g-dis", i as u32), "Disabled").variant(v).size(ButtonSize::S).enabled(false);
        let w = b.width(ui);
        b.show(ui, Rect::new(x, y, w, 40.0));
        x += w + 12.0;
    }
    let b = Button::new(id("g-l", 0), "Large").icon(Icon::Play).variant(ButtonVariant::Filled).size(ButtonSize::L);
    let w = b.width(ui);
    let _ = x;
    y += 40.0 + 16.0;
    b.show(ui, Rect::new(24.0, y, w, 96.0));
    y += 96.0 + 24.0;

    // icon buttons
    label(ui, 24.0, y, "Icon buttons: standard, filled, tonal, outlined; toggles");
    y += 20.0;
    let mut x = 24.0;
    for (i, v) in [IconVariant::Standard, IconVariant::Filled, IconVariant::Tonal, IconVariant::Outlined].into_iter().enumerate() {
        for (j, on) in [None, Some(false), Some(true)].into_iter().enumerate() {
            let mut b = IconButton::new(id("g-ib", (i * 10 + j) as u32), Icon::Gear).variant(v).size(ButtonSize::S);
            if let Some(o) = on {
                b = b.toggle(o);
            }
            b.show_at(ui, x, y);
            x += 48.0;
        }
        x += 12.0;
    }
    y += 56.0;

    // button groups
    label(ui, 24.0, y, "Button groups: connected, standard");
    y += 20.0;
    let items = [GroupItem::new("Day"), GroupItem::new("Week"), GroupItem::new("Month")];
    let (_, gw) = ui.button_group(1, 24.0, y, ButtonSize::S, true, &items, Some(1));
    ui.button_group(2, 24.0 + gw + 32.0, y, ButtonSize::S, false, &items, Some(0));
    y += 56.0;

    // tabs
    label(ui, 24.0, y, "Tabs: primary, secondary");
    y += 20.0;
    let tabs = [Tab::new("Home"), Tab::new("Seasonal"), Tab::new("Movies")];
    ui.tabs(1, Rect::new(24.0, y, 420.0, 48.0), TabKind::Primary, &tabs, 1);
    y += 56.0;
    ui.tabs(2, Rect::new(24.0, y, 420.0, 48.0), TabKind::Secondary, &tabs, 0);
    y += 64.0;

    // search, chips
    label(ui, 24.0, y, "Search bar, chips (assist, filter, input, suggestion)");
    y += 20.0;
    ui.search_bar(id("g-search", 0), Rect::new(24.0, y, 360.0, 56.0), search);
    y += 72.0;
    let mut x = 24.0;
    let chips = [
        Chip::new(id("g-c", 0), "Assist", ChipKind::Assist).icon(Icon::Play),
        Chip::new(id("g-c", 1), "Filter", ChipKind::Filter),
        Chip::new(id("g-c", 2), "Selected", ChipKind::Filter).selected(true),
        Chip::new(id("g-c", 3), "Input", ChipKind::Input).icon(Icon::Folder),
        Chip::new(id("g-c", 4), "Suggestion", ChipKind::Suggestion),
        Chip::new(id("g-c", 5), "Elevated", ChipKind::Assist).elevated(true),
    ];
    for c in chips {
        let w = c.width(ui);
        c.show(ui, Rect::new(x, y, w, 32.0));
        x += w + 8.0;
    }
    y += 48.0;

    // second column
    let cx = 720.0;
    let mut cy = 16.0;
    label(ui, cx, cy, "Switch, checkbox, radio");
    cy += 20.0;
    ui.switch(id("g-sw", 0), Rect::new(cx, cy, 52.0, 32.0), false);
    ui.switch(id("g-sw", 1), Rect::new(cx + 64.0, cy, 52.0, 32.0), true);
    ui.checkbox(id("g-cb", 0), Rect::new(cx + 140.0, cy - 4.0, 40.0, 40.0), false);
    ui.checkbox(id("g-cb", 1), Rect::new(cx + 188.0, cy - 4.0, 40.0, 40.0), true);
    ui.radio(id("g-rd", 0), Rect::new(cx + 248.0, cy - 4.0, 40.0, 40.0), false);
    ui.radio(id("g-rd", 1), Rect::new(cx + 296.0, cy - 4.0, 40.0, 40.0), true);
    cy += 52.0;

    label(ui, cx, cy, "Progress and loading");
    cy += 24.0;
    ui.linear_progress(cx, cy, 200.0, Some(0.4), false);
    ui.linear_progress(cx + 230.0, cy - 3.0, 200.0, Some(0.6), true);
    cy += 20.0;
    ui.linear_progress(cx, cy, 200.0, None, false);
    cy += 16.0;
    ui.circular_progress(cx + 24.0, cy + 28.0, false, Some(0.7));
    ui.circular_progress(cx + 84.0, cy + 28.0, false, None);
    ui.loading_indicator(cx + 160.0, cy + 28.0, false);
    ui.loading_indicator(cx + 230.0, cy + 28.0, true);
    cy += 72.0;

    label(ui, cx, cy, "Text fields: filled, outlined (empty, filled, error)");
    cy += 20.0;
    ui.text_field_m3(id("g-tf", 0), Rect::new(cx, cy, 280.0, 56.0), f, &FieldOpts::new(FieldKind::Filled, "Filled").ground(pal.surface));
    ui.text_field_m3(id("g-tf", 1), Rect::new(cx + 300.0, cy, 280.0, 56.0), f2, &FieldOpts::new(FieldKind::Outlined, "Outlined").ground(pal.surface));
    cy += 80.0;
    ui.text_field_m3(id("g-tf", 2), Rect::new(cx, cy, 280.0, 56.0), f3, &FieldOpts::new(FieldKind::Outlined, "Username").error(Some("No AniList user with that name")).ground(pal.surface).leading(Icon::Search));
    cy += 84.0;

    label(ui, cx, cy, "List items, menu");
    cy += 20.0;
    ui.list_item(Rect::new(cx, cy, 300.0, 56.0), ListItem::new(id("g-l", 10), "One line item").leading(Icon::Folder));
    ui.list_item(Rect::new(cx, cy + 56.0, 300.0, 72.0), ListItem::new(id("g-l", 11), "Selected two line").supporting("Supporting text").selected(true).trailing(Trailing::Check));
    ui.list_item(Rect::new(cx, cy + 128.0, 300.0, 56.0), ListItem::new(id("g-l", 12), "With switch").trailing(Trailing::Switch(true)));
    let _ = ui.menu("g-menu", Rect::new(cx + 500.0, cy - 8.0, 40.0, 40.0), 220.0, &[MenuItem::new("Show settings").icon(Icon::Sliders), MenuItem::new("Open folder").icon(Icon::Folder).selected(true), MenuItem::new("Disabled").enabled(false)]);
    cy += 200.0;

    // snackbars, dialog-ish things at the bottom
    let _ = ui.snackbar(snack_key, 24.0, y + 64.0, "Marked episodes 1 to 6 watched", Some("Undo"), SnackTone::Normal, 420.0);
    let _ = ui.snackbar(snack_key + 1, 24.0, y + 64.0 + 56.0, "Couldn't reach AniList. Showing your last sync.", None, SnackTone::Error, 520.0);
    let _ = cy;
}

fn main() {
    let out = std::env::args().nth(1).expect("usage: gallery OUT_DIR");
    let (w, h) = (1340usize, 1000usize);
    let mut r = Rig {
        ui: UiState::new(palette()),
        tx: Text::new(1.0),
        buf: vec![0; w * h],
        w,
        h,
        field: TextField::new(""),
        field2: TextField::new(""),
        field3: TextField::new(""),
        search: TextField::new("Filter"),
    };
    r.field2.set_text("fixture-user");
    r.field3.set_text("nobody");
    r.ui.set_dt(1.0 / 60.0);
    let shot = |r: &mut Rig, name: &str, frames: usize, dialog: bool| {
        for _ in 0..frames {
            r.buf.fill(SURFACE.0);
            let mut p = Painter::new(&mut r.buf, r.w, r.h, 1.0);
            let (f1, f2, f3, s) = (&mut r.field, &mut r.field2, &mut r.field3, &mut r.search);
            r.ui.frame((r.w as f32, r.h as f32), 1.0, &mut p, &mut r.tx, |ui| {
                draw(ui, f1, f2, f3, s, 0x6000);
                if dialog {
                    let spec = DialogSpec { icon: Some(Icon::Reset), title: "Reset progress?", body: "This marks every episode of this show as not watched. It does not delete any file.", actions: &["Cancel", "Reset"] };
                    ui.dialog(7, &spec);
                }
            });
        }
        std::fs::write(format!("{out}/{name}.png"), png::encode(r.w as u32, r.h as u32, &r.buf)).unwrap();
    };
    shot(&mut r, "rest", 90, false);
    // hover the first filled button, then press it
    r.ui.feed::<()>(&Event::MouseMove { x: 60.0, y: 40.0 }, false);
    shot(&mut r, "hover", 60, false);
    r.ui.feed::<()>(&Event::MouseDown { button: MouseButton::Left, x: 60.0, y: 40.0, count: 1 }, false);
    shot(&mut r, "pressed", 12, false);
    r.ui.feed::<()>(&Event::MouseUp { button: MouseButton::Left, x: 60.0, y: 40.0 }, false);
    r.ui.feed::<()>(&Event::MouseMove { x: 5.0, y: 890.0 }, false);
    shot(&mut r, "dialog", 60, true);
}
