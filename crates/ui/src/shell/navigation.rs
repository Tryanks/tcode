use super::*;

impl AppShell {
    pub(super) fn compact(&self, cx: &ClientUi) -> bool {
        self.window_state.read(cx).compact
    }

    pub(crate) fn wake_connection(&self, wake: tcode_client::recovery::Wake) {
        for link in self.links.iter().filter_map(Link::link) {
            link.wake(wake.clone());
        }
    }

    pub(super) fn sync_layout(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        let compact = crate::window_seam::window_is_compact(window, cx);
        let flipped = self.compact(cx) != compact
            && self
                .window_state
                .update(cx, |state, cx| state.set_compact(compact, cx));
        if flipped {
            self.layout_flipped = true;
            self.move_edge_back(Touch::Cancel, window, cx);
            self.page_back = None;
            if !compact {
                self.drop_leads(0, cx);
                self.release_leaving(cx);
            }
            if compact
                && self.destination(cx) == Destination::Threads
                && self.page_thread(cx).is_some()
            {
                self.window_state
                    .update(cx, |state, cx| state.go(Destination::Thread, cx));
            }
            self.sync_nav(NavMotion::Immediate, cx);
            cx.changed();
        }
    }

    pub(super) fn layout_part(&self, key: &'static str, element: impl IntoWidget) -> Widget {
        match &self.layout_reflow {
            Some(reflow) => reflow.part(key, element),
            None => element.widget(),
        }
    }

    pub(super) fn destination(&self, cx: &ClientUi) -> Destination {
        self.window_state.read(cx).destination()
    }

    pub(super) fn sync_nav(&mut self, motion: NavMotion, cx: &mut ModelCx<Self>) {
        let history = self.window_state.read(cx).history().to_vec();
        let common = self
            .pages
            .iter()
            .zip(&history)
            .take_while(|((mounted, _), target)| mounted == *target)
            .count();
        if common != history.len() || common != self.pages.len() {
            self.page_back = None;
            if let Some(swipe) = &mut self.back_swipe {
                swipe.finished = true;
                if let Some(sheet) = &swipe.sheet {
                    sheet.update(cx, |sheet, cx| {
                        sheet.dragging = false;
                        sheet.progress = 0.;
                        cx.invalidate(sheet.parent);
                    });
                }
            }
            let compact = self.compact(cx);
            self.changing = if motion == NavMotion::Animated && compact && !cx.reduce_motion() {
                self.pages.last().map(|(_, previous)| PageChange {
                    previous: previous.clone(),
                    pop: common == history.len(),
                    since: cx.clock().now(),
                })
            } else {
                None
            };
            self.pages.truncate(common);
            for &destination in &history[common..] {
                let shell = cx.weak();
                self.pages.push((
                    destination,
                    cx.model(|_| DestinationView { shell, destination }),
                ));
            }
            if motion == NavMotion::Animated
                && compact
                && history[common..].contains(&Destination::Thread)
                && let Some(column) = &self.column
            {
                column
                    .chat(cx)
                    .update(cx, |chat, cx| chat.restart_scene(cx));
            }
        } else if motion == NavMotion::Immediate {
            self.changing = None;
        }
        for link in &self.links {
            self.mark_on_screen(&link.store, cx);
        }
    }

    pub(super) fn mark_on_screen(&self, store: &Model<WorkspaceStore>, cx: &mut ClientUi) {
        let state = self.window_state.read(cx);
        let on_screen = if state.compact {
            state.destination() == Destination::Thread
        } else {
            state.route() == Route::Chat
        };
        store.update(cx, |store, cx| {
            store.set_conversation_on_screen(on_screen, cx);
        });
    }

    pub(super) fn blur_navigation(&self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if crate::window_seam::is_mobile(cx) {
            window.blur(cx);
        }
    }

    pub(super) fn go(&mut self, destination: Destination, cx: &mut ModelCx<Self>) {
        self.window_state
            .update(cx, |state, cx| state.go(destination, cx));
    }

    pub fn back(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> bool {
        if crate::window_seam::keyboard_covers_window(window) {
            window.blur(cx);
            return true;
        }
        if crate::overlay::dialog_open(window, cx) || cx.has_open_popup() {
            window.dispatch_action(Box::new(crate::shortcut::Cancel), cx);
            return true;
        }
        if self.window_state.read(cx).palette_open {
            self.window_state
                .update(cx, |state, cx| state.close_palette(cx));
            return true;
        }
        if self.window_state.read(cx).compact && self.destination(cx) == Destination::Thread {
            self.keep_lead_beneath(window, cx);
            let lead = self.column.as_ref().and_then(|column| column.leads.last());
            if let Some(lead) = lead {
                let lead_pane = self.pane_showing(&lead.thread, cx);
                self.pop_lead(cx);
                if let Some(pane) = lead_pane {
                    self.close_pane_into(&pane, |_, _| None, window, cx);
                }
                return true;
            }
        }
        if self.window_state.read(cx).compact
            && self.destination(cx) == Destination::Terminal
            && let Some(column) = &self.column
        {
            column
                .chat(cx)
                .update(cx, |chat, cx| chat.leave_terminal_page(cx));
        }
        let leaving_thread =
            self.window_state.read(cx).compact && self.destination(cx) == Destination::Thread;
        let consumed = self.window_state.update(cx, |state, cx| state.back(cx));
        if consumed
            && leaving_thread
            && self.destination(cx) == Destination::Threads
            && let Some(column) = &self.column
        {
            column
                .page()
                .update(cx, |pane, cx| pane.release_preview(cx));
        }
        consumed
    }
}
