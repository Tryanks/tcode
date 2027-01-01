use super::*;

impl TerminalDrawer {
    pub(super) fn render_split_body(
        &mut self,
        terminals: &[(u64, Rc<crate::store::ClientTerminal>)],
        active_id: Option<u64>,
        active_split: Option<tcode_protocol::TerminalSplitStatus>,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Widget {
        if active_split.is_some() {
            self.last_split = active_split;
        }
        let direction = active_split
            .or(self.last_split)
            .map_or(TerminalSplitDirection::Horizontal, |split| split.direction);
        let axis = match direction {
            TerminalSplitDirection::Horizontal => crate::scene::Axis::Horizontal,
            TerminalSplitDirection::Vertical => crate::scene::Axis::Vertical,
        };
        self.split_glide.turn(axis);
        let axis_ix = usize::from(axis == crate::scene::Axis::Vertical);
        let reduced = cx.reduce_motion();
        let state = self.split_states[axis_ix].clone();
        let body_size = self.body_size.get();
        let extent = match axis {
            crate::scene::Axis::Horizontal => body_size.width,
            crate::scene::Axis::Vertical => body_size.height,
        };
        let half = ((extent - 1.) / 2.).max(0.);
        let rest = if active_split.is_some() {
            (extent - 1. - half).max(0.)
        } else {
            extent
        };
        let frame = self.split_glide.sample(
            &[
                crate::motion::resize_glide::Panel::sized(rest, true),
                crate::motion::resize_glide::Panel::sized(half, active_split.is_some()),
            ],
            !reduced,
            &state,
            window,
            cx,
        );
        let (first, second) = match (active_split, self.last_split) {
            (Some(split), _) => (Some(split.first), Some(split.second)),
            (None, Some(last)) => (
                active_id,
                Some(if active_id == Some(last.first) {
                    last.second
                } else {
                    last.first
                }),
            ),
            (None, None) => (active_id, None),
        };
        let paired = frame.mounted(1);
        let gutter = |pane: Widget, leading: bool| {
            block()
                .dbg(if leading {
                    "terminal-pane-first"
                } else {
                    "terminal-pane-second"
                })
                .fill()
                .when(paired, |pane| match (axis, leading) {
                    (crate::scene::Axis::Horizontal, true) => pane.pad_right(2.),
                    (crate::scene::Axis::Horizontal, false) => pane.pad_left(2.),
                    (crate::scene::Axis::Vertical, true) => pane.pad_bottom(2.),
                    (crate::scene::Axis::Vertical, false) => pane.pad_top(2.),
                })
                .child(pane)
                .widget()
        };
        let starting =
            crate::motion::CrossFade::binary("terminal-starting", first.is_some(), window, cx);
        let full = self
            .workspace_store
            .read(cx)
            .session_status_for(self.session_id.as_deref(), cx)
            .is_some_and(|status| {
                status.terminals.len() + status.command_terminals.len() >= MAX_TERMINALS_PER_SESSION
            });
        let mut layers = Vec::new();
        if starting.shows(0) {
            layers.push((
                0,
                if full {
                    let count = MAX_TERMINALS_PER_SESSION;
                    vstack()
                        .fill()
                        .font_family(cx.theme().font_family.clone())
                        .child(material::empty_state(
                            Icon::new(IconName::SquareTerminal),
                            t!("max_reached", count = count),
                            t!("held_by_commands", count = count),
                            cx,
                        ))
                        .widget()
                } else {
                    block()
                        .pad(cx.theme().tokens.spacing.md)
                        .child(t!("starting"))
                        .widget()
                },
            ));
        }
        if let Some(id) = first {
            layers.push((
                1,
                block()
                    .fill()
                    .child(self.render_terminal(id, terminals, active_id, cx))
                    .widget(),
            ));
        }
        let first = starting.fill().render(layers).fill().widget();
        let first = Pane::new(
            frame.range(0, crate::widgets::split::MIN_PANE..f32::MAX),
            frame.hold(0, gutter(first, true)),
        );
        let second = second.filter(|_| paired).map(|id| {
            let pane = self.render_terminal(id, terminals, active_id, cx);
            Pane::new(
                frame.range(1, crate::widgets::split::MIN_PANE..f32::MAX),
                frame.hold(1, gutter(pane, false)),
            )
        });
        Split::new(("terminal-split", axis_ix), axis, &state, first, second)
            .on_reset(|state, cx| state.update(cx, |state, cx| state.halve(cx)))
            .widget()
    }
}
