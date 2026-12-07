//! Presence for a view the platform draws itself, outside GPUI's scene: an
//! embedded web page.
//!
//! Gap: gpui-base's presence fades GPUI content, and GPUI cannot fade over a
//! native view, which composites above GPUI's base content; gpui-webview
//! offers `set_visible` and bounds, no opacity. So the view's own alpha
//! (`NSView.alphaValue`, `UIView.alpha`) follows a gpui-base [`Presence`],
//! and the view is hidden only once its exit has played. An AppKit view is
//! hit-tested at any alpha, so a leaving view is covered by a hitbox on
//! GPUI's overlay surface, which takes the pointer before the native view
//! does; a view that cannot be covered that way stops taking input through
//! [`NativeView::set_inert`].

use std::time::Duration;

use gpui::{
    App, Bounds, ElementId, HitboxBehavior, IntoElement, Pixels, SharedString, Styled as _, canvas,
    deferred,
};
use gpui_base::motion::{Presence, Transition};

const ENTER: Duration = Duration::from_millis(200);
const LEAVE: Duration = Duration::from_millis(120);

pub(crate) trait NativeView: 'static {
    fn shown(&self, cx: &App) -> bool;
    fn hide(&self, cx: &mut App);
    fn set_alpha(&self, alpha: f32, cx: &App);
    /// Whether the view itself declines input. Only where a GPUI hitbox
    /// cannot cover it: by default, it can.
    fn set_inert(&self, _inert: bool, _cx: &App) {}
    fn bounds(&self, cx: &App) -> Bounds<Pixels>;
}

pub(crate) struct NativeFade<V> {
    id: ElementId,
    views: ListViews<V>,
}

pub(crate) type NativeEntry<V> = (SharedString, V, bool);

type ListViews<V> = Box<dyn FnOnce(&App) -> Vec<NativeEntry<V>>>;

impl<V: NativeView> NativeFade<V> {
    pub(crate) fn new(
        id: impl Into<ElementId>,
        views: impl FnOnce(&App) -> Vec<NativeEntry<V>> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            views: Box::new(views),
        }
    }
}

impl<V: NativeView> IntoElement for NativeFade<V> {
    type Element = gpui::Deferred;

    fn into_element(self) -> Self::Element {
        let Self { id, views } = self;
        // Deferred, so the cover is on the overlay surface, above the native
        // views, and is prepainted after the views' own elements this frame.
        deferred(
            canvas(
                move |_, window, cx| {
                    let mut covers = Vec::new();
                    for (key, view, present) in views(cx) {
                        let shown = view.shown(cx);
                        let present = present && shown;
                        let sample = Presence::new(
                            ElementId::NamedChild(std::sync::Arc::new(id.clone()), key),
                            present,
                        )
                        .transition(Transition::new(if !shown {
                            Duration::ZERO
                        } else if present {
                            ENTER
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
                    for bounds in covers {
                        window.insert_hitbox(bounds, HitboxBehavior::BlockMouse);
                    }
                },
                |_, _, _, _| {},
            )
            .absolute()
            .size_0(),
        )
    }
}
