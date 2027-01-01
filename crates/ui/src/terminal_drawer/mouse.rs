use super::*;

impl TerminalDrawer {
    pub(super) fn grid_point_and_side(
        &self,
        terminal_id: u64,
        position: fuju::Point,
    ) -> Option<((usize, usize), SelectionSide)> {
        let geometry = *self.grid_bounds.borrow().get(&terminal_id)?;
        Some(grid_point_and_side(
            f32::from(position.x - geometry.bounds.x),
            f32::from(position.y - geometry.bounds.y),
            geometry.cols,
            geometry.rows,
            geometry.cell_width,
            geometry.cell_height,
        ))
    }

    pub(super) fn terminal_mouse_down(
        &mut self,
        terminal_id: u64,
        event: &Pointer,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.focus_handle.focus(window, cx);
        self.pointer_button = Some(event.button);
        cx.capture_pointer();
        if event.button == PointerButton::Middle {
            cx.stop_propagation();
        }
        let Some((point, side)) = self.grid_point_and_side(terminal_id, event.position) else {
            return;
        };
        if self.alone.is_none() {
            self.workspace_store.update(cx, |store, _cx| {
                store
                    .activate_terminal_for(self.session_id.clone().unwrap_or_default(), terminal_id)
            });
        }
        let workspace_store = self.workspace_store.clone();
        let mut stop_propagation = false;
        #[cfg(all(target_os = "linux", feature = "native"))]
        let primary_text = (event.button == PointerButton::Middle
            && cx.has_global::<fuju::native::Clipboard>())
        .then(|| cx.global_mut::<fuju::native::Clipboard>().read_primary())
        .flatten();
        workspace_store.read(cx).with_terminal_workspace_for(
            self.session_id.as_deref(),
            |workspace| {
                if let Some(entry) = workspace.terminal(terminal_id) {
                    let mode = entry.terminal.mode();
                    if mappings::routes_mouse(mode, event.modifiers.shift) {
                        if let Some(button) = term_mouse_button(event.button)
                            && let Some(bytes) = mappings::mouse_button_report(
                                GridPoint {
                                    row: point.0,
                                    column: point.1,
                                },
                                button,
                                term_modifiers(event.modifiers),
                                true,
                                mode,
                            )
                        {
                            entry.terminal.write_raw(bytes);
                        }
                        if event.button == PointerButton::Secondary {
                            stop_propagation = true;
                        }
                        return;
                    }
                    if event.button == PointerButton::Secondary {
                        if entry.terminal.selected_text().is_none() {
                            entry
                                .terminal
                                .start_selection(SelectionKind::Semantic, point, side);
                        }
                        return;
                    }
                    #[cfg(all(target_os = "linux", feature = "native"))]
                    if event.button == PointerButton::Middle {
                        if let Some(text) = primary_text {
                            let text =
                                prepare_terminal_paste(&text, mode.contains(Mode::BRACKETED_PASTE));
                            entry.terminal.write_input(text.into_bytes());
                        }
                        return;
                    }
                    if event.button != PointerButton::Primary {
                        return;
                    }
                    if terminal_link_modifier(event.modifiers, cx.apple_keys())
                        && let Some(link) = entry.terminal.hyperlink_at(point.0, point.1)
                    {
                        self.pressed_link = Some((terminal_id, link.url));
                        return;
                    }
                    let action = self.selection_drag.on_down(
                        terminal_id,
                        ScreenPoint {
                            x: f32::from(event.position.x),
                            y: f32::from(event.position.y),
                        },
                        point,
                        side,
                        event.clicks.into(),
                        event.modifiers.shift,
                    );
                    match action {
                        SelectionDragAction::None => {}
                        SelectionDragAction::ClearAndWait => entry.terminal.clear_selection(),
                        SelectionDragAction::Start { kind, point, side } => {
                            entry.terminal.start_selection(kind, point, side);
                        }
                        SelectionDragAction::Update { point, side } => {
                            entry.terminal.update_selection(point, side);
                        }
                        SelectionDragAction::StartSimpleAndUpdate { .. } => {
                            unreachable!("mouse down cannot start a drag")
                        }
                    }
                }
            },
            cx,
        );
        if stop_propagation {
            cx.stop_propagation();
        }
        cx.changed();
    }

    pub(super) fn terminal_mouse_move(
        &mut self,
        terminal_id: u64,
        event: &Pointer,
        _window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let Some((point, _)) = self.grid_point_and_side(terminal_id, event.position) else {
            self.hovered_link = None;
            return;
        };
        if self.selection_drag.pressed_on(terminal_id) {
            self.drag_selection(terminal_id, event, cx);
        }
        let now = cx.clock().now();
        let workspace_store = self.workspace_store.clone();
        workspace_store.read(cx).with_terminal_workspace_for(
            self.session_id.as_deref(),
            |workspace| {
                let Some(entry) = workspace.terminal(terminal_id) else {
                    return;
                };
                let mode = entry.terminal.mode();
                if mappings::routes_mouse(mode, event.modifiers.shift) {
                    if self
                        .selection_drag
                        .should_report_mouse_move(terminal_id, point)
                        && let Some(bytes) = mappings::mouse_move_report(
                            GridPoint {
                                row: point.0,
                                column: point.1,
                            },
                            self.pointer_button.and_then(term_mouse_button),
                            term_modifiers(event.modifiers),
                            mode,
                        )
                    {
                        entry.terminal.write_raw(bytes);
                    }
                    return;
                }
                if terminal_link_modifier(event.modifiers, cx.apple_keys()) {
                    if self
                        .last_link_hover
                        .is_none_or(|last| now - last >= Duration::from_millis(16))
                    {
                        self.last_link_hover = Some(now);
                        self.hovered_link = entry
                            .terminal
                            .hyperlink_at(point.0, point.1)
                            .map(|link| (terminal_id, link));
                    }
                } else {
                    self.hovered_link = None;
                }
            },
            cx,
        );
        cx.changed();
    }

    pub(super) fn drag_selection(
        &mut self,
        terminal_id: u64,
        event: &Pointer,
        cx: &mut ModelCx<Self>,
    ) {
        if self.pointer_button != Some(PointerButton::Primary) {
            self.end_selection_drag(terminal_id, cx);
            return;
        }
        if terminal_link_modifier(event.modifiers, cx.apple_keys()) {
            return;
        }
        let Some(geometry) = self.grid_bounds.borrow().get(&terminal_id).copied() else {
            return;
        };
        let Some((point, side)) = self.grid_point_and_side(terminal_id, event.position) else {
            return;
        };
        let action = self.selection_drag.on_move(
            terminal_id,
            ScreenPoint {
                x: f32::from(event.position.x),
                y: f32::from(event.position.y),
            },
            point,
            side,
        );
        let scrolls = self.workspace_store.read(cx).with_terminal_workspace_for(
            self.session_id.as_deref(),
            |workspace| {
                let entry = workspace.terminal(terminal_id)?;
                match action {
                    SelectionDragAction::None => return None,
                    SelectionDragAction::StartSimpleAndUpdate {
                        anchor,
                        anchor_side,
                        point,
                        side,
                    } => {
                        entry
                            .terminal
                            .start_selection(SelectionKind::Simple, anchor, anchor_side);
                        entry.terminal.update_selection(point, side);
                    }
                    SelectionDragAction::Update { point, side } => {
                        entry.terminal.update_selection(point, side);
                    }
                    SelectionDragAction::ClearAndWait | SelectionDragAction::Start { .. } => {
                        unreachable!("unexpected mouse move action")
                    }
                }
                Some(
                    !entry.terminal.mode().contains(Mode::ALT_SCREEN)
                        && entry.terminal.history_size() > 0,
                )
            },
            cx,
        );
        let Some(Some(scrolls)) = scrolls else {
            return;
        };
        let delta = scrolls
            .then(|| crate::scroll::EdgeScroll::speed(event.position.y, geometry.bounds))
            .flatten();
        self.drag_scroll.pointer = Some(event.position);
        self.drag_scroll.set(delta, cx, move |delta, drawer, cx| {
            drawer.drag_scroll_tick(terminal_id, delta, cx)
        });
        cx.changed();
    }

    pub(super) fn drag_scroll_tick(
        &mut self,
        terminal_id: u64,
        delta: f32,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(position) = self.drag_scroll.pointer else {
            return;
        };
        let Some((point, side)) = self.grid_point_and_side(terminal_id, position) else {
            return;
        };
        let lines = self.whole_lines(terminal_id, -f32::from(delta));
        self.workspace_store.read(cx).with_terminal_workspace_for(
            self.session_id.as_deref(),
            |workspace| {
                if let Some(entry) = workspace.terminal(terminal_id) {
                    entry.terminal.scroll(lines);
                    entry.terminal.update_selection(point, side);
                }
            },
            cx,
        );
        cx.changed();
    }

    pub(super) fn end_selection_drag(&mut self, terminal_id: u64, cx: &mut ModelCx<Self>) {
        self.drag_scroll.stop();
        if self.selection_drag.on_up(terminal_id) {
            #[cfg(all(target_os = "linux", feature = "native"))]
            if let Some(text) = self
                .workspace_store
                .read(cx)
                .with_terminal_workspace_for(
                    self.session_id.as_deref(),
                    |workspace| {
                        workspace
                            .terminal(terminal_id)
                            .and_then(|entry| entry.terminal.selected_text())
                            .map(|selection| selection.text)
                    },
                    cx,
                )
                .flatten()
            {
                if cx.has_global::<fuju::native::Clipboard>() {
                    cx.global_mut::<fuju::native::Clipboard>()
                        .write_primary(text);
                }
            }
        }
        cx.changed();
    }

    pub(super) fn terminal_mouse_up(
        &mut self,
        terminal_id: u64,
        event: &Pointer,
        _window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        self.pointer_button = None;
        let released_url = self
            .grid_point_and_side(terminal_id, event.position)
            .and_then(|(point, _side)| {
                self.workspace_store
                    .read(cx)
                    .with_terminal_workspace_for(
                        self.session_id.as_deref(),
                        |workspace| {
                            let entry = workspace.terminal(terminal_id)?;
                            let mode = entry.terminal.mode();
                            if mappings::routes_mouse(mode, event.modifiers.shift) {
                                if let Some(button) = term_mouse_button(event.button)
                                    && let Some(bytes) = mappings::mouse_button_report(
                                        GridPoint {
                                            row: point.0,
                                            column: point.1,
                                        },
                                        button,
                                        term_modifiers(event.modifiers),
                                        false,
                                        mode,
                                    )
                                {
                                    entry.terminal.write_raw(bytes);
                                }
                            } else if event.button == PointerButton::Primary
                                && terminal_link_modifier(event.modifiers, cx.apple_keys())
                            {
                                let released = entry
                                    .terminal
                                    .hyperlink_at(point.0, point.1)
                                    .map(|link| link.url);
                                if let (Some((pressed_id, pressed)), Some(released)) =
                                    (self.pressed_link.take(), released)
                                    && pressed_id == terminal_id
                                    && pressed == released
                                {
                                    return Some(released);
                                }
                            }
                            None
                        },
                        cx,
                    )
                    .flatten()
            });
        if let Some(released_url) = released_url {
            cx.open_url(&released_url);
        }
        self.end_selection_drag(terminal_id, cx);
        self.pressed_link = None;
    }
}
