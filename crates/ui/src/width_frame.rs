use crate::session::WeakModel;
use crate::ui_prelude::*;

pub(crate) struct WidthFrame<V: 'static> {
    view: WeakModel<V>,
    width: Option<f32>,
    hand: fn(&mut V, f32),
}

impl<V: Component> WidthFrame<V> {
    pub(crate) fn new(
        view: WeakModel<V>,
        hand: fn(&mut V, f32),
        cx: &mut crate::session::ClientUi,
    ) -> Model<Self> {
        cx.model(|_| Self {
            view,
            width: None,
            hand,
        })
    }
}

impl<V: Component> Component for WidthFrame<V> {
    fn view(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let (frame, view, hand) = (cx.weak(), self.view.clone(), self.hand);
        block()
            .fill()
            .on_layout(move |bounds, _, cx| {
                let handed = frame
                    .update(cx, |frame, _| frame.width.replace(bounds.width))
                    .ok()
                    .flatten();
                if handed != Some(bounds.width) {
                    let _ = view.update(cx, |view, cx| {
                        hand(view, bounds.width);
                        cx.changed();
                    });
                }
            })
            .child(self.view.upgrade())
    }
}
