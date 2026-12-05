//! Embedded assets: icons (`svg().path("icons/play.svg")`) and the fonts.

use std::borrow::Cow;

use anyhow::Result;
use gpui::{AssetSource, SharedString};

const ICONS: &[(&str, &[u8])] = &[
    ("icons/play.svg", include_bytes!("../assets/icons/play.svg")),
    ("icons/gear.svg", include_bytes!("../assets/icons/gear.svg")),
    ("icons/check.svg", include_bytes!("../assets/icons/check.svg")),
    ("icons/chevron-left.svg", include_bytes!("../assets/icons/chevron-left.svg")),
    ("icons/refresh.svg", include_bytes!("../assets/icons/refresh.svg")),
    ("icons/folder.svg", include_bytes!("../assets/icons/folder.svg")),
    ("icons/search.svg", include_bytes!("../assets/icons/search.svg")),
    ("icons/close.svg", include_bytes!("../assets/icons/close.svg")),
    ("icons/plus.svg", include_bytes!("../assets/icons/plus.svg")),
    ("icons/minus.svg", include_bytes!("../assets/icons/minus.svg")),
    ("icons/external-link.svg", include_bytes!("../assets/icons/external-link.svg")),
    ("icons/unlink.svg", include_bytes!("../assets/icons/unlink.svg")),
    ("icons/link.svg", include_bytes!("../assets/icons/link.svg")),
    ("icons/reset.svg", include_bytes!("../assets/icons/reset.svg")),
    ("icons/more.svg", include_bytes!("../assets/icons/more.svg")),
    ("icons/list.svg", include_bytes!("../assets/icons/list.svg")),
    ("icons/sliders.svg", include_bytes!("../assets/icons/sliders.svg")),
    ("icons/check-all.svg", include_bytes!("../assets/icons/check-all.svg")),
    ("icons/chevron-down.svg", include_bytes!("../assets/icons/chevron-down.svg")),
    ("icons/chevron-up.svg", include_bytes!("../assets/icons/chevron-up.svg")),
    ("icons/win-minimize.svg", include_bytes!("../assets/icons/win-minimize.svg")),
    ("icons/win-maximize.svg", include_bytes!("../assets/icons/win-maximize.svg")),
    ("icons/win-restore.svg", include_bytes!("../assets/icons/win-restore.svg")),
];

pub const ICON_PLAY: &str = "icons/play.svg";
pub const ICON_GEAR: &str = "icons/gear.svg";
pub const ICON_CHECK: &str = "icons/check.svg";
pub const ICON_CHEVRON_LEFT: &str = "icons/chevron-left.svg";
pub const ICON_REFRESH: &str = "icons/refresh.svg";
pub const ICON_FOLDER: &str = "icons/folder.svg";
pub const ICON_SEARCH: &str = "icons/search.svg";
pub const ICON_CLOSE: &str = "icons/close.svg";
pub const ICON_PLUS: &str = "icons/plus.svg";
pub const ICON_MINUS: &str = "icons/minus.svg";
pub const ICON_EXTERNAL_LINK: &str = "icons/external-link.svg";
pub const ICON_UNLINK: &str = "icons/unlink.svg";
pub const ICON_LINK: &str = "icons/link.svg";
pub const ICON_RESET: &str = "icons/reset.svg";
pub const ICON_MORE: &str = "icons/more.svg";
pub const ICON_LIST: &str = "icons/list.svg";
pub const ICON_SLIDERS: &str = "icons/sliders.svg";
pub const ICON_CHECK_ALL: &str = "icons/check-all.svg";
pub const ICON_CHEVRON_DOWN: &str = "icons/chevron-down.svg";
pub const ICON_CHEVRON_UP: &str = "icons/chevron-up.svg";
pub const ICON_WIN_MINIMIZE: &str = "icons/win-minimize.svg";
pub const ICON_WIN_MAXIMIZE: &str = "icons/win-maximize.svg";
pub const ICON_WIN_RESTORE: &str = "icons/win-restore.svg";

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        Ok(ICONS.iter().find(|(p, _)| *p == path).map(|(_, data)| Cow::Borrowed(*data)))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        Ok(ICONS
            .iter()
            .filter(|(p, _)| p.starts_with(path))
            .map(|(p, _)| SharedString::from(*p))
            .collect())
    }
}

/// Registers the embedded Inter weights with the text system.
pub fn register_fonts(cx: &gpui::App) {
    let fonts: Vec<Cow<'static, [u8]>> = vec![
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Regular.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Medium.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-SemiBold.ttf")),
        Cow::Borrowed(include_bytes!("../assets/fonts/Inter-Bold.ttf")),
    ];
    if let Err(err) = cx.text_system().add_fonts(fonts) {
        log::error!("could not register fonts: {err}");
    }
}
