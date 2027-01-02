pub fn bundled_fonts() -> std::io::Result<Vec<fuju::Typeface>> {
    [
        #[cfg(not(target_os = "ios"))]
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

macro_rules! font {
    ($name:ident, $path:literal) => {
        pub const $name: &[u8] = {
            static DATA: [u8; include_bytes!(concat!("../../../assets/fonts/", $path)).len()] =
                *include_bytes!(concat!("../../../assets/fonts/", $path));
            &DATA
        };
    };
}

#[cfg(any(feature = "browser", not(target_os = "ios")))]
font!(DM_SANS, "DMSans[wght].ttf");
font!(LILEX_REGULAR, "lilex/Lilex-Regular.ttf");
font!(LILEX_BOLD, "lilex/Lilex-Bold.ttf");
font!(LILEX_ITALIC, "lilex/Lilex-Italic.ttf");
font!(LILEX_BOLD_ITALIC, "lilex/Lilex-BoldItalic.ttf");
#[cfg(feature = "browser")]
font!(TERMINAL_SYMBOLS, "nerd-symbols/TcodeTerminalSymbols.ttf");

#[cfg(feature = "browser")]
pub mod noto {
    font!(SANS, "noto-sans/NotoSans-Regular.ttf");
    font!(SANS_SC, "noto-sans/NotoSansSC-Regular.otf");
    font!(SANS_JP, "noto-sans/NotoSansJP-Regular.otf");
}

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
