use gpui::{
    AnyElement, App, Div, ElementId, IntoElement, ParentElement as _, RenderOnce, StyleRefinement,
    Styled, Window, div, prelude::FluentBuilder as _,
};

use crate::icon::{Icon, IconName};

const FOLD: std::time::Duration = std::time::Duration::from_millis(200);

#[derive(IntoElement)]
pub struct Collapsible {
    id: ElementId,
    open: bool,
    base: Div,
    content: Option<AnyElement>,
    motion: Option<crate::motion::owned::Owned>,
}

impl Collapsible {
    pub fn new(id: impl Into<ElementId>, open: bool) -> Self {
        Self {
            id: id.into(),
            open,
            base: div(),
            content: None,
            motion: None,
        }
    }

    pub fn content(mut self, content: impl IntoElement) -> Self {
        self.content = Some(content.into_any_element());
        self
    }

    pub(crate) fn motion(mut self, motion: &crate::motion::owned::Owned) -> Self {
        self.motion = Some(motion.clone());
        self
    }
}

impl Styled for Collapsible {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for Collapsible {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let open = self.open.then_some(());
        let fold = crate::motion::Clock::from(self.motion.as_ref()).shown(
            self.id,
            open,
            &crate::motion::Curve::new(FOLD),
            window,
            cx,
        );
        self.base
            .when_some(fold.zip(self.content), |base, (fold, content)| {
                base.child(fold.fold(content))
            })
    }
}

#[derive(IntoElement)]
pub struct Chevron {
    id: ElementId,
    open: bool,
    icon: Icon,
    motion: Option<crate::motion::owned::Owned>,
}

impl Chevron {
    pub fn new(id: impl Into<ElementId>, open: bool) -> Self {
        Self {
            id: id.into(),
            open,
            icon: Icon::new(IconName::ChevronRight),
            motion: None,
        }
    }

    pub(crate) fn owned(mut self, motion: &crate::motion::owned::Owned) -> Self {
        self.motion = Some(motion.clone());
        self
    }

    pub(crate) fn owned_icon(
        motion: &crate::motion::owned::Owned,
        id: impl Into<ElementId>,
        open: bool,
        window: &mut Window,
        cx: &mut App,
    ) -> Icon {
        Self::new(id, open).owned(motion).turned(window, cx)
    }

    pub fn icon(id: impl Into<ElementId>, open: bool, window: &mut Window, cx: &mut App) -> Icon {
        Self::new(id, open).turned(window, cx)
    }

    fn turned(self, window: &mut Window, cx: &mut App) -> Icon {
        let target = if self.open { 1. } else { 0. };
        let turn = crate::motion::Clock::from(self.motion.as_ref()).transition(
            (self.id, "chevron"),
            target,
            &crate::motion::Curve::new(FOLD),
            window,
            cx,
        );
        self.icon
            .rotate(gpui::radians(turn * std::f32::consts::FRAC_PI_2))
    }
}

impl Styled for Chevron {
    fn style(&mut self) -> &mut StyleRefinement {
        self.icon.style()
    }

    fn text_color(mut self, color: impl Into<gpui::Hsla>) -> Self {
        self.icon = self.icon.text_color(color);
        self
    }
}

impl RenderOnce for Chevron {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        self.turned(window, cx)
    }
}
