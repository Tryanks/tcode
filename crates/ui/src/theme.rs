use std::{collections::HashMap, sync::Arc, sync::LazyLock};

use crate::session::{ClientUi, Surface};
use fuju::Color;
use fuju::ColorScheme;
use serde::Deserialize;
use smol_str::SmolStr;

pub use crate::highlight::HighlightTheme;
pub use glide::glide_mode;
pub(crate) use glide::mix;

mod glide;

const TCODE_THEME: &str = include_str!("../../../themes/tcode.json");

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ThemeMode {
    #[default]
    Light,
    Dark,
}

impl ThemeMode {
    pub fn is_dark(self) -> bool {
        matches!(self, Self::Dark)
    }

    pub fn name(self) -> &'static str {
        match self {
            Self::Light => "light",
            Self::Dark => "dark",
        }
    }
}

impl From<ColorScheme> for ThemeMode {
    fn from(appearance: ColorScheme) -> Self {
        match appearance {
            ColorScheme::Dark => Self::Dark,
            ColorScheme::Light => Self::Light,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Theme {
    pub accent: Color,
    pub background: Color,
    pub border: Color,
    pub danger: Color,
    pub danger_active: Color,
    pub danger_border: Color,
    pub danger_foreground: Color,
    pub danger_subtle: Color,
    pub font_family: SmolStr,
    pub foreground: Color,
    pub highlight_theme: Arc<HighlightTheme>,
    pub info: Color,
    pub info_border: Color,
    pub info_foreground: Color,
    pub info_subtle: Color,
    pub input: Color,
    pub link: Color,
    pub list_active: Color,
    pub list_hover: Color,
    pub merged: Color,
    pub mode: ThemeMode,
    pub darkness: f32,
    pub mono_font_family: SmolStr,
    pub muted: Color,
    pub muted_foreground: Color,
    pub popover: Color,
    pub primary: Color,
    pub primary_foreground: Color,
    pub ring: Color,
    pub scrollbar: Color,
    pub scrollbar_thumb: Color,
    pub scrollbar_thumb_hover: Color,
    pub secondary: Color,
    pub secondary_active: Color,
    pub selection: Color,
    pub sidebar: Color,
    pub sidebar_foreground: Color,
    pub success: Color,
    pub success_border: Color,
    pub success_foreground: Color,
    pub success_subtle: Color,
    pub tab_active: Color,
    pub theme_name: SmolStr,
    pub tokens: Tokens,
    pub warning: Color,
    pub warning_border: Color,
    pub warning_foreground: Color,
    pub warning_subtle: Color,
}

impl Theme {
    pub(crate) fn series(&self, rank: usize) -> Color {
        let colors = [
            self.info,
            self.success,
            self.merged,
            self.warning,
            self.danger,
        ];
        let color = colors[rank % colors.len()];
        if rank < colors.len() {
            return color;
        }
        let (h, s, l) = color.hsl();
        Color::hsla(
            h + (rank / colors.len()) as f32 / 12.,
            s,
            l,
            color.a as f32 / 255.,
        )
    }

    pub(crate) fn fast_mode_accent(&self) -> Color {
        fuju::Color::hex(0xF5A524)
    }

    pub(crate) fn max_effort_accent(&self) -> Color {
        fuju::Color::hex(0x924FF7)
    }

    pub fn theme_name(&self) -> &SmolStr {
        &self.theme_name
    }

    pub(crate) fn by_mode(&self, light: Color, dark: Color) -> Color {
        glide::mix(light, dark, self.darkness)
    }
}

pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for ClientUi {
    #[inline(always)]
    fn theme(&self) -> &Theme {
        self.try_global::<Theme>()
            .unwrap_or_else(|| &embedded_themes().light)
    }
}

#[derive(Clone)]
struct Themes {
    light: Theme,
    dark: Theme,
}

fn embedded_themes() -> &'static Themes {
    static THEMES: LazyLock<Themes> =
        LazyLock::new(|| parse_theme_file(TCODE_THEME).expect("embedded theme should parse"));
    &THEMES
}

#[derive(Deserialize)]
struct ThemeFile {
    themes: Vec<ThemeConfig>,
}

#[derive(Deserialize)]
struct ThemeConfig {
    name: String,
    mode: String,
    #[serde(rename = "font.family", default = "interface_font")]
    font_family: String,
    #[serde(rename = "mono_font.family", default)]
    mono_font_family: Option<String>,
    colors: HashMap<String, String>,
}

fn parse_theme_file(source: &str) -> Result<Themes, String> {
    let file: ThemeFile = serde_json::from_str(source).map_err(|error| error.to_string())?;
    let mut light = None;
    let mut dark = None;

    for config in file.themes {
        let theme = Theme::try_from(config)?;
        match theme.mode {
            ThemeMode::Light => light = Some(theme),
            ThemeMode::Dark => dark = Some(theme),
        }
    }

    Ok(Themes {
        light: light.ok_or_else(|| "theme file is missing a light theme".to_string())?,
        dark: dark.ok_or_else(|| "theme file is missing a dark theme".to_string())?,
    })
}

impl TryFrom<ThemeConfig> for Theme {
    type Error = String;

    fn try_from(config: ThemeConfig) -> Result<Self, Self::Error> {
        let mono: SmolStr = config
            .mono_font_family
            .clone()
            .map(Into::into)
            .unwrap_or_else(|| mono_family().into());
        let mode = match config.mode.as_str() {
            "light" => ThemeMode::Light,
            "dark" => ThemeMode::Dark,
            mode => return Err(format!("unsupported theme mode {mode:?}")),
        };
        let color = |key: &str| -> Result<Color, String> {
            let value = config
                .colors
                .get(key)
                .ok_or_else(|| format!("theme {:?} is missing color {key:?}", config.name))?;
            Color::try_from(value.as_str()).map_err(|error| {
                format!("invalid color {key:?} in theme {:?}: {error}", config.name)
            })
        };

        let background = color("background")?;
        let foreground = color("foreground")?;
        let primary = color("primary.background")?;
        let primary_foreground = color("primary.foreground")?;
        let secondary = color("secondary.background")?;
        let muted = color("muted.background")?;
        let muted_foreground = color("muted.foreground")?;
        let accent = color("accent.background")?;
        let border = color("border")?;
        let input = color("input.border")?;
        let ring = color("ring")?;
        let popover = color("popover.background")?;
        let danger = color("danger.background")?;
        let danger_foreground = color("danger.foreground")?;
        let font_family = SmolStr::from(config.font_family);
        let tokens = Tokens::new(font_family.clone(), mono.clone());

        Ok(Self {
            accent,
            background,
            border,
            danger,
            danger_active: danger,
            danger_border: color("danger.border")?,
            danger_foreground,
            danger_subtle: color("danger.subtle.background")?,
            font_family,
            foreground,
            highlight_theme: if mode.is_dark() {
                HighlightTheme::dark(foreground)
            } else {
                HighlightTheme::light(foreground)
            },
            info: color("info.background")?,
            info_border: color("info.border")?,
            info_foreground: color("info.foreground")?,
            info_subtle: color("info.subtle.background")?,
            input,
            link: primary,
            list_active: color("list.active.background")?,
            list_hover: color("list.hover.background")?,
            merged: color("merged")?,
            mode,
            darkness: if mode.is_dark() { 1. } else { 0. },
            mono_font_family: mono,
            muted,
            muted_foreground,
            popover,
            primary,
            primary_foreground,
            ring,
            scrollbar: color("scrollbar.background")?,
            scrollbar_thumb: color("scrollbar.thumb.background")?,
            scrollbar_thumb_hover: color("scrollbar.thumb.hover.background")?,
            secondary,
            secondary_active: secondary,
            selection: primary.alpha(0.3),
            sidebar: color("sidebar.background")?,
            sidebar_foreground: color("sidebar.foreground")?,
            success: color("success.background")?,
            success_border: color("success.border")?,
            success_foreground: color("success.foreground")?,
            success_subtle: color("success.subtle.background")?,
            tab_active: background,
            theme_name: config.name.clone().into(),
            tokens,
            warning: color("warning.background")?,
            warning_border: color("warning.border")?,
            warning_foreground: color("warning.foreground")?,
            warning_subtle: color("warning.subtle.background")?,
        })
    }
}

fn interface_font() -> String {
    if crate::i18n::BROWSER_FONTS.get()
        || cfg!(not(any(target_vendor = "apple", target_os = "windows")))
    {
        "DM Sans".into()
    } else {
        String::new()
    }
}

fn mono_family() -> &'static str {
    if cfg!(target_vendor = "apple") {
        "Menlo"
    } else if cfg!(target_os = "windows") {
        "Consolas"
    } else {
        "monospace"
    }
}

#[derive(Clone, Debug)]
pub struct Tokens {
    pub radius: Radii,
    pub spacing: Spacing,
    pub typography: Typography,
}

#[derive(Clone, Copy, Debug)]
pub struct Radii {
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub full: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct Spacing {
    pub xxs: f32,
    pub xs: f32,
    pub sm: f32,
    pub md: f32,
    pub lg: f32,
    pub xl: f32,
    pub xxl: f32,
}

#[derive(Clone, Copy, Debug)]
pub struct TypeScale {
    pub size: f32,
    pub line_height: f32,
    pub weight: u16,
}

#[derive(Clone, Debug)]
pub struct Typography {
    pub sans: SmolStr,
    pub mono: SmolStr,
    pub xs: TypeScale,
    pub sm: TypeScale,
    pub md: TypeScale,
    pub lg: TypeScale,
    pub xl: TypeScale,
    pub mono_md: TypeScale,
}

impl Tokens {
    fn new(sans: SmolStr, mono: SmolStr) -> Self {
        let text = |size, line_height| TypeScale {
            size,
            line_height,
            weight: 400,
        };
        Self {
            radius: Radii {
                sm: 6.,
                md: 10.,
                lg: 14.,
                xl: 20.,
                full: 9999.,
            },
            spacing: Spacing {
                xxs: 2.,
                xs: 4.,
                sm: 8.,
                md: 12.,
                lg: 16.,
                xl: 24.,
                xxl: 32.,
            },
            typography: Typography {
                sans,
                mono,
                xs: text(12., 16.),
                sm: text(14., 20.),
                md: text(16., 24.),
                lg: text(18., 28.),
                xl: text(20., 28.),
                mono_md: text(13., 20.),
            },
        }
    }
}

pub fn init(cx: &mut ClientUi) {
    init_with_json(TCODE_THEME, cx);
}

pub fn init_with_json(theme_json: &str, cx: &mut ClientUi) {
    crate::widgets::menu::init(cx);
    let themes = parse_theme_file(theme_json).expect("embedded themes/tcode.json must be valid");

    cx.set_global(themes.clone());
    change_mode(ThemeMode::Light, None, cx);
}

pub fn change_mode(mode: ThemeMode, window: Option<&mut Surface>, cx: &mut ClientUi) {
    glide::stop(cx);
    install(themes(mode, cx), cx);
    #[cfg(target_os = "macos")]
    crate::macos_backdrop::sync_appearance(mode, cx);
    if let Some(window) = window {
        window.refresh();
    }
}

fn themes(mode: ThemeMode, cx: &ClientUi) -> Theme {
    palette(mode, cx).clone()
}

pub(crate) fn palette(mode: ThemeMode, cx: &ClientUi) -> &Theme {
    match mode {
        ThemeMode::Light => &cx.global::<Themes>().light,
        ThemeMode::Dark => &cx.global::<Themes>().dark,
    }
}

fn install(theme: Theme, cx: &mut ClientUi) {
    #[cfg(any(target_os = "android", target_os = "ios"))]
    if cx
        .try_global::<Theme>()
        .is_none_or(|old| old.mode != theme.mode)
    {
        cx.system(crate::session::SystemRequest::DarkAppearance(
            theme.mode == ThemeMode::Dark,
        ));
    }
    cx.set_global(theme);
}

pub fn sync_system_appearance(window: Option<&mut Surface>, cx: &mut ClientUi) {
    let appearance = window
        .as_ref()
        .map(|window| window.info.preferences.colors)
        .unwrap_or_else(|| cx.color_scheme());
    change_mode(appearance.into(), window, cx);
}

pub(crate) fn apply_theme(
    mode: crate::settings::ThemeMode,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let mode = match mode {
        crate::settings::ThemeMode::Light => ThemeMode::Light,
        crate::settings::ThemeMode::Dark => ThemeMode::Dark,
        crate::settings::ThemeMode::System => window.info.preferences.colors.into(),
    };
    glide_mode(mode, window, cx);
}

#[cfg(all(feature = "native", any(target_os = "macos", target_os = "windows")))]
#[test]
fn interface_text_uses_the_system_face_at_each_weight() {
    use fuju::{Font, TextSystem};

    let fonts = fuju::native::Fonts::default();
    let themes = embedded_themes();
    for theme in [&themes.light, &themes.dark] {
        for weight in [400, 500, 600, 700] {
            let system = Font {
                weight,
                ..Font::default()
            };
            let label = "New thread";
            let expected = fonts.advance(label, &system);
            let actual = Font {
                family: theme.font_family.as_str().into(),
                ..system
            };
            assert_eq!(fonts.advance(label, &actual), expected, "{weight}");
        }
    }
}
