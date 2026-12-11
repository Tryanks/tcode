use std::borrow::Cow;

use gpui::{AssetSource, Result, SharedString};
#[cfg(not(any(target_vendor = "apple", target_os = "windows")))]
pub const DM_SANS: &[u8] = include_bytes!("../../../assets/fonts/DMSans[wght].ttf");
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const LILEX_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/lilex/Lilex-Regular.ttf");
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const LILEX_BOLD: &[u8] = include_bytes!("../../../assets/fonts/lilex/Lilex-Bold.ttf");
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const LILEX_ITALIC: &[u8] = include_bytes!("../../../assets/fonts/lilex/Lilex-Italic.ttf");
#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const LILEX_BOLD_ITALIC: &[u8] =
    include_bytes!("../../../assets/fonts/lilex/Lilex-BoldItalic.ttf");
#[cfg(target_os = "ios")]
pub const NOTO_SANS_SC: &[u8] =
    include_bytes!("../../../assets/fonts/noto-sans-sc/NotoSansSC-GB2312.otf");
#[cfg(target_family = "wasm")]
pub const TERMINAL_SYMBOLS: &[u8] =
    include_bytes!("../../../assets/fonts/nerd-symbols/TcodeTerminalSymbols.ttf");

macro_rules! include_icons {
    ($($name:literal),* $(,)?) => {
        &[
            $(
                (
                    concat!("icons/", $name, ".svg"),
                    include_bytes!(concat!("../../../assets/icons/", $name, ".svg")),
                ),
            )*
        ]
    };
}

const EXTRA_ICONS: &[(&str, &[u8])] = include_icons![
    "message-square",
    "image",
    "folder-plus",
    "box",
    "forgejo",
    "gitlab",
    "bitbucket",
    "azure-devops",
    "ruler",
    "download",
    "git-branch",
    "openai",
    "claude",
    "pi",
    "opencode",
    "cursor",
    "grok",
    "antigravity",
    "wrench",
    "sparkles",
    "zap",
    "zap-filled",
    "zaps-filled",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        if let Some((_, bytes)) = EXTRA_ICONS.iter().find(|(name, _)| *name == path) {
            return Ok(Some(Cow::Borrowed(bytes)));
        }
        Ok(embedded_component_icon(path).map(Cow::Borrowed))
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut paths = COMPONENT_ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| SharedString::from(*name))
            .collect::<Vec<_>>();
        for (name, _) in EXTRA_ICONS {
            if name.starts_with(path) {
                paths.push((*name).into());
            }
        }
        Ok(paths)
    }
}

include!(concat!(env!("OUT_DIR"), "/component_icons.rs"));

fn embedded_component_icon(path: &str) -> Option<&'static [u8]> {
    COMPONENT_ICONS
        .iter()
        .find_map(|(name, bytes)| (*name == path).then_some(*bytes))
}
