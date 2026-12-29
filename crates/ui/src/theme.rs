use std::{collections::HashMap, sync::Arc, sync::LazyLock, time::Duration};

use gpui::{App, Global, Hsla, Rgba, SharedString, Window, WindowAppearance, px};
use gpui_base::{
    ColorTokens, RadiusTokens, ScrollbarEntrance, ScrollbarMode, ScrollbarMotion, ScrollbarStyles,
    ScrollbarTheme, SemanticThemeTokens, SpacingTokens, TextStyleToken, ThemeAppearance,
    TypographyTokens,
};
use serde::Deserialize;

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

impl From<WindowAppearance> for ThemeMode {
    fn from(appearance: WindowAppearance) -> Self {
        match appearance {
            WindowAppearance::Dark | WindowAppearance::VibrantDark => Self::Dark,
            WindowAppearance::Light | WindowAppearance::VibrantLight => Self::Light,
        }
    }
}

#[derive(Debug, Clone)]
pub struct Theme {
    pub accent: Hsla,
    pub background: Hsla,
    pub border: Hsla,
    pub danger: Hsla,
    pub danger_active: Hsla,
    pub danger_border: Hsla,
    pub danger_foreground: Hsla,
    pub danger_subtle: Hsla,
    pub font_family: SharedString,
    pub foreground: Hsla,
    pub highlight_theme: Arc<HighlightTheme>,
    pub info: Hsla,
    pub info_border: Hsla,
    pub info_foreground: Hsla,
    pub info_subtle: Hsla,
    pub input: Hsla,
    pub link: Hsla,
    pub list_active: Hsla,
    pub list_hover: Hsla,
    pub merged: Hsla,
    pub mode: ThemeMode,
    pub darkness: f32,
    pub mono_font_family: SharedString,
    pub muted: Hsla,
    pub muted_foreground: Hsla,
    pub popover: Hsla,
    pub primary: Hsla,
    pub primary_foreground: Hsla,
    pub ring: Hsla,
    pub scrollbar: Hsla,
    pub scrollbar_thumb: Hsla,
    pub scrollbar_thumb_hover: Hsla,
    pub secondary: Hsla,
    pub secondary_active: Hsla,
    pub selection: Hsla,
    pub sidebar: Hsla,
    pub sidebar_foreground: Hsla,
    pub success: Hsla,
    pub success_border: Hsla,
    pub success_foreground: Hsla,
    pub success_subtle: Hsla,
    pub tab_active: Hsla,
    pub theme_name: SharedString,
    pub tokens: SemanticThemeTokens,
    pub warning: Hsla,
    pub warning_border: Hsla,
    pub warning_foreground: Hsla,
    pub warning_subtle: Hsla,
}

impl Theme {
    pub(crate) fn series(&self, rank: usize) -> Hsla {
        let colors = [
            self.info,
            self.success,
            self.merged,
            self.warning,
            self.danger,
        ];
        let mut color = colors[rank % colors.len()];
        color.h = (color.h + (rank / colors.len()) as f32 / 12.).fract();
        color
    }

    pub(crate) fn connection_color(&self, state: &tcode_client::ConnectionState) -> Hsla {
        match state {
            tcode_client::ConnectionState::Connected { .. }
            | tcode_client::ConnectionState::Syncing { .. } => self.success,
            tcode_client::ConnectionState::Reconnecting { .. } => self.warning,
            tcode_client::ConnectionState::Offline { .. } => self.danger,
        }
    }

    pub(crate) fn fast_mode_accent(&self) -> Hsla {
        gpui::rgb(0xF5A524).into()
    }

    pub(crate) fn max_effort_accent(&self) -> Hsla {
        gpui::rgb(0x924FF7).into()
    }

    pub fn theme_name(&self) -> &SharedString {
        &self.theme_name
    }

    pub(crate) fn by_mode(&self, light: Hsla, dark: Hsla) -> Hsla {
        glide::mix(light, dark, self.darkness)
    }
}

impl Global for Theme {}

pub trait ActiveTheme {
    fn theme(&self) -> &Theme;
}

impl ActiveTheme for App {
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

impl Global for Themes {}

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
    #[serde(rename = "font.family")]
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
        let mono: SharedString = config
            .mono_font_family
            .clone()
            .map(Into::into)
            .unwrap_or_else(|| TypographyTokens::default().mono);
        let mode = match config.mode.as_str() {
            "light" => ThemeMode::Light,
            "dark" => ThemeMode::Dark,
            mode => return Err(format!("unsupported theme mode {mode:?}")),
        };
        let color = |key: &str| -> Result<Hsla, String> {
            let value = config
                .colors
                .get(key)
                .ok_or_else(|| format!("theme {:?} is missing color {key:?}", config.name))?;
            Rgba::try_from(value.as_str())
                .map(Into::into)
                .map_err(|error| {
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
        let mut colors = if mode.is_dark() {
            ColorTokens::dark()
        } else {
            ColorTokens::light()
        };
        colors.selection = primary.alpha(0.3);
        colors.background = background;
        colors.foreground = foreground;
        colors.surface = popover;
        colors.surface_foreground = foreground;
        colors.primary = primary;
        colors.primary_foreground = primary_foreground;
        colors.secondary = secondary;
        colors.secondary_foreground = foreground;
        colors.muted = muted;
        colors.muted_foreground = muted_foreground;
        colors.accent = accent;
        colors.accent_foreground = foreground;
        colors.destructive = danger;
        colors.destructive_foreground = danger_foreground;
        colors.border = border;
        colors.input = input;
        colors.ring = ring;
        let font_family = interface_font(config.font_family);
        let mut tokens = SemanticThemeTokens::default();
        tokens.colors = colors;
        tokens.radius = radius_scale();
        tokens.spacing = spacing_scale();
        tokens.typography = type_scale(font_family.clone().into(), mono.clone());

        Ok(Self {
            accent,
            background,
            border,
            danger,
            danger_active: danger,
            danger_border: color("danger.border")?,
            danger_foreground,
            danger_subtle: color("danger.subtle.background")?,
            font_family: font_family.into(),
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

fn radius_scale() -> RadiusTokens {
    let mut radius = RadiusTokens::default();
    radius.none = px(0.);
    radius.sm = px(6.);
    radius.md = px(10.);
    radius.lg = px(14.);
    radius.xl = px(20.);
    radius.full = px(9999.);
    radius
}

fn spacing_scale() -> SpacingTokens {
    let mut spacing = SpacingTokens::default();
    spacing.xxs = px(2.);
    spacing.xs = px(4.);
    spacing.sm = px(8.);
    spacing.md = px(12.);
    spacing.lg = px(16.);
    spacing.xl = px(24.);
    spacing.xxl = px(32.);
    spacing
}

fn type_scale(sans: SharedString, mono: SharedString) -> TypographyTokens {
    let text = |size: f32, line_height: f32| {
        let mut token = TextStyleToken::default();
        token.size = px(size);
        token.line_height = px(line_height);
        token
    };
    let mut typography = TypographyTokens::default();
    typography.sans = sans;
    typography.mono = mono;
    typography.xs = text(12., 16.);
    typography.sm = text(14., 20.);
    typography.md = text(16., 24.);
    typography.lg = text(18., 28.);
    typography.xl = text(20., 28.);
    typography.mono_md = text(13., 20.);
    typography
}

pub fn init(cx: &mut App) {
    init_with_json(TCODE_THEME, cx);
}

pub fn init_with_json(theme_json: &str, cx: &mut App) {
    gpui_base::init(cx);
    crate::overlay::init(cx);
    crate::motion::drag_ghost::init(cx);
    crate::widgets::menu::init(cx);
    let themes = parse_theme_file(theme_json).expect("embedded themes/tcode.json must be valid");

    cx.set_global(themes.clone());
    change_mode(ThemeMode::Light, None, cx);
}

pub fn change_mode(mode: ThemeMode, window: Option<&mut Window>, cx: &mut App) {
    glide::stop(cx);
    install(themes(mode, cx), cx);
    #[cfg(target_os = "macos")]
    crate::macos_backdrop::sync_appearance(mode, cx);
    if let Some(window) = window {
        window.refresh();
    }
}

fn themes(mode: ThemeMode, cx: &App) -> Theme {
    palette(mode, cx).clone()
}

pub(crate) fn palette(mode: ThemeMode, cx: &App) -> &Theme {
    match mode {
        ThemeMode::Light => &cx.global::<Themes>().light,
        ThemeMode::Dark => &cx.global::<Themes>().dark,
    }
}

fn install(theme: Theme, cx: &mut App) {
    let look = crate::widgets::scrollbar::Look::of(&theme);
    let mut base_theme = gpui_base::Theme::default();
    base_theme.appearance = match theme.mode {
        ThemeMode::Light => ThemeAppearance::Light,
        ThemeMode::Dark => ThemeAppearance::Dark,
    };
    base_theme.tokens = theme.tokens.clone();
    let timing = gpui_base::motion::Transition::new(crate::motion::STEP);
    base_theme.plot = gpui_base::PlotTheme::new().with_motion(
        gpui_base::plot::PlotMotion::default()
            .with_pointer(gpui_base::Spring::new(crate::motion::STEP))
            .with_enter(timing.clone())
            .with_exit(timing.clone())
            .with_appear(timing),
    );
    let mode = if cx.should_auto_hide_scrollbars() {
        ScrollbarMode::Scrolling
    } else {
        ScrollbarMode::Hover
    };
    base_theme.scrollbar = ScrollbarTheme::new()
        .with_mode(mode)
        .with_motion(
            ScrollbarMotion::default()
                .with_enter(Duration::from_millis(300))
                .with_exit(Duration::from_millis(500))
                .with_expand(Duration::from_millis(300))
                .with_thumb_hover_entrance(match mode {
                    ScrollbarMode::Hover => ScrollbarEntrance::SlideAndFade,
                    ScrollbarMode::Scrolling | ScrollbarMode::Always => ScrollbarEntrance::Fade,
                }),
        )
        .with_styles(
            ScrollbarStyles::default()
                .track(|style| style.bg(look.track))
                .track_hover(|style| style.bg(look.track))
                .track_active(|style| style.bg(look.track).border_color(theme.border))
                .thumb(|style| style.bg(look.thumb).radius(look.radius))
                .thumb_hover(|style| style.bg(look.thumb_hover).radius(look.radius))
                .thumb_active(|style| style.bg(look.thumb_hover).radius(look.radius)),
        );
    cx.set_global(base_theme);
    cx.set_global(theme);
}

pub fn sync_system_appearance(window: Option<&mut Window>, cx: &mut App) {
    let appearance = window
        .as_ref()
        .map(|window| window.appearance())
        .unwrap_or_else(|| cx.window_appearance());
    change_mode(appearance.into(), window, cx);
}

pub(crate) fn apply_theme(mode: crate::settings::ThemeMode, window: &mut Window, cx: &mut App) {
    let mode = match mode {
        crate::settings::ThemeMode::Light => ThemeMode::Light,
        crate::settings::ThemeMode::Dark => ThemeMode::Dark,
        crate::settings::ThemeMode::System => window.appearance().into(),
    };
    glide_mode(mode, window, cx);
}

fn interface_font(family: String) -> String {
    #[cfg(not(any(target_vendor = "apple", target_os = "windows")))]
    if family == ".SystemUIFont" {
        return "DM Sans".into();
    }
    family
}
