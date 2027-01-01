pub fn bundled_fonts() -> std::io::Result<Vec<fuju::Typeface>> {
    [
        DM_SANS,
        LILEX_REGULAR,
        LILEX_BOLD,
        LILEX_ITALIC,
        LILEX_BOLD_ITALIC,
    ]
    .into_iter()
    .map(fuju::Typeface::parse)
    .collect()
}

pub const DM_SANS: &[u8] = include_bytes!("../../../assets/fonts/DMSans[wght].ttf");
pub const LILEX_REGULAR: &[u8] = include_bytes!("../../../assets/fonts/lilex/Lilex-Regular.ttf");
pub const LILEX_BOLD: &[u8] = include_bytes!("../../../assets/fonts/lilex/Lilex-Bold.ttf");
pub const LILEX_ITALIC: &[u8] = include_bytes!("../../../assets/fonts/lilex/Lilex-Italic.ttf");
pub const LILEX_BOLD_ITALIC: &[u8] =
    include_bytes!("../../../assets/fonts/lilex/Lilex-BoldItalic.ttf");
#[cfg(target_os = "ios")]
pub const NOTO_SANS_SC: &[u8] =
    include_bytes!("../../../assets/fonts/noto-sans-sc/NotoSansSC-GB2312.otf");

#[cfg(feature = "browser")]
pub mod noto {
    pub const SANS: &[u8] = include_bytes!("../../../assets/fonts/noto-sans/NotoSans-Regular.ttf");
    pub const SANS_SC: &[u8] =
        include_bytes!("../../../assets/fonts/noto-sans/NotoSansSC-Regular.otf");
    pub const SANS_JP: &[u8] =
        include_bytes!("../../../assets/fonts/noto-sans/NotoSansJP-Regular.otf");
}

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
    "folder-plus",
    "box",
    "forgejo",
    "gitlab",
    "bitbucket",
    "azure-devops",
    "ruler",
    "download",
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
    "zap-off",
    "zaps-filled",
];

pub fn icon(path: &str) -> Option<&'static [u8]> {
    EXTRA_ICONS
        .iter()
        .chain(COMPONENT_ICONS)
        .find_map(|(name, bytes)| (*name == path).then_some(*bytes))
}

include!(concat!(env!("OUT_DIR"), "/component_icons.rs"));
