//! tana-kit: a tiny CPU-rendered UI toolkit (winit + softbuffer + ab_glyph + zune-jpeg).
//!
//! Logical-pixel API over a physical-pixel buffer. Immediate mode: the app paints everything on
//! `App::paint`, registers hit rectangles while painting, and asks for a redraw when state
//! changes. Nothing runs (no timers, no polling) while idle.

// Style lints of the older kit code (long painter signatures, nested ifs in the text engine).
#![allow(clippy::too_many_arguments, clippy::collapsible_if, clippy::chunks_exact_to_as_chunks, clippy::large_enum_variant, clippy::int_plus_one, clippy::let_and_return)]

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
pub use icons::{Icon, Mask, icon};
pub use image::{Image, ImageCache, Pixels, Source};
pub use m3::{FieldKind, FieldOpts, ListItem, ListResponse, Trailing};
pub use paint::{Color, Painter, Rect, resize_cover};
pub use text::{Text, TextStyle, Weight};
pub use tokens::{Palette, Ty, shape, state, ty};
pub use ui::{Align, Button, ButtonSize, ButtonStyle, ButtonVariant, Flow, Grid, HScroll, MenuItem, MenuResult, Motion, Response, Ui, UiState};
pub use widgets::{FieldAction, FieldStyle, Hits, Id, Scroll, TextField, Tooltip, TooltipStyle};
