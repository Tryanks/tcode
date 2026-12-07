use gpui::{
    AppContext as _, Context, Entity, IntoElement, Pixels, Render, Styled as _, WeakEntity, Window,
    div,
};

pub(crate) struct WidthFrame<V> {
    view: WeakEntity<V>,
    width: Option<Pixels>,
    hand: fn(&mut V, Pixels),
}

impl<V: Render> WidthFrame<V> {
    pub(crate) fn new(
        view: WeakEntity<V>,
        hand: fn(&mut V, Pixels),
        cx: &mut gpui::App,
    ) -> Entity<Self> {
        cx.new(|_| Self {
            view,
            width: None,
            hand,
        })
    }
}

impl<V: Render> Render for WidthFrame<V> {
    fn render(&mut self, _: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        let (frame, view, hand) = (cx.weak_entity(), self.view.clone(), self.hand);
        gpui::container_query(move |size, _, cx| {
            let Some(view) = view.upgrade() else {
                return div().size_full().into_any_element();
            };
            let handed = frame
                .update(cx, |frame, _| frame.width.replace(size.width))
                .ok()
                .flatten();
            if handed != Some(size.width) {
                view.update(cx, |view, _| hand(view, size.width));
            }
            view.into_any_element()
        })
    }
}
