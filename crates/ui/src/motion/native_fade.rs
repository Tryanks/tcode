use crate::ui_prelude::*;

use crate::motion::STEP;
use std::time::Duration;

use fuju::Rect;

use crate::motion::{Curve, Presence};

const LEAVE: Duration = Duration::from_millis(120);

pub(crate) trait NativeView: 'static {
    fn shown(&self, cx: &ClientUi) -> bool;
    fn hide(&self, cx: &mut ClientUi);
    fn set_alpha(&self, alpha: f32, cx: &ClientUi);
    fn set_inert(&self, _inert: bool, _cx: &ClientUi) {}
    fn bounds(&self, cx: &ClientUi) -> Rect;
}

pub(crate) struct NativeFade<V> {
    id: ViewKey,
    views: ListViews<V>,
}

pub(crate) type NativeEntry<V> = (SmolStr, V, bool);

type ListViews<V> = Box<dyn FnOnce(&ClientUi) -> Vec<NativeEntry<V>>>;

impl<V: NativeView> NativeFade<V> {
    pub(crate) fn new(
        id: impl Into<ViewKey>,
        views: impl FnOnce(&ClientUi) -> Vec<NativeEntry<V>> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            views: Box::new(views),
        }
    }
}

impl<V: NativeView> crate::scene::Control for NativeFade<V> {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let Self { id, views } = self;
        let mut covers = Vec::new();
        for (key, view, present) in views(cx) {
            let shown = view.shown(cx);
            let present = present && shown;
            let sample = Presence::new(
                ViewKey::Child(std::sync::Arc::new(id.clone()), key),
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
                view.hide(cx);
                continue;
            }
            view.set_alpha(sample.progress, cx);
            view.set_inert(!present, cx);
            if !present {
                covers.push(view.bounds(cx));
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
