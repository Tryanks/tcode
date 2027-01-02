use super::{BrowserLifecycle, set_webview_visible};
use crate::motion::{Curve, Presence, STEP};
use crate::ui_prelude::*;
use std::time::Duration;

const LEAVE: Duration = Duration::from_millis(120);

pub(in crate::preview_panel) struct Fades(pub Model<BrowserLifecycle>);

impl crate::scene::Control for Fades {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let views = {
            let lifecycle = self.0.read(cx);
            lifecycle
                .slots
                .iter()
                .filter_map(|(key, slot)| Some((slot.ready()?.clone(), lifecycle.is_shown(key))))
                .collect::<Vec<_>>()
        };
        let mut covers = Vec::new();
        for (view, wanted) in views {
            let shown = view.read(cx).visible();
            let present = wanted && shown;
            let sample = Presence::new(
                crate::scene::ViewKey::Indexed("preview-page".into(), view.id().as_u64()),
                present,
            )
            .transition(Curve::new(if !shown {
                Duration::ZERO
            } else if present {
                STEP
            } else {
                LEAVE
            }))
            .sample(window, cx);
            if !shown {
                continue;
            }
            if !sample.should_render() {
                view.update(cx, |view, _| set_webview_visible(view, false));
                continue;
            }
            let page = view.read(cx);
            page.present(sample.progress, present);
            if !present {
                covers.push(page.bounds());
            }
        }
        block()
            .absolute()
            .size(0.)
            .children(covers.into_iter().map(|bounds| {
                block()
                    .absolute()
                    .left(bounds.x)
                    .top(bounds.y)
                    .width(bounds.width)
                    .height(bounds.height)
                    .on_input(false, |_, _, _, cx| cx.stop_propagation())
            }))
    }
}
