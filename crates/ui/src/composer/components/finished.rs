use super::super::*;

crate::tr_scope!("control.finished.");

impl Composer {
    pub(in super::super) fn render_finished(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let work = self
            .session_id
            .as_deref()
            .and_then(|id| self.workspace_store.read(cx).thread_meta(id))
            .and_then(|meta| Some((meta.id.clone(), meta.finished_work()?.suggested)));
        let shown = self
            .motion
            .shown(self.motion_key("finished"), work, window, cx)?;
        let (id, suggested) = shown.value.clone();
        let compact = self.compact;
        let enabled = self.interactive(cx);
        let (kept, settled) = (id.clone(), id);
        let row = kids!(
            hstack().fill_width().gap(4.0).items_center(),
            Icon::new(IconName::CircleCheck)
                .xsmall()
                .ink(cx.theme().muted_foreground),
            block()
                .grow_min()
                .text_secondary(compact, cx)
                .child(if suggested {
                    t!("suggested")
                } else {
                    t!("armed")
                }),
            Button::new("finished-keep")
                .motion(&self.button_motion())
                .dbg("finished-keep")
                .ghost_xs()
                .touch(compact)
                .label(if suggested { t!("dismiss") } else { t!("keep") })
                .disabled(!enabled)
                .on_activate(cx.handler(move |this, _, _, cx| {
                    let id = kept.clone();
                    this.workspace_store
                        .update(cx, |store, _| store.dismiss_settle_suggestion(id));
                })),
            ..suggested.then(|| {
                Button::new("finished-settle")
                    .motion(&self.button_motion())
                    .dbg("finished-settle")
                    .primary_xs()
                    .touch(compact)
                    .label(t!("settle"))
                    .disabled(!enabled)
                    .on_activate(cx.handler(move |this, _, _, cx| {
                        let id = settled.clone();
                        this.workspace_store
                            .update(cx, |store, _| store.settle_session(id));
                    }))
            })
        );
        let panel = vstack()
            .fill_width()
            .pad_x(8.0)
            .dbg("finished-panel")
            .child(row);
        Some(super::super::column_fold(&shown, panel))
    }
}
