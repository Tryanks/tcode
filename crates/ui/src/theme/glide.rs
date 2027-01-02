use crate::ui_prelude::*;
use std::time::Duration;

use crate::motion::Instant;

use fuju::Color;
use fuju::Easing;

use super::{ActiveTheme as _, Theme, ThemeMode};

const GLIDE: Duration = Duration::from_millis(300);

#[derive(Default)]
struct Glide {
    current: Option<Run>,
    generation: u64,
}

struct Run {
    from: Theme,
    to: Theme,
    started: Instant,
}

pub fn glide_mode(mode: ThemeMode, window: &mut Surface, cx: &mut ClientUi) {
    let gliding = cx
        .try_global::<Glide>()
        .is_some_and(|glide| glide.current.is_some());
    let from = cx.theme().clone();
    let to = super::themes(mode, cx);
    if cx.reduce_motion() || (!gliding && from.mode == mode) {
        super::change_mode(mode, Some(window), cx);
        return;
    }
    let started = cx.clock().now();
    let glide = cx.default_global::<Glide>();
    glide.generation += 1;
    let generation = glide.generation;
    glide.current = Some(Run { from, to, started });
    #[cfg(target_os = "macos")]
    crate::macos_backdrop::glide_appearance(mode, cx);
    step(generation, window, cx);
}

pub(super) fn stop(cx: &mut ClientUi) {
    if let Some(glide) = cx.try_global::<Glide>()
        && glide.current.is_some()
    {
        let glide = cx.global_mut::<Glide>();
        glide.current = None;
        glide.generation += 1;
    }
}

fn step(generation: u64, window: &mut Surface, cx: &mut ClientUi) {
    let now = cx.clock().now();
    let glide = cx.default_global::<Glide>();
    if glide.generation != generation {
        return;
    }
    let Some(run) = &glide.current else {
        return;
    };
    let elapsed = now.saturating_duration_since(run.started);
    let finished = elapsed >= GLIDE;
    let progress = Easing::EaseInOut.sample(elapsed.as_secs_f32() / GLIDE.as_secs_f32());
    let theme = if finished {
        let theme = run.to.clone();
        glide.current = None;
        theme
    } else {
        run.from.mix(&run.to, progress)
    };
    super::install(theme, cx);
    #[cfg(target_os = "macos")]
    crate::macos_backdrop::glide_step(if finished { 1. } else { progress }, cx);
    window.refresh();
    if !finished {
        window.next_frame(move |window, cx| step(generation, window, cx));
    }
}

pub(crate) fn mix(from: Color, to: Color, progress: f32) -> Color {
    if progress <= 0. {
        return from;
    }
    if progress >= 1. {
        return to;
    }
    let left = from.a as f32 * (1. - progress);
    let right = to.a as f32 * progress;
    let alpha = left + right;
    if alpha == 0. {
        return Color::TRANSPARENT;
    }
    let channel = |a: u8, b: u8| ((a as f32 * left + b as f32 * right) / alpha).round() as u8;
    Color::rgba(
        channel(from.r, to.r),
        channel(from.g, to.g),
        channel(from.b, to.b),
        alpha.round() as u8,
    )
}

impl Theme {
    fn mix(&self, to: &Theme, progress: f32) -> Theme {
        let m = |from: Color, to: Color| mix(from, to, progress);
        Theme {
            accent: m(self.accent, to.accent),
            background: m(self.background, to.background),
            border: m(self.border, to.border),
            danger: m(self.danger, to.danger),
            danger_active: m(self.danger_active, to.danger_active),
            danger_border: m(self.danger_border, to.danger_border),
            danger_foreground: m(self.danger_foreground, to.danger_foreground),
            danger_subtle: m(self.danger_subtle, to.danger_subtle),
            font_family: to.font_family.clone(),
            foreground: m(self.foreground, to.foreground),
            highlight_theme: to.highlight_theme.clone(),
            info: m(self.info, to.info),
            info_border: m(self.info_border, to.info_border),
            info_foreground: m(self.info_foreground, to.info_foreground),
            info_subtle: m(self.info_subtle, to.info_subtle),
            input: m(self.input, to.input),
            link: m(self.link, to.link),
            list_active: m(self.list_active, to.list_active),
            list_hover: m(self.list_hover, to.list_hover),
            merged: m(self.merged, to.merged),
            mode: to.mode,
            darkness: self.darkness + (to.darkness - self.darkness) * progress,
            mono_font_family: to.mono_font_family.clone(),
            muted: m(self.muted, to.muted),
            muted_foreground: m(self.muted_foreground, to.muted_foreground),
            popover: m(self.popover, to.popover),
            primary: m(self.primary, to.primary),
            primary_foreground: m(self.primary_foreground, to.primary_foreground),
            ring: m(self.ring, to.ring),
            scrollbar: m(self.scrollbar, to.scrollbar),
            scrollbar_thumb: m(self.scrollbar_thumb, to.scrollbar_thumb),
            scrollbar_thumb_hover: m(self.scrollbar_thumb_hover, to.scrollbar_thumb_hover),
            secondary: m(self.secondary, to.secondary),
            secondary_active: m(self.secondary_active, to.secondary_active),
            selection: m(self.selection, to.selection),
            sidebar: m(self.sidebar, to.sidebar),
            sidebar_foreground: m(self.sidebar_foreground, to.sidebar_foreground),
            success: m(self.success, to.success),
            success_border: m(self.success_border, to.success_border),
            success_foreground: m(self.success_foreground, to.success_foreground),
            success_subtle: m(self.success_subtle, to.success_subtle),
            tab_active: m(self.tab_active, to.tab_active),
            theme_name: to.theme_name.clone(),
            tokens: to.tokens.clone(),
            warning: m(self.warning, to.warning),
            warning_border: m(self.warning_border, to.warning_border),
            warning_foreground: m(self.warning_foreground, to.warning_foreground),
            warning_subtle: m(self.warning_subtle, to.warning_subtle),
        }
    }
}
