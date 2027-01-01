use crate::ui_prelude::*;
mod edit_menu;
mod handle;

use std::rc::Rc;

use fuju::{Point, Rect, Touch};
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SelectionEdge {
    Start,
    End,
}

pub(crate) struct TouchHandle;
impl TouchHandle {
    pub(crate) const EXTENT: f32 = 12.;
    pub(crate) fn hit_bounds(edge: SelectionEdge, caret: Rect) -> Rect {
        let dy = match edge {
            SelectionEdge::Start => caret.y - Self::EXTENT / 2.,
            SelectionEdge::End => caret.bottom() + Self::EXTENT / 2.,
        };
        Rect::new(caret.center().x - 16., dy - 16., 32., 32.)
    }
}

pub(crate) use edit_menu::{EditMenu, EditMenuItem};
pub(crate) use handle::{DragHandler, SelectionHandles, SnapshotSource};

#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TouchSelectionLayout {
    pub(crate) start: Rect,
    pub(crate) end: Rect,
    pub(crate) start_visible: bool,
    pub(crate) end_visible: bool,
    pub(crate) menu_open: bool,
    pub(crate) dragging: Option<SelectionEdge>,
}

impl TouchSelectionLayout {
    pub(crate) fn edge(&self, edge: SelectionEdge) -> Rect {
        match edge {
            SelectionEdge::Start => self.start,
            SelectionEdge::End => self.end,
        }
    }

    pub(crate) fn is_edge_visible(&self, edge: SelectionEdge) -> bool {
        match edge {
            SelectionEdge::Start => self.start_visible,
            SelectionEdge::End => self.end_visible,
        }
    }

    pub(crate) fn is_empty(&self) -> bool {
        self.start == self.end
    }

    pub(crate) fn bounds(&self) -> Option<Rect> {
        match (self.start_visible, self.end_visible) {
            (true, true) => Some(self.start.union(self.end)),
            (true, false) => Some(self.start),
            (false, true) => Some(self.end),
            (false, false) => None,
        }
    }
}

pub(crate) struct TouchSelectionOverlay {
    id: ViewKey,
    source: SnapshotSource,
    items: Vec<EditMenuItem>,
    on_drag: Option<DragHandler>,
}

impl TouchSelectionOverlay {
    pub(crate) fn new(
        id: impl Into<ViewKey>,
        source: impl Fn(&Surface, &ClientUi) -> Option<TouchSelectionLayout> + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            source: Rc::new(source),
            items: Vec::new(),
            on_drag: None,
        }
    }

    pub(crate) fn handles(
        mut self,
        on_drag: impl Fn(SelectionEdge, Touch, Point, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        self.on_drag = Some(Rc::new(on_drag));
        self
    }

    pub(crate) fn items(mut self, items: impl IntoIterator<Item = EditMenuItem>) -> Self {
        self.items.extend(items);
        self
    }

    pub(crate) fn into_elements(self, window: &Surface, cx: &ClientUi) -> Vec<Widget> {
        let mut elements = Vec::with_capacity(2);
        if let Some(on_drag) = self.on_drag {
            elements.push(
                SelectionHandles::new(self.id.clone(), self.source.clone(), on_drag).widget(),
            );
        }
        let Some(snapshot) = (self.source)(window, cx) else {
            return elements;
        };

        if let Some(mut anchor) = snapshot.bounds().filter(|_| !self.items.is_empty()) {
            if !snapshot.is_empty() {
                anchor.y -= TouchHandle::EXTENT;
                anchor.height += TouchHandle::EXTENT * 2.;
            }
            elements.push(
                EditMenu::new(self.id, anchor)
                    .open(snapshot.menu_open)
                    .items(self.items)
                    .widget(),
            );
        }
        elements
    }
}

#[cfg(test)]
mod tests {
    use crate::scene::{Component, Container as _, Decorate as _, IntoWidget, block};
    use crate::session::{Model, ModelCx, Surface};
    use crate::test_frames::{Driver, TestPage};

    use crate::touch_selection::{SelectionEdge, TouchHandle};
    use fuju::Touch;

    use crate::widgets::input::{Input, InputState, Textarea, TextareaState};

    struct Probe {
        input: Model<InputState>,
        textarea: Model<TextareaState>,
        multiline: bool,
    }

    impl Component for Probe {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block().pad(16.0).width(320.).child(if self.multiline {
                Textarea::new(&self.textarea).widget()
            } else {
                Input::new(&self.input).widget()
            })
        }
    }

    macro_rules! with_state {
        ($probe:expr, $cx:expr, |$state:ident| $body:expr) => {
            $probe.read_with($cx, |probe, cx| {
                if probe.multiline {
                    let $state = probe.textarea.read(cx);
                    $body
                } else {
                    let $state = probe.input.read(cx);
                    $body
                }
            })
        };
    }

    use crate::test_frames::{click_draw as tap, draw, long_press_at as long_press};
    fn mount(cx: &mut TestPage, multiline: bool) -> (Model<Probe>, &mut Driver) {
        cx.update(crate::test_client::init);
        let (probe, cx) = cx.mount(|window, cx| Probe {
            input: cx.model(|cx| InputState::new(window, cx).default_value("quick select value")),
            textarea: cx
                .model(|cx| TextareaState::new(window, cx).default_value("quick select value")),
            multiline,
        });
        cx.update(|_, cx| cx.set_reduce_motion(true));
        cx.flush();
        draw(cx);
        (probe, cx)
    }

    fn clipboard(cx: &mut Driver) -> Option<String> {
        cx.clipboard_text()
    }

    #[test]
    fn long_press_offers_the_edit_menu_whose_handles_drag() {
        let cx = &mut crate::test_frames::TestPage::new();
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        for multiline in [false, true] {
            let (probe, cx) = mount(cx, multiline);
            let first = with_state!(probe, cx, |state| state.range_to_bounds(&(0..1))).unwrap();
            long_press(cx, first.center());
            assert_eq!(
                with_state!(probe, cx, |state| state.selected_text().to_string()),
                "quick"
            );
            for item in ["edit-menu-cut", "edit-menu-copy", "edit-menu-paste"] {
                assert!(cx.bounds(item).is_some(), "{item} is offered");
            }

            tap(cx, "edit-menu-select-all");
            assert!(cx.bounds("edit-menu-select-all").is_none());

            tap(cx, "edit-menu-copy");
            assert_eq!(clipboard(cx).as_deref(), Some("quick select value"));
            assert!(cx.bounds("edit-menu").is_none());
            let snapshot =
                with_state!(probe, cx, |state| state.touch_selection()).expect("handles remain");

            let finger = TouchHandle::hit_bounds(SelectionEdge::Start, snapshot.start).center();
            cx.contact(1, Touch::Start, finger);
            let target = with_state!(probe, cx, |state| state.range_to_bounds(&(6..7))).unwrap();
            for phase in [Touch::Move, Touch::End] {
                cx.contact(1, phase, fuju::Point::new(target.x, finger.y));
                draw(cx);
            }
            assert!(cx.bounds("edit-menu").is_some());

            tap(cx, "edit-menu-cut");
            assert_eq!(
                with_state!(probe, cx, |state| state.value().to_string()),
                "quick "
            );
            assert_eq!(clipboard(cx).as_deref(), Some("select value"));
            assert!(with_state!(probe, cx, |state| state.touch_selection()).is_none());
            assert!(cx.bounds("edit-menu").is_none());
        }
    }
}
