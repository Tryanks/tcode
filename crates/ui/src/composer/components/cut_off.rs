use super::super::*;

crate::tr_scope!("cut_off.");

impl Composer {
    pub(in super::super) fn render_cut_off(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<AnyElement> {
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
            h_flex().w_full().gap_1().items_center(),
            Icon::new(IconName::TriangleAlert)
                .xsmall()
                .text_color(cx.theme().warning_foreground),
            v_flex()
                .grow_min()
                .text_secondary(compact, cx)
                .child(div().w_full().fg(cx).child(thread.headline()))
                .when(!details.is_empty(), |text| {
                    text.child(div().w_full().child(details))
                }),
            sends_toggle,
            Button::new("cut-off-ignore")
                .motion(&self.button_motion())
                .dbg("cut-off-ignore")
                .ghost_xs()
                .touch(compact)
                .label(t!("dismiss"))
                .disabled(!enabled)
                .on_click(cx.listener(move |this, _, _, cx| {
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
                .on_click(cx.listener(move |this, _, _, cx| {
                    let ids = vec![continued.clone()];
                    this.workspace_store
                        .update(cx, |store, _| store.restore_cut_off(ids));
                }))
        );
        let panel = kids!(
            v_flex().w_full().px_2().gap_1().dbg("cut-off-panel"),
            row,
            ..sends_body
        );
        Some(super::super::column_fold(&shown, panel))
    }
}
