use gpui::{
    AnyElement, App, Bounds, ContentMask, Element, ElementId, GlobalElementId, InspectorElementId,
    IntoElement, LayoutId, Pixels, Window,
};

pub(crate) fn whole(content: impl IntoElement) -> Whole {
    Whole {
        content: content.into_any_element(),
        cut: false,
    }
}

pub(crate) struct Whole {
    content: AnyElement,
    cut: bool,
}

impl Element for Whole {
    type RequestLayoutState = ();
    type PrepaintState = ();

    fn id(&self) -> Option<ElementId> {
        None
    }

    fn source_location(&self) -> Option<&'static std::panic::Location<'static>> {
        None
    }

    fn request_layout(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (LayoutId, ()) {
        (self.content.request_layout(window, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        bounds: Bounds<Pixels>,
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let clip = window.content_mask().bounds;
        let slack = gpui::px(0.5);
        self.cut = bounds.left() < clip.left() - slack || bounds.right() > clip.right() + slack;
        window.with_content_mask(self.cut.then(nothing), |window| {
            self.content.prepaint(window, cx)
        });
    }

    fn paint(
        &mut self,
        _: Option<&GlobalElementId>,
        _: Option<&InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        window.with_content_mask(self.cut.then(nothing), |window| {
            self.content.paint(window, cx)
        });
    }
}

fn nothing() -> ContentMask<Pixels> {
    ContentMask {
        bounds: Bounds::default(),
    }
}
