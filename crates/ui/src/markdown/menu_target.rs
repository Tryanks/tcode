use crate::ui_prelude::*;
use fuju::{Button, Event};

use super::state::{MarkdownState, PendingContextTarget};

pub(super) struct MenuTarget {
    child: Widget,
    view: Model<MarkdownState>,
    target: PendingContextTarget,
    long_press: bool,
}

impl MenuTarget {
    pub(super) fn new(
        child: impl IntoWidget,
        view: Model<MarkdownState>,
        target: PendingContextTarget,
    ) -> Self {
        Self {
            child: child.widget(),
            view,
            target,
            long_press: true,
        }
    }

    pub(super) fn long_press(mut self, long_press: bool) -> Self {
        self.long_press = long_press;
        self
    }
}

impl IntoWidget for MenuTarget {
    fn widget(self) -> Widget {
        self.child.decorate(move |base, _, _| {
            base.on_input(true, move |event, _, _, cx| {
                if matches!(
                    event,
                    Event::PointerDown {
                        button: Button::Secondary,
                        ..
                    }
                ) || self.long_press && matches!(event, Event::LongPress { .. })
                {
                    self.view.update(cx, |state, cx| {
                        state.set_pending_context(Some(self.target.clone()), cx)
                    });
                }
            })
        })
    }
}
