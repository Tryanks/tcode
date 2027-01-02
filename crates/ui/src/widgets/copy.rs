use crate::ui_prelude::*;
use std::time::Duration;

use crate::scene::Activation;
use crate::session::Task;

pub(crate) fn action_button(
    id: impl Into<SmolStr>,
    icon: IconName,
    label: impl Into<SmolStr>,
    cx: &ClientUi,
) -> Button {
    Button::new(id.into())
        .ghost_sm()
        .icon(Icon::new(icon).muted_fg(cx))
        .tooltip(label.into())
}

pub(crate) fn copy_button(
    key: &str,
    copied: bool,
    compact: bool,
    on_copy: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
    cx: &ClientUi,
) -> Button {
    action_button(
        ss!("copy-{key}"),
        if copied {
            IconName::Check
        } else {
            IconName::Copy
        },
        if copied {
            tr_s!("chat.copied")
        } else {
            tr_s!("chat.copy")
        },
        cx,
    )
    .touch(compact)
    .on_activate(on_copy)
}

#[derive(Default)]
pub(crate) struct CopiedMark {
    key: Option<String>,
    _reset: Option<Task<()>>,
}

impl CopiedMark {
    pub(crate) fn is(&self, key: &str) -> bool {
        self.key.as_deref() == Some(key)
    }

    pub(crate) fn mark<T: 'static>(
        &mut self,
        key: String,
        slot: impl Fn(&mut T) -> &mut CopiedMark + 'static,
        cx: &mut ModelCx<T>,
    ) {
        self.key = Some(key.clone());
        self._reset = Some(cx.spawn_after(Duration::from_secs(2), move |this, cx| {
            let mark = slot(this);
            if mark.key.as_deref() == Some(key.as_str()) {
                mark.key = None;
                cx.changed();
            }
        }));
        cx.changed();
    }
}
