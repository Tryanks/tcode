use crate::scene::{Block, Control, Skin};
use crate::ui_prelude::*;

pub struct Collapsible {
    id: ViewKey,
    open: bool,
    base: Block,
    content: Option<Widget>,
    motion: Option<crate::motion::owned::Owned>,
}

impl Collapsible {
    pub fn new(id: impl Into<ViewKey>, open: bool) -> Self {
        Self {
            id: id.into(),
            open,
            base: block(),
            content: None,
            motion: None,
        }
    }

    pub fn content(mut self, content: impl IntoWidget) -> Self {
        self.content = Some(content.widget());
        self
    }

    pub(crate) fn motion(mut self, motion: &crate::motion::owned::Owned) -> Self {
        self.motion = Some(motion.clone());
        self
    }
}

impl Decorate for Collapsible {
    fn style(&mut self) -> &mut Skin {
        self.base.style()
    }
}

impl Control for Collapsible {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let open = self.open.then_some(());
        let fold = crate::motion::Clock::from(self.motion.as_ref()).shown(
            self.id,
            open,
            &crate::motion::Curve::STEP,
            window,
            cx,
        );
        self.base
            .when_some(fold.zip(self.content), |base, (fold, content)| {
                base.child(fold.fold(content))
            })
    }
}

pub struct Chevron {
    id: ViewKey,
    open: bool,
    icon: Icon,
    motion: Option<crate::motion::owned::Owned>,
}

impl Chevron {
    pub fn new(id: impl Into<ViewKey>, open: bool) -> Self {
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
        id: impl Into<ViewKey>,
        open: bool,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Icon {
        Self::new(id, open).owned(motion).turned(window, cx)
    }

    pub fn icon(
        id: impl Into<ViewKey>,
        open: bool,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Icon {
        Self::new(id, open).turned(window, cx)
    }

    fn turned(self, window: &mut Surface, cx: &mut ClientUi) -> Icon {
        let target = if self.open { 1. } else { 0. };
        let turn = crate::motion::Clock::from(self.motion.as_ref()).transition(
            (self.id, "chevron"),
            target,
            &crate::motion::Curve::STEP,
            window,
            cx,
        );
        self.icon.rotate(turn * std::f32::consts::FRAC_PI_2)
    }
}

impl Decorate for Chevron {
    fn style(&mut self) -> &mut Skin {
        self.icon.style()
    }

    fn ink(mut self, color: fuju::Color) -> Self {
        self.icon = self.icon.ink(color);
        self
    }
}

impl Control for Chevron {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        self.turned(window, cx)
    }
}
