use std::rc::Rc;

use gpui::{
    App, Bounds, Hitbox, HitboxBehavior, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, Pixels, Point, RenderOnce, Styled as _, TouchDragEvent, TouchPhase, Window,
    canvas, deferred, div,
};
use gpui_base::{SelectionEdge, TouchHandle};

use super::TouchSelectionLayout;

use crate::theme::ActiveTheme as _;

const APPEAR: std::time::Duration = std::time::Duration::from_millis(200);

pub(crate) type SnapshotSource = Rc<dyn Fn(&Window, &App) -> Option<TouchSelectionLayout>>;
pub(crate) type DragHandler =
    Rc<dyn Fn(SelectionEdge, TouchPhase, Point<Pixels>, &mut Window, &mut App)>;

/// The grab handles at the ends of an input's touch selection, floating
/// above the text: its knobs reach past the field's edge, where the field's
/// own clip would cut them off.
///
/// The handles read the selection's geometry as they paint, after the input
/// has painted this frame, so they sit on the text as it is now rather than
/// as it was a frame ago while it scrolls.
///
/// A handle claims the touch drag that begins on it before the window can
/// take the drag for panning, and blocks the mouse so a stray tap on it does
/// not reach the text underneath. A mouse can drag it too, which is how it is
/// exercised without a touch screen.
#[derive(IntoElement)]
pub(crate) struct SelectionHandles {
    id: gpui::ElementId,
    source: SnapshotSource,
    on_drag: DragHandler,
}

struct LaidOutHandle {
    edge: SelectionEdge,
    caret: Bounds<Pixels>,
    hitbox: Hitbox,
}

impl SelectionHandles {
    pub(crate) fn new(
        id: impl Into<gpui::ElementId>,
        source: SnapshotSource,
        on_drag: DragHandler,
    ) -> Self {
        Self {
            id: id.into(),
            source,
            on_drag,
        }
    }

    fn layout(source: &SnapshotSource, window: &mut Window, cx: &mut App) -> Vec<LaidOutHandle> {
        let Some(snapshot) = source(window, cx) else {
            return Vec::new();
        };
        let window_bounds = Bounds::new(Point::default(), window.viewport_size());
        let mut handles = Vec::with_capacity(2);
        if !snapshot.is_empty() {
            for edge in [SelectionEdge::Start, SelectionEdge::End] {
                let caret = snapshot.edge(edge);
                if !snapshot.is_edge_visible(edge) || !window_bounds.contains(&caret.origin) {
                    continue;
                }
                let hitbox = window.insert_hitbox(
                    TouchHandle::hit_bounds(edge, caret),
                    HitboxBehavior::BlockMouse,
                );
                handles.push(LaidOutHandle {
                    edge,
                    caret,
                    hitbox,
                });
            }
        }
        handles
    }

    fn paint_handle(
        edge: SelectionEdge,
        caret: Bounds<Pixels>,
        opacity: f32,
        window: &mut Window,
        cx: &mut App,
    ) {
        TouchHandle::paint(edge, caret, cx.theme().selection.alpha(opacity), window);
    }

    fn listen(
        handles: &[LaidOutHandle],
        source: &SnapshotSource,
        on_drag: &DragHandler,
        window: &mut Window,
    ) {
        for handle in handles {
            // Touch: the drag is offered on the first touch, before it can
            // become a tap, a long press or a pan.
            window.on_mouse_event({
                let hitbox = handle.hitbox.clone();
                let edge = handle.edge;
                let on_drag = on_drag.clone();
                move |event: &TouchDragEvent, phase, window, cx| {
                    if !phase.bubble()
                        || event.phase != TouchPhase::Started
                        || window.default_prevented()
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    window.prevent_default();
                    cx.stop_propagation();
                    on_drag(edge, TouchPhase::Started, event.position, window, cx);
                }
            });
            window.on_mouse_event({
                let hitbox = handle.hitbox.clone();
                let edge = handle.edge;
                let on_drag = on_drag.clone();
                move |event: &MouseDownEvent, phase, window, cx| {
                    if !phase.bubble()
                        || event.button != MouseButton::Left
                        || !hitbox.is_hovered(window)
                    {
                        return;
                    }
                    cx.stop_propagation();
                    on_drag(edge, TouchPhase::Started, event.position, window, cx);
                }
            });
        }

        // The drag in progress is read live: it may have begun after this
        // frame painted, and its first moves must not be lost.
        let dragging = {
            let source = source.clone();
            move |window: &Window, cx: &App| source(window, cx).and_then(|s| s.dragging)
        };
        window.on_mouse_event({
            let on_drag = on_drag.clone();
            let dragging = dragging.clone();
            move |event: &TouchDragEvent, phase, window, cx| {
                if !phase.bubble() || event.phase == TouchPhase::Started {
                    return;
                }
                let Some(edge) = dragging(window, cx) else {
                    return;
                };
                cx.stop_propagation();
                on_drag(edge, event.phase, event.position, window, cx);
            }
        });
        window.on_mouse_event({
            let on_drag = on_drag.clone();
            let dragging = dragging.clone();
            move |event: &MouseMoveEvent, phase, window, cx| {
                if !phase.bubble() || event.pressed_button != Some(MouseButton::Left) {
                    return;
                }
                let Some(edge) = dragging(window, cx) else {
                    return;
                };
                on_drag(edge, TouchPhase::Moved, event.position, window, cx);
            }
        });
        window.on_mouse_event({
            let on_drag = on_drag.clone();
            move |event: &MouseUpEvent, phase, window, cx| {
                if !phase.bubble() || event.button != MouseButton::Left {
                    return;
                }
                let Some(edge) = dragging(window, cx) else {
                    return;
                };
                on_drag(edge, TouchPhase::Ended, event.position, window, cx);
            }
        });
    }
}

impl RenderOnce for SelectionHandles {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let source = self.source;
        let on_drag = self.on_drag;
        let present = source(window, cx).is_some_and(|snapshot| !snapshot.is_empty());
        let presence =
            crate::motion::appear((self.id.clone(), "handles"), present, APPEAR, window, cx);
        let last = window
            .use_keyed_state((self.id, "handles-last"), cx, |_, _| {
                Rc::new(std::cell::RefCell::new(Vec::new()))
            })
            .read(cx)
            .clone();
        if !presence.should_render() {
            last.borrow_mut().clear();
            return div().into_any_element();
        }
        let opacity = presence.progress;
        deferred(
            canvas(
                {
                    let source = source.clone();
                    let last = last.clone();
                    move |_, window, cx| {
                        if !present {
                            return Vec::new();
                        }
                        let handles = Self::layout(&source, window, cx);
                        *last.borrow_mut() = handles
                            .iter()
                            .map(|handle| (handle.edge, handle.caret))
                            .collect();
                        handles
                    }
                },
                move |_, handles, window, cx| {
                    if present {
                        for handle in &handles {
                            Self::paint_handle(handle.edge, handle.caret, opacity, window, cx);
                        }
                        Self::listen(&handles, &source, &on_drag, window);
                    } else {
                        for (edge, caret) in last.borrow().iter() {
                            Self::paint_handle(*edge, *caret, opacity, window, cx);
                        }
                    }
                },
            )
            .absolute()
            .size_0(),
        )
        .with_priority(gpui_base::POPUP_PRIORITY)
        .into_any_element()
    }
}
