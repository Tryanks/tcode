use super::super::*;

crate::tr_scope!("cut_off.");

impl Composer {
    pub(in super::super) fn render_cut_off(
        &mut self,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<Widget> {
        let thread = self
            .workspace_store
            .read(cx)
            .cut_off_for(self.session_id.as_deref());
        let shown = self
            .motion
            .shown(self.motion_key("cut-off"), thread, window, cx)?;
        let thread = shown.value.clone();
        let (sends_toggle, sends_body) =
            crate::cut_off::sends_disclosure(&thread.id, thread.sends(), window, cx);
        let compact = self.compact;
        let enabled = self.interactive(cx);
        let details = thread.details().join(" · ");
        let (continued, dismissed) = (thread.id.clone(), thread.id.clone());
        let row = kids!(
            hstack().fill_width().gap(4.0).items_center(),
            Icon::new(IconName::TriangleAlert)
                .xsmall()
                .ink(cx.theme().warning_foreground),
            vstack()
                .grow_min()
                .text_secondary(compact, cx)
                .child(block().fill_width().fg(cx).child(thread.headline()))
                .when(!details.is_empty(), |text| {
                    text.child(block().fill_width().child(details))
                }),
            sends_toggle,
            Button::new("cut-off-ignore")
                .motion(&self.button_motion())
                .dbg("cut-off-ignore")
                .ghost_xs()
                .touch(compact)
                .label(t!("dismiss"))
                .disabled(!enabled)
                .on_activate(cx.handler(move |this, _, _, cx| {
                    let ids = vec![dismissed.clone()];
                    this.workspace_store
                        .update(cx, |store, _| store.dismiss_cut_off(ids));
                })),
            Button::new("cut-off-continue")
                .motion(&self.button_motion())
                .dbg("cut-off-continue")
                .primary_xs()
                .touch(compact)
                .label(t!("continue"))
                .disabled(!enabled)
                .on_activate(cx.handler(move |this, _, _, cx| {
                    let ids = vec![continued.clone()];
                    this.workspace_store
                        .update(cx, |store, _| store.restore_cut_off(ids));
                }))
        );
        let panel = kids!(
            vstack()
                .fill_width()
                .pad_x(8.0)
                .gap(4.0)
                .dbg("cut-off-panel"),
            row,
            ..sends_body
        );
        Some(super::super::column_fold(&shown, panel))
    }
}
