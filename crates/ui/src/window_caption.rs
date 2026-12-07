use crate::theme::ActiveTheme as _;
use crate::{
    icon::{Icon, IconName},
    sizing::Sizable as _,
};
use gpui::{
    App, InteractiveElement, IntoElement, ParentElement as _, Pixels,
    StatefulInteractiveElement as _, Styled as _, Window, WindowControlArea, div, px,
};
use tcode_core::ui::RightTab;

use crate::window_state::Route;

const GLIDE: std::time::Duration = std::time::Duration::from_millis(200);

pub(crate) const CAPTION_STRIP_HEIGHT: f32 = 52.;
const CAPTION_BUTTON_WIDTH: f32 = 46.;
pub(crate) const CAPTION_CLUSTER_WIDTH: f32 = CAPTION_BUTTON_WIDTH * 3.;
const CLIENT_DECORATED: bool = cfg!(target_os = "windows");
pub(crate) const RIGHT_PANEL_CAPTION_WIDTH: f32 = if CLIENT_DECORATED {
    CAPTION_CLUSTER_WIDTH
} else {
    0.
};

pub(crate) const TRAFFIC_LIGHT_INSET: f32 = 80.;

pub(crate) fn has_traffic_lights(cx: &App) -> bool {
    cfg!(target_os = "macos") && !crate::window_seam::is_mobile(cx)
}

pub(crate) fn traffic_light_inset(window: &Window, cx: &App) -> Pixels {
    if has_traffic_lights(cx) && !window.is_fullscreen() {
        px(TRAFFIC_LIGHT_INSET)
    } else {
        Pixels::ZERO
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptionSurface {
    Chat,
    RightPanel,
    Preview,
    Settings,
    Hosts,
}

pub(crate) fn compact_hosts_caption() -> bool {
    CLIENT_DECORATED
}

pub(crate) fn hosts_caption_for_state(
    surface: CaptionSurface,
    route: Route,
    right_panel_open: bool,
    right_tab: RightTab,
) -> bool {
    CLIENT_DECORATED
        && surface
            == match route {
                Route::Settings => CaptionSurface::Settings,
                Route::Hosts => CaptionSurface::Hosts,
                Route::Chat if !right_panel_open => CaptionSurface::Chat,
                Route::Chat if right_tab == RightTab::Preview => CaptionSurface::Preview,
                Route::Chat => CaptionSurface::RightPanel,
            }
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum CaptionButton {
    Minimize,
    MaximizeRestore,
    Close,
}

impl CaptionButton {
    const fn id(self) -> &'static str {
        match self {
            Self::Minimize => "window-caption-minimize",
            Self::MaximizeRestore => "window-caption-maximize",
            Self::Close => "window-caption-close",
        }
    }

    const fn area(self) -> WindowControlArea {
        match self {
            Self::Minimize => WindowControlArea::Min,
            Self::MaximizeRestore => WindowControlArea::Max,
            Self::Close => WindowControlArea::Close,
        }
    }

    fn icon(self, maximized: bool) -> IconName {
        match self {
            Self::Minimize => IconName::WindowMinimize,
            Self::MaximizeRestore if maximized => IconName::WindowRestore,
            Self::MaximizeRestore => IconName::WindowMaximize,
            Self::Close => IconName::WindowClose,
        }
    }
}

pub(crate) fn drag_region<E: InteractiveElement>(el: E) -> E {
    if CLIENT_DECORATED {
        el.window_control_area(WindowControlArea::Drag)
    } else {
        el
    }
}

pub(crate) fn below_caption(close: impl IntoElement, cx: &App) -> gpui::Div {
    let spacing = &cx.theme().tokens.spacing;
    div()
        .flex()
        .justify_end()
        .w_full()
        .pt(spacing.md)
        .pr(spacing.sm)
        .child(close)
}

pub(crate) fn caption_controls(window: &Window, cx: &App) -> impl IntoElement {
    let maximized = window.is_maximized();
    div()
        .id("window-caption")
        .flex()
        .flex_none()
        .h_full()
        .items_center()
        .child(caption_button(CaptionButton::Minimize, maximized, cx))
        .child(caption_button(
            CaptionButton::MaximizeRestore,
            maximized,
            cx,
        ))
        .child(caption_button(CaptionButton::Close, maximized, cx))
}

fn caption_button(button: CaptionButton, maximized: bool, cx: &App) -> impl IntoElement {
    let (hover_bg, pressed_bg, active_fg) = if button == CaptionButton::Close {
        (
            cx.theme().danger,
            cx.theme().danger_active,
            cx.theme().primary_foreground,
        )
    } else {
        (
            cx.theme().accent,
            cx.theme().secondary_active,
            cx.theme().foreground,
        )
    };

    let rest_fg = cx.theme().muted_foreground;
    crate::motion::Sampled::new(move |window, cx| {
        let (hovered, on_hover) = crate::motion::hovered(button.id(), window, cx);
        let settle = || gpui_base::motion::Transition::new(GLIDE);
        let fill = gpui_base::motion::transition(
            (button.id(), "fill"),
            if hovered {
                hover_bg
            } else {
                hover_bg.opacity(0.)
            },
            settle(),
            window,
            cx,
        );
        let fg = gpui_base::motion::transition(
            (button.id(), "fg"),
            if hovered { active_fg } else { rest_fg },
            settle(),
            window,
            cx,
        );
        div()
            .id(button.id())
            .debug_selector(move || button.id().into())
            .flex()
            .flex_none()
            .h_full()
            .w(px(CAPTION_BUTTON_WIDTH))
            .items_center()
            .justify_center()
            .bg(fill)
            .text_color(fg)
            .window_control_area(button.area())
            .occlude()
            .on_hover(on_hover)
            .active(move |style| style.bg(pressed_bg).text_color(active_fg))
            .child(Icon::new(button.icon(maximized)).small())
            .into_any_element()
    })
}
