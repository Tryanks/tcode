use crate::session::WindowAction;
use crate::ui_prelude::*;
use tcode_core::ui::RightTab;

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

pub(crate) fn has_traffic_lights(cx: &ClientUi) -> bool {
    cfg!(target_os = "macos") && !cx.is_browser() && !crate::window_seam::is_mobile(cx)
}

pub(crate) fn traffic_light_inset(window: &Surface, cx: &ClientUi) -> f32 {
    if has_traffic_lights(cx) && !window.is_fullscreen() {
        TRAFFIC_LIGHT_INSET
    } else {
        0.0
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CaptionSurface {
    Chat,
    RightPanel,
    Preview,
}

pub(crate) fn compact_hosts_caption() -> bool {
    CLIENT_DECORATED
}

pub(crate) fn hosts_caption_for_state(
    surface: CaptionSurface,
    right_panel_open: bool,
    right_tab: RightTab,
) -> bool {
    CLIENT_DECORATED
        && surface
            == if !right_panel_open {
                CaptionSurface::Chat
            } else if right_tab == RightTab::Preview {
                CaptionSurface::Preview
            } else {
                CaptionSurface::RightPanel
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

    fn icon(self, maximized: bool) -> IconName {
        match self {
            Self::Minimize => IconName::WindowMinimize,
            Self::MaximizeRestore if maximized => IconName::WindowRestore,
            Self::MaximizeRestore => IconName::WindowMaximize,
            Self::Close => IconName::WindowClose,
        }
    }
}

pub(crate) fn drag_region<E: Interactive>(el: E) -> E {
    if CLIENT_DECORATED {
        el.on_press(fuju::Button::Primary, |press, _, cx| {
            cx.window_action(if press.clicks >= 2 {
                WindowAction::Zoom
            } else {
                WindowAction::Move
            })
        })
    } else {
        el
    }
}

pub(crate) fn caption_controls(window: &Surface, cx: &ClientUi) -> impl IntoWidget {
    let maximized = window.is_maximized();
    kids!(
        block()
            .id("window-caption")
            .horizontal()
            .fixed()
            .fill_height()
            .items_center(),
        caption_button(CaptionButton::Minimize, maximized, cx),
        caption_button(CaptionButton::MaximizeRestore, maximized, cx,),
        caption_button(CaptionButton::Close, maximized, cx)
    )
}

fn caption_button(button: CaptionButton, maximized: bool, cx: &ClientUi) -> impl IntoWidget {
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
        let fill = crate::motion::step(
            (button.id(), "fill"),
            if hovered {
                hover_bg
            } else {
                hover_bg.opacity(0.)
            },
            window,
            cx,
        );
        let fg = crate::motion::step(
            (button.id(), "fg"),
            if hovered { active_fg } else { rest_fg },
            window,
            cx,
        );
        block()
            .id(button.id())
            .test_id(move || button.id().into())
            .horizontal()
            .fixed()
            .fill_height()
            .width(CAPTION_BUTTON_WIDTH)
            .items_center()
            .justify_center()
            .background(fill)
            .ink(fg)
            .on_activate(move |_, _, cx| match button {
                CaptionButton::Close => cx.request_close(),
                CaptionButton::MaximizeRestore => cx.window_action(WindowAction::Zoom),
                CaptionButton::Minimize => cx.window_action(WindowAction::Minimize),
            })
            .on_hover(on_hover)
            .active(move |style| style.background(pressed_bg).ink(active_fg))
            .child(Icon::new(button.icon(maximized)).small())
            .widget()
    })
}
