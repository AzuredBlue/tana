//! tana-kit: a tiny CPU-rendered UI toolkit (winit + softbuffer + ab_glyph + zune-jpeg).
//!
//! Logical-pixel API over a physical-pixel buffer. Immediate mode: the app paints everything on
//! `App::paint`, registers hit rectangles while painting, and asks for a redraw when state
//! changes. Nothing runs (no timers, no polling) while idle.

// Style lints: long painter signatures, nested ifs in the text engine.
#![allow(clippy::too_many_arguments, clippy::collapsible_if, clippy::chunks_exact_to_as_chunks, clippy::large_enum_variant, clippy::int_plus_one)]

pub mod app;
pub mod clipboard;
pub mod components;
pub mod hct;
pub mod icons;
pub mod image;
pub mod m3;
pub mod paint;
pub mod png;
mod readahead;
pub mod text;
pub mod tokens;
pub mod ui;
pub mod widgets;

pub use app::{App, Cursor, Cx, Event, ImeEvent, Key, KeyEvent, Mods, MouseButton, Proxy, WindowOpts, run, tune_malloc};
pub use components::{Chip, ChipKind, ChipResponse, DialogResult, DialogSpec, GroupButton, GroupItem, IconButton, IconVariant, IconWidth, SheetFrame, SnackTone, Tab, TabKind};
pub use hct::{Accents, Variant};
pub use icons::Icon;
pub use image::{Image, ImageCache, Source};
pub use m3::{FieldOpts, ListItem, Trailing};
pub use paint::{Color, Painter, Rect};
pub use text::{Text, TextStyle, Weight};
pub use tokens::{Palette, Ty, shape, ty};
pub use ui::{Align, Button, ButtonSize, ButtonVariant, Grid, HScroll, MenuItem, MenuResult, Motion, Response, Ui, UiState};
pub use widgets::{FieldAction, Scroll, TextField};
