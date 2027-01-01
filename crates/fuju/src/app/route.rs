use super::*;

impl Event {
    fn local(&self, world: Affine) -> Self {
        let map = |p| world.inverse().unwrap_or_default().point(p);
        match *self {
            Self::PointerDown {
                position,
                button,
                modifiers,
            } => Self::PointerDown {
                position: map(position),
                button,
                modifiers,
            },
            Self::PointerDownOutside {
                position,
                button,
                modifiers,
            } => Self::PointerDownOutside {
                position: map(position),
                button,
                modifiers,
            },
            Self::PointerUp {
                position,
                button,
                modifiers,
            } => Self::PointerUp {
                position: map(position),
                button,
                modifiers,
            },
            Self::PointerMove(p) => Self::PointerMove(map(p)),
            Self::Drag {
                phase,
                position,
                ref data,
            } => Self::Drag {
                phase,
                position: map(position),
                data: data.clone(),
            },
            Self::Touch {
                id,
                phase,
                position,
            } => Self::Touch {
                id,
                phase,
                position: map(position),
            },
            Self::LongPress { position } => Self::LongPress {
                position: map(position),
            },
            Self::Pinch {
                phase,
                center,
                scale,
                rotation,
            } => Self::Pinch {
                phase,
                center: map(center),
                scale,
                rotation,
            },
            Self::Scroll { position, delta } => Self::Scroll {
                position: map(position),
                delta,
            },
            _ => self.clone(),
        }
    }
}
enum Dismiss {
    Escape,
    Outside(Option<NodeId>),
    Blur,
}
impl App {
    pub(super) fn sync_overlays(&mut self) -> bool {
        let current: Vec<_> = {
            let t = self.tree.borrow();
            t.overlays
                .iter()
                .filter(|&&id| {
                    t.nodes[id].layout.visible
                        && t.nodes[id].overlay.unwrap().options.mode == PopupMode::Modal
                })
                .copied()
                .collect()
        };
        let common = current
            .iter()
            .zip(&self.focus_stack)
            .take_while(|(a, (b, _))| *a == b)
            .count();
        if common == current.len() && common == self.focus_stack.len() {
            return false;
        }
        self.finish_drag(None);
        self.cancel_press();
        self.set_hover(None);
        let mut next = self.focus;
        while self.focus_stack.len() > common {
            next = self.focus_stack.pop().unwrap().1
        }
        for &popup in &current[common..] {
            self.focus_stack.push((popup, next));
            let t = self.tree.borrow();
            next = t
                .order
                .iter()
                .copied()
                .find(|id| {
                    let n = &t.nodes[*id];
                    n.focusable && n.effective_enabled && self.in_scope(*id)
                })
                .or(Some(popup));
        }
        self.focus_inner(next.filter(|id| self.available(*id)));
        true
    }
    pub(super) fn in_scope(&self, id: NodeId) -> bool {
        let t = self.tree.borrow();
        if t.overlays.is_empty() {
            return true;
        }
        let mut node = Some(id);
        while let Some(k) = node {
            let Some(n) = t.nodes.get(k) else {
                return false;
            };
            if let Some(overlay) = n.overlay {
                match overlay.options.mode {
                    PopupMode::Passive => return false,
                    PopupMode::Modal => {
                        return self
                            .focus_stack
                            .last()
                            .is_some_and(|&(scope, _)| scope == k);
                    }
                    PopupMode::NonModal => {}
                }
            }
            node = n.parent;
        }
        self.focus_stack.is_empty()
    }
    pub(super) fn release_inactive_targets(&mut self) -> bool {
        let stale = |id| !self.available(id) || !self.in_scope(id);
        let cancel = self.pressed.is_some_and(stale);
        let leave = self.hover.is_some_and(stale);
        let blur = self.focus.is_some_and(stale);
        if cancel {
            self.cancel_press()
        }
        if leave {
            self.set_hover(None)
        }
        if blur {
            self.focus_inner(None)
        }
        self.cancel_inactive_pan() || self.refresh_middle() || cancel || leave || blur
    }
    fn top_popup(&self) -> Option<NodeId> {
        let t = self.tree.borrow();
        t.overlays
            .iter()
            .rev()
            .copied()
            .find(|&id| t.nodes[id].layout.visible && self.in_scope(id))
    }

    fn dismiss(&mut self, reason: Dismiss) -> bool {
        let Some(id) = self.top_popup() else {
            return false;
        };
        let t = self.tree.borrow();
        let n = &t.nodes[id];
        let popup = n.overlay.unwrap();
        let options = popup.options;
        let close = match reason {
            Dismiss::Escape => options.dismiss_on_escape,
            Dismiss::Blur => options.dismiss_on_blur,
            Dismiss::Outside(hit) => {
                if self.path(hit).contains(&id) {
                    return false;
                }
                options.dismiss_on_outside
            }
        };
        if close {
            if let Some(open) = popup.open {
                self.rt.run(n.scope, |cx| open.set(cx, false));
            } else {
                drop(t);
                self.send(id, &Event::Dismiss, false);
                let mut tree = self.tree.borrow_mut();
                tree.nodes[id].hidden = true;
                tree.change(id, true);
            }
        }
        match reason {
            Dismiss::Outside(_) => options.mode == PopupMode::Modal,
            Dismiss::Escape => close,
            Dismiss::Blur => false,
        }
    }
    /// Whether the current, flushed UI has a system Back destination.
    /// A host can use this to register a platform callback only when needed.
    pub fn can_go_back(&self) -> bool {
        if self.rt.is_failed() {
            return false;
        }
        self.top_popup().is_some()
            || self.window_info().fullscreen
            || self.has_handler::<ui::NavigateBack>()
    }

    /// Offer system Back to the top popup, full screen, then the focus path.
    /// False leaves navigation to the host.
    pub fn go_back(&mut self) -> bool {
        if !self.begin_input() {
            return false;
        }
        let taken = self.back_inner();
        self.flush();
        taken
    }

    fn back_inner(&mut self) -> bool {
        if let Some(popup) = self.top_popup() {
            // A protected popup must never navigate the window underneath it.
            if !self.dismiss(Dismiss::Escape) {
                let path = self.path(Some(self.action_target()));
                if let Some(index) = path.iter().position(|id| *id == popup) {
                    self.action_path(&path[..=index], &ui::NavigateBack);
                }
            }
            return true;
        }
        if self.window_info().fullscreen {
            let window = self.window();
            self.rt
                .run(self.rt.root(), |cx| window.fullscreen(cx, false));
            return true;
        }
        self.action_inner(self.action_target(), &ui::NavigateBack)
    }

    /// Menu and command invocations follow the same logical focus chain as keys.
    pub fn action<A: 'static>(&mut self, action: A) -> bool {
        if !self.begin_input() {
            return false;
        }
        let handled = self.action_inner(self.action_target(), &action);
        self.flush();
        handled
    }
    /// Dispatch a typed action starting at this view. Returns false when the target is
    /// unavailable or no handler consumes it.
    pub fn action_at<A: 'static>(&mut self, id: NodeId, action: A) -> bool {
        if !self.begin_input() {
            return false;
        }
        let handled = self.available(id) && self.in_scope(id) && self.action_inner(id, &action);
        self.flush();
        handled
    }
    pub(super) fn action_target(&self) -> NodeId {
        self.focus
            .or_else(|| self.focus_stack.last().map(|p| p.0))
            .unwrap_or_else(|| self.tree.borrow().root)
    }

    /// Whether a handler for this type exists along the current focus path.
    /// A handler may still decline a particular value.
    pub fn has_action<A: 'static>(&mut self) -> bool {
        if !self.begin_input() {
            return false;
        }
        self.has_handler::<A>()
    }
    fn has_handler<A: 'static>(&self) -> bool {
        self.path(Some(self.action_target())).iter().any(|&id| {
            let t = self.tree.borrow();
            let node = &t.nodes[id];
            node.effective_enabled
                && node
                    .actions
                    .iter()
                    .any(|h| h.enabled && h.ty == std::any::TypeId::of::<A>())
        })
    }

    fn action_inner(&mut self, id: NodeId, action: &dyn std::any::Any) -> bool {
        self.action_path(&self.path(Some(id)), action)
    }
    fn action_path(&mut self, path: &[NodeId], action: &dyn std::any::Any) -> bool {
        let mut visit = |&id: &NodeId, capture: bool| {
            let mut t = self.tree.borrow_mut();
            let n = &mut t.nodes[id];
            if !n.effective_enabled || n.actions.is_empty() {
                return false;
            }
            self.rt.run(n.scope, |cx| {
                cx.key = self.key.clone();
                n.actions.iter_mut().any(|h| {
                    h.enabled
                        && h.capture == capture
                        && h.ty == action.type_id()
                        && (h.handle)(cx, action)
                })
            })
        };
        path.iter().rev().any(|id| visit(id, true)) || path.iter().any(|id| visit(id, false))
    }

    #[cfg(feature = "remote-web")]
    pub(crate) fn captured_shortcuts(&self, id: NodeId) -> Vec<Shortcut> {
        let mut keys = Vec::new();
        for ancestor in self.path(Some(id)).into_iter().rev() {
            let t = self.tree.borrow();
            let node = &t.nodes[ancestor];
            if !node.effective_enabled {
                continue;
            }
            keys.extend(
                node.captured_keys
                    .iter()
                    .rev()
                    .filter(|k| k.enabled)
                    .map(|k| k.shortcut.clone()),
            );
        }
        keys
    }

    fn shortcut(&mut self, id: NodeId, target: NodeId) -> bool {
        if self.pointer.prevent {
            return false;
        }
        let Some(key) = &self.key else { return false };
        let action = {
            let t = self.tree.borrow();
            let node = &t.nodes[id];
            if !node.effective_enabled {
                return false;
            }
            let Some(binding) = node.shortcuts.iter().rev().find(|b| {
                b.enabled
                    && b.shortcut.matches_press(key, t.editing_convention)
                    && (b.action.is_none() || !key.repeat || b.shortcut.repeat)
            }) else {
                return false;
            };
            binding.action.clone()
        };
        action.is_none_or(|a| self.action_inner(target, a.as_ref()))
    }
    pub(super) fn path(&self, mut node: Option<NodeId>) -> Vec<NodeId> {
        let tree = self.tree.borrow();
        let mut ids = vec![];
        while let Some(id) = node {
            let Some(n) = tree.nodes.get(id) else { break };
            if !n.fragment {
                ids.push(id)
            }
            if n.overlay
                .is_some_and(|p| p.options.mode == PopupMode::Modal)
            {
                break;
            }
            node = n.parent;
        }
        ids
    }
    /// Locate the frontmost eligible view at a logical window position using the latest
    /// placement.
    pub fn hit_test(&self, p: Point) -> Option<NodeId> {
        if self.rt.is_failed() {
            return None;
        }
        let t = self.tree.borrow();
        t.order.iter().rev().copied().find(|&id| {
            let n = &t.nodes[id];
            !n.skip_input
                && n.pointer_events == PointerEvents::Auto
                && n.viewport.contains(p)
                && n.clips.iter().all(|shape| shape.contains(p))
                && n.world.inverse().is_some_and(|inv| {
                    let local = inv.point(p);
                    Rect::from(n.local_size).contains(local)
                        && n.custom
                            .as_ref()
                            .is_none_or(|e| e.hit_test(local, n.local_size))
                })
        })
    }
    pub(super) fn available(&self, id: NodeId) -> bool {
        let t = self.tree.borrow();
        t.nodes
            .get(id)
            .is_some_and(|n| n.effective_enabled && n.layout.visible)
    }
    pub(super) fn interaction(&mut self, id: NodeId) {
        let within = self.window_focused && self.path(self.focus).contains(&id);
        let mut t = self.tree.borrow_mut();
        let Some(n) = t.nodes.get_mut(id) else { return };
        // A child can start observing its parent after the pointer entered.
        // Retain the current state even before anyone subscribes.
        n.input = Interaction {
            hovered: n.input.hovered,
            pressed: self.pressed == Some(id),
            focused: self.window_focused && self.focus == Some(id),
            focus_within: within,
            focus_visible: self.pointer.keyboard && self.window_focused && self.focus == Some(id),
        };
        if let Some(state) = n.interaction {
            self.rt.run(n.scope, |cx| state.set(cx, n.input));
        }
        if n.hot.is_some() || n.active.is_some() || n.editor.is_some() {
            t.change(id, false)
        } else {
            t.changed = true
        }
    }
    pub(super) fn send(&mut self, id: NodeId, event: &Event, capture: bool) -> bool {
        let mut tree = self.tree.borrow_mut();
        let convention = tree.editing_convention;
        let Some(n) = tree.nodes.get_mut(id) else {
            return false;
        };
        if !n.effective_enabled
            && !matches!(
                event,
                Event::Focus(false)
                    | Event::Hover(false)
                    | Event::PointerCancel
                    | Event::Pan {
                        phase: Touch::Cancel,
                        ..
                    }
            )
        {
            return false;
        }
        let mut inv = Invalidate::default();
        let mut info = self
            .pointer
            .info(self.pressed, self.hover, id, capture, n.bounds);
        if let Some(g) = n.text_geometry() {
            info.text_hit = g.hit(info.position);
        }
        let mut captured = false;
        let mut local_prevent = false;
        let prevented = if self.pointer.target.is_some() {
            &mut self.pointer.prevent
        } else {
            &mut local_prevent
        };
        let scroll_to = self.pointer.scroll_target;
        let handled = self.rt.run(n.scope, |cx| {
            cx.input = Some(info);
            if matches!(event, Event::Key { .. }) {
                cx.key = self.key.clone();
            }
            cx.prevent = *prevented;
            let event = event.local(n.world);
            let mut dispatch = |cx: &mut Cx| {
                if capture {
                    if n.capture.iter_mut().any(|f| f(cx, &event)) {
                        return true;
                    }
                    if let Some(input) = cx.key_input()
                        && let Some(binding) = n
                            .captured_keys
                            .iter_mut()
                            .rev()
                            .find(|k| k.enabled && k.shortcut.matches_press(input, convention))
                    {
                        if !input.repeat || binding.shortcut.repeat {
                            (binding.handler)(cx)
                        }
                        return true;
                    }
                    return false;
                }
                if n.events.iter_mut().any(|f| f(cx, &event)) {
                    return true;
                }
                if n.custom
                    .as_mut()
                    .is_some_and(|el| el.event(cx, &event, &mut inv))
                {
                    return true;
                }
                if cx.default_prevented() {
                    return false;
                }
                if let Some(editor) = &mut n.editor {
                    if cx.key_input().is_some_and(|key| key.ime_action.is_some()) {
                        return false;
                    }
                    if matches!(event, Event::PointerMove(_)) && self.pressed != Some(id) {
                        return false;
                    }
                    let event = event.local(Affine::translate(n.padding.x, n.padding.y));
                    let mut editor = editor.borrow_mut();
                    let before = editor.revision;
                    let selection = (editor.presented_selection(), editor.caret_hit());
                    let mut transfer = None;
                    let consumed =
                        editor.handle_deferred(&event, &n.text_layout, &mut transfer, info.clicks);
                    if let Some(op) = transfer {
                        self.transfer = Some((id, op));
                        return true;
                    }
                    if consumed || before != editor.revision {
                        let changed = before != editor.revision;
                        let moved = selection != (editor.presented_selection(), editor.caret_hit());
                        drop(editor);
                        n.publish_edit(cx, changed || moved);
                        if changed { inv.layout() } else { inv.paint() }
                    }
                    if consumed {
                        return true;
                    }
                }
                if let Event::Scroll { delta, .. } = event
                    && scroll_to == Some(id)
                    && n.scrollable
                    && n.user_scroll
                {
                    if n.scroll_by(delta) != Point::ZERO {
                        n.scroll_source = info.scroll_source;
                        inv.paint()
                    }
                    return true;
                }
                false
            };
            let handled = dispatch(cx);
            *prevented |= cx.default_prevented();
            if cx.keep_focus
                && matches!(
                    event,
                    Event::PointerDown {
                        button: Button::Primary,
                        ..
                    }
                )
            {
                self.pointer.keep_focus = true;
            }
            captured = cx.capture;
            handled
        });
        if captured {
            self.pointer.capture = Some(id)
        }
        if inv.paint {
            tree.change(id, inv.layout)
        }
        handled
    }
    pub(super) fn route(&mut self, path: &[NodeId], event: &Event) -> bool {
        self.pointer.target = path.first().copied();
        self.pointer.prevent = false;
        self.pointer.capture = None;
        let handled = (!matches!(event, Event::Scroll { .. })
            && path.iter().rev().any(|&id| self.send(id, event, true)))
            || path.iter().any(|&id| {
                self.send(id, event, false)
                    || matches!(event, Event::Key { down: true, .. }) && self.shortcut(id, path[0])
            });
        self.pointer.target = None;
        let prevented = self.pointer.prevent;
        self.pointer.prevent = false;
        self.pointer.prevented = prevented;
        if let Some(id) = self.pointer.capture.take()
            && matches!(
                event,
                Event::PointerDown {
                    button: Button::Primary,
                    ..
                } | Event::PointerMove(_)
            )
            && self.pressed.is_some()
            && self.pressed != Some(id)
        {
            self.cancel_press();
            self.pressed = Some(id);
            self.interaction(id);
        }
        handled || prevented
    }
    pub(super) fn set_hover(&mut self, next: Option<NodeId>) {
        if self.hover == next {
            return;
        }
        let new = self.path(next);
        let old = std::mem::replace(&mut self.hover_path, new.clone());
        self.hover = next;
        for (from, to, value) in [(&old, &new, false), (&new, &old, true)] {
            for &id in from {
                if to.contains(&id) {
                    continue;
                }
                let mut tree = self.tree.borrow_mut();
                let Some(n) = tree.nodes.get_mut(id) else {
                    continue;
                };
                n.input.hovered = value;
                drop(tree);
                self.interaction(id);
                self.send(id, &Event::Hover(value), false);
            }
        }
    }
    pub(super) fn focus_from_pointer(&mut self, path: &[NodeId], touch: bool) {
        if self.pointer.keep_focus {
            return;
        }
        let tree = self.tree.borrow();
        let mut focus = None;
        let mut action = false;
        for &id in path {
            let Some(n) = tree.nodes.get(id) else { return };
            if !n.focus_on_press {
                return;
            }
            action |= n.clickable;
            if n.focusable {
                focus = Some(id);
                break;
            }
            // Auxiliary actions such as a selection menu operate on the
            // current focus. Do not blur it or focus the popup's anchor.
            if n.overlay
                .is_some_and(|p| p.options.mode == PopupMode::NonModal)
            {
                return;
            }
        }
        // An inline suggestion can act on the marked text. Blurring on
        // pointer down would dismiss it before the activation arrives.
        if action && focus.is_none() {
            return;
        }
        drop(tree);
        if touch
            && let Some(id) = focus
            && self.focus == Some(id)
            && self.input_purpose().is_some()
        {
            self.queue_window_request(WindowRequest::ShowKeyboard(id));
        }
        self.focus_inner(focus.or_else(|| self.focus_stack.last().map(|a| a.0)));
    }
    pub(super) fn focus_inner(&mut self, next: Option<NodeId>) {
        if self.focus == next {
            return;
        }
        self.follow_caret = None;
        let new_path = self.path(next);
        let old_path = std::mem::replace(&mut self.focus_path, new_path.clone());
        if let Some(id) = self.focus.take() {
            self.interaction(id);
            self.send(id, &Event::Focus(false), false);
        }
        if let Some(id) = next {
            self.focus = Some(id);
            self.interaction(id);
            self.send(id, &Event::Focus(true), false);
            self.reveal(id)
        }
        for (from, to, value) in [(&old_path, &new_path, false), (&new_path, &old_path, true)] {
            for &id in from {
                if !to.contains(&id) {
                    self.interaction(id);
                    self.send(id, &Event::FocusWithin(value), false);
                }
            }
        }
    }
    /// Move keyboard focus to an available focusable target in the current scope. Pass `None` to
    /// clear it.
    pub fn focus(&mut self, target: Option<NodeId>) {
        if !self.begin_input() {
            return;
        }
        if let Some(id) = target
            && (!self.in_scope(id)
                || !self.available(id)
                || !self.tree.borrow().nodes[id].focusable)
        {
            return;
        }
        self.focus_inner(target);
        self.flush()
    }
    /// Scroll each containing viewport just far enough to show a descendant.
    pub fn reveal(&mut self, id: NodeId) {
        if let Some(rect) = self.bounds(id) {
            self.reveal_rect(&self.path(Some(id)), rect, None, None);
        }
    }
    pub(super) fn reveal_caret(&mut self) -> bool {
        let Some(id) = self.follow_caret.take() else {
            return false;
        };
        if self.focus != Some(id) {
            return false;
        }
        let Some(caret) = self.caret() else {
            return false;
        };
        let window = self.window_info();
        let screen = window.visual_viewport();
        let t = self.tree.borrow();
        // The first layout after a keyboard opens can have no scroll
        // range yet. Keep following through subsequent inset animations,
        // even if the caret was briefly visible on an intermediate frame.
        let field = if window.keyboard != Edges::ZERO {
            let mut adjusted = false;
            for &node in &self.focus_path {
                let Some(n) = t.nodes.get(node) else { continue };
                match n.scroll_source {
                    ScrollSource::Layout => (),
                    ScrollSource::Focus => adjusted |= node != id,
                    _ => return false, // Respect an explicit scroll.
                }
                if n.overlay.is_some() {
                    break;
                }
            }
            self.follow_caret = Some(id);
            if adjusted {
                return false; // Wait for the previous scroll to be published.
            }
            Some(t.nodes[id].bounds)
        } else {
            let view = t.nodes[id].viewport.intersection(screen);
            if caret.x >= view.x
                && caret.y >= view.y
                && caret.right() <= view.right()
                && caret.bottom() <= view.bottom()
            {
                return false;
            }
            None
        };
        drop(t);
        self.reveal_rect(&self.focus_path, caret, Some(screen), field);
        self.tree.borrow().changed
    }
    fn reveal_rect(
        &self,
        path: &[NodeId],
        mut rect: Rect,
        screen: Option<Rect>,
        mut field: Option<Rect>,
    ) {
        let mut t = self.tree.borrow_mut();
        // A popup has its own surface placement, even when it bubbles
        // events to its owner. Scrolling the owner cannot move its contents.
        let last = path
            .iter()
            .position(|id| t.nodes[*id].overlay.is_some())
            .map_or(path.len(), |i| i + 1);
        let Some(parents) = path.get(1..last) else {
            return;
        };
        let outer = parents.iter().rfind(|id| t.nodes[**id].scrollable);
        for parent in parents {
            let n = &mut t.nodes[*parent];
            if !n.scrollable {
                continue;
            }
            let Some(inv) = n.world.inverse() else {
                continue;
            };
            let local = inv.bounds(rect);
            let mut view = Rect::from(n.local_size);
            if outer == Some(parent)
                && let Some(screen) = screen
            {
                view = view.intersection(inv.bounds(screen));
                if view.is_empty() {
                    break;
                }
            }
            // Allow one line around a caret above the keyboard. In a short
            // viewport give up that margin before hiding any of the line.
            let margin = if field.is_some() {
                local.height.min((view.height - local.height).max(0.) * 0.5)
            } else {
                0.
            };
            let mut delta = Point::new(
                (local.right() - view.right()).max(0.).min(local.x - view.x),
                (local.bottom() - view.bottom() + margin)
                    .max(0.)
                    .min(local.y - view.y - margin),
            );
            if let Some(field) = field {
                // Keep a short editor fully visible when it fits.
                let bounds = inv.bounds(field);
                if bounds.height <= view.height
                    && bounds.y <= local.y
                    && local.bottom() <= bounds.bottom()
                {
                    delta.y = delta
                        .y
                        .max(bounds.bottom() - view.bottom())
                        .min(bounds.y - view.y);
                }
            }
            let moved = n.scroll_by(delta);
            if moved != Point::ZERO {
                n.scroll_source = ScrollSource::Focus;
                let shift = n.world.point(Point::ZERO) - n.world.point(moved);
                rect = rect.offset(shift);
                field = field.map(|r| r.offset(shift));
                t.changed = true;
            }
        }
    }
    /// Route [Event::Activate] to the given view and return whether it was handled.
    pub fn activate(&mut self, id: NodeId) -> bool {
        if !self.begin_input() {
            return false;
        }
        if !self.available(id) || !self.in_scope(id) {
            return false;
        }
        let handled = self.route(&self.path(Some(id)), &Event::Activate);
        self.flush();
        handled
    }
    fn tab(&mut self, backwards: bool) -> bool {
        let t = self.tree.borrow();
        let scope = self
            .path(self.focus)
            .into_iter()
            .find(|&id| t.nodes[id].tab_scope);
        let mut order: Vec<_> = t
            .order
            .iter()
            .copied()
            .filter(|&id| {
                t.nodes[id].focusable
                    && t.nodes[id].tab_index >= 0
                    && scope.is_none_or(|root| self.path(Some(id)).contains(&root))
                    && t.nodes[id].effective_enabled
                    && self.in_scope(id)
            })
            .collect();
        order.sort_by_key(|&id| {
            let index = t.nodes[id].tab_index;
            (index == 0, index)
        });
        if order.is_empty() {
            return false;
        }
        let len = order.len();
        let index = order.iter().position(|&id| Some(id) == self.focus);
        let next = if backwards {
            (index.unwrap_or(0) + len - 1) % len
        } else {
            index.map_or(0, |i| (i + 1) % len)
        };
        drop(t);
        self.focus_inner(Some(order[next]));
        true
    }
    pub(super) fn cancel_press(&mut self) {
        if let Some(id) = self.pressed.take() {
            self.interaction(id);
            self.send(id, &Event::PointerCancel, false);
        }
    }
    /// Dispatch input and settle resulting UI changes. Hosts with a system clipboard should use
    /// [Self::event_with_clipboard].
    pub fn event(&mut self, event: Event) -> bool {
        let mut copied = None;
        let handled = self.event_with_clipboard(event, |text| {
            copied = Some(text);
            true
        });
        if copied.is_some() {
            self.clipboard = copied;
        }
        handled
    }
    /// Dispatch an event with a synchronous clipboard writer. Return true
    /// from the writer only after the clipboard accepts the text. A failed
    /// cut is consumed and leaves the editor and its undo history untouched.
    pub fn event_with_clipboard(
        &mut self,
        event: Event,
        write: impl FnOnce(String) -> bool,
    ) -> bool {
        let input = match &event {
            Event::Key {
                key,
                down,
                modifiers,
                repeat,
            } => Some(KeyInput {
                key: key.clone(),
                down: *down,
                modifiers: *modifiers,
                repeat: *repeat,
                ..Default::default()
            }),
            _ => None,
        };
        self.dispatch_input(event, input, write)
    }

    /// Route a physical key without inserting its prospective text. The
    /// host delivers committed text separately in Event::Text.
    pub fn key_input(&mut self, input: KeyInput) -> bool {
        let mut copied = None;
        let handled = self.key_input_with_clipboard(input, |text| {
            copied = Some(text);
            true
        });
        if copied.is_some() {
            self.clipboard = copied;
        }
        handled
    }

    /// Route a key with its physical and logical details. The writer must report success before
    /// a cut deletes any text.
    pub fn key_input_with_clipboard(
        &mut self,
        input: KeyInput,
        write: impl FnOnce(String) -> bool,
    ) -> bool {
        self.dispatch_input(input.event(), Some(input), write)
    }

    fn dispatch_input(
        &mut self,
        event: Event,
        input: Option<KeyInput>,
        write: impl FnOnce(String) -> bool,
    ) -> bool {
        if !self.begin_input() {
            return false;
        }
        self.key = input.map(std::rc::Rc::new);
        let paste = matches!(&event, Event::Key { key, modifiers, down: true, .. }
            if self.editing_convention().command(key, *modifiers) == Some(TextCommand::Paste));
        let handled = self.dispatch(event);
        self.key = None;
        let handled = handled || paste && self.dispatch(Event::TextCommand(TextCommand::Paste));
        if let Some((id, op)) = self.transfer.take() {
            // No tree or runtime borrow crosses the platform call. Dispatch
            // stopped at the editor and structural updates are still queued.
            let text = {
                let t = self.tree.borrow();
                t.nodes[id]
                    .editor
                    .as_ref()
                    .unwrap()
                    .borrow()
                    .selected()
                    .to_owned()
            };
            if write(text) && matches!(op, edit::Transfer::Cut) {
                let mut t = self.tree.borrow_mut();
                let n = &mut t.nodes[id];
                let editor = n.editor.as_mut().unwrap();
                editor.borrow_mut().replace("");
                self.rt.run(n.scope, |cx| n.publish_edit(cx, true));
                t.change(id, true);
            }
        }
        self.flush();
        handled
    }
    // Run before a contact reaches its target, including its raw Touch::Start.
    // The dismissing view can disappear before the corresponding release.
    pub(super) fn outside_press(
        &mut self,
        hit: Option<NodeId>,
        position: Point,
        button: Button,
        modifiers: Modifiers,
    ) -> bool {
        if self.dismiss(Dismiss::Outside(hit)) {
            return true;
        }
        let path = self.path(hit);
        let listeners: Vec<_> = {
            let tree = self.tree.borrow();
            tree.order
                .iter()
                .rev()
                .copied()
                .filter(|&id| {
                    tree.nodes[id].watches_outside && !path.contains(&id) && self.in_scope(id)
                })
                .collect()
        };
        self.pointer.target = hit;
        self.pointer.prevent = false;
        let outside = Event::PointerDownOutside {
            position,
            button,
            modifiers,
        };
        let handled = listeners
            .into_iter()
            .any(|id| self.send(id, &outside, false));
        self.pointer.target = None;
        let prevented = std::mem::take(&mut self.pointer.prevent);
        handled || prevented
    }
    fn dispatch(&mut self, event: Event) -> bool {
        self.input_started(&event);
        if self.pointer.filters_release(&event) {
            return true;
        }
        if let Event::PointerDown {
            position,
            button,
            modifiers,
        } = event
        {
            let hit = self.hit_test(position).filter(|&id| self.in_scope(id));
            if self.outside_press(hit, position, button, modifiers) {
                self.pointer.suppress_release(button);
                return true;
            }
        }
        self.route_input(event)
    }
    pub(super) fn route_input(&mut self, event: Event) -> bool {
        // Until the input method commits, even a capture listener must not
        // submit the form or dismiss a popup on a composition key.
        if let Event::Key {
            key, down: true, ..
        } = &event
            && let Some(id) = self.focus
            && self.composing(id)
        {
            if key == "Escape" {
                self.apply_edit_inner(id, TextEdit::Cancel);
            }
            return true;
        }
        if let Some(pan) = self.pointer.middle {
            match &event {
                Event::PointerMove(_) => {
                    self.move_middle(pan);
                    return true;
                }
                Event::PointerUp {
                    button: Button::Middle,
                    ..
                } => {
                    self.end_middle();
                    self.set_hover(
                        self.hit_test(self.pointer_position())
                            .filter(|&id| self.in_scope(id) && self.available(id)),
                    );
                    return true;
                }
                Event::Key {
                    key, down: true, ..
                } if key == "Escape" => {
                    self.end_middle();
                    return true;
                }
                Event::PointerLeave
                | Event::PointerCancel
                | Event::Scroll { .. }
                | Event::WindowFocus(false) => self.end_middle(),
                _ => (),
            }
        }
        let root = self.tree.borrow().root;
        let target = match &event {
            Event::PointerDown { position, .. }
            | Event::PointerUp { position, .. }
            | Event::PointerMove(position)
            | Event::Scroll { position, .. } => {
                let hit = self.hit_test(*position).filter(|&id| self.in_scope(id));
                let target = hit.filter(|&id| self.available(id));
                if self.pointer.kind != PointerKind::Touch {
                    self.set_hover(target);
                }
                target
            }
            Event::PointerLeave => {
                self.set_hover(None);
                return false;
            }
            Event::PointerCancel => {
                self.finish_drag(None);
                self.cancel_contacts();
                self.cancel_press();
                return true;
            }
            Event::WindowFocus(value) => {
                self.window_focused = *value;
                let mut info = self.window_info();
                if info.focused != *value {
                    info.focused = *value;
                    self.publish_info(info);
                }
                self.tree.borrow_mut().changed = true;
                if let Some(id) = self.focus
                    && let Some(n) = self.tree.borrow_mut().nodes.get_mut(id)
                {
                    n.redraw = true;
                }
                if !value {
                    self.dismiss(Dismiss::Blur);
                    self.finish_drag(None);
                    self.cancel_contacts();
                    self.set_hover(None);
                    self.cancel_press()
                }
                for id in self.path(self.focus) {
                    self.interaction(id)
                }
                self.focus.or(Some(root))
            }
            _ => self
                .focus
                .or_else(|| self.focus_stack.last().map(|p| p.0))
                .or(Some(root)),
        };
        let path = self.path(target);
        match &event {
            Event::Key {
                key, down: true, ..
            } if key == "Escape" && self.drag_data().is_some() => {
                self.finish_drag(None);
                true
            }
            Event::Scroll { delta, .. } => {
                self.pointer.scroll_target = self.scroll_target(&path, *delta, false);
                self.route(&path, &event)
            }
            Event::Pinch { center, phase, .. } => self.route_pinch(*phase, *center, &event),
            Event::PointerDown {
                button: Button::Middle,
                position,
                ..
            } => self.route(&path, &event) || self.start_middle(&path, *position),
            Event::PointerDown {
                button: Button::Primary,
                ..
            } => {
                self.finish_drag(None);
                self.cancel_press();
                self.prepare_drag(&path, self.pointer_position());
                self.pressed = path
                    .iter()
                    .copied()
                    .find(|&id| {
                        let t = self.tree.borrow();
                        let n = &t.nodes[id];
                        n.pointer_events == PointerEvents::Auto
                            && (n.clickable
                                || n.editor.is_some()
                                || n.custom.is_some()
                                || n.active.is_some()
                                || n.interaction.is_some())
                    })
                    .or(target);
                if let Some(id) = self.pressed {
                    self.interaction(id)
                }
                self.pointer.keep_focus = false;
                let handled = self.route(&path, &event);
                self.pointer.suppress_tap = self.pointer.prevented;
                if !self.pointer.prevented && self.pointer.kind != PointerKind::Touch {
                    self.focus_from_pointer(&path, false);
                }
                handled
            }
            Event::PointerMove(p) if self.drag_data().is_some() || self.pressed.is_some() => {
                if self.drag_data().is_some()
                    || (self.pointer.kind == PointerKind::Mouse && self.start_drag(*p, false))
                {
                    self.drag_move(*p);
                    true
                } else {
                    self.route(&self.path(self.pressed), &event)
                }
            }
            Event::PointerUp {
                button: Button::Primary,
                ..
            } => {
                self.drag.candidate = None;
                if self.drag_data().is_some() {
                    self.finish_drag(Some(self.pointer_position()));
                    return true;
                }
                let Some(id) = self.pressed.take() else {
                    return self.route(&path, &event);
                };
                self.interaction(id);
                let captured = self.path(Some(id));
                let handled = self.route(&captured, &event);
                if !handled
                    && !self.pointer.suppress_tap
                    && path.contains(&id)
                    && captured
                        .iter()
                        .any(|&i| self.tree.borrow().nodes[i].clickable)
                {
                    return self.route(&captured, &Event::Activate);
                }
                handled
            }
            Event::Key {
                key,
                down: true,
                modifiers,
                repeat,
                ..
            } => {
                if self.route(&path, &event) {
                    return true;
                }
                if key == "Escape" && self.dismiss(Dismiss::Escape) {
                    return true;
                }
                if key == "BrowserBack" && *modifiers == Modifiers::default() {
                    return if *repeat {
                        self.can_go_back()
                    } else {
                        self.back_inner()
                    };
                }
                if key == "Tab" && !modifiers.ctrl && !modifiers.meta {
                    return self.tab(modifiers.shift);
                }
                if matches!(key.as_str(), "Enter" | " " | "Space")
                    && self
                        .focus
                        .is_some_and(|id| self.tree.borrow().nodes[id].clickable)
                {
                    return !repeat && self.route(&path, &Event::Activate);
                }
                self.scroll_key(&path, key, *modifiers)
            }
            _ => self.route(&path, &event),
        }
    }
}

impl App {
    fn scroll_by(&mut self, id: NodeId, delta: Point) {
        let mut tree = self.tree.borrow_mut();
        let node = &mut tree.nodes[id];
        if node.scrollable && node.scroll_by(delta) != Point::ZERO {
            node.scroll_source = ScrollSource::Program;
            tree.changed = true;
        }
    }
    pub(super) fn has_requests(&self) -> bool {
        let requests = self.tree.borrow().requests;
        self.rt.peek(|rx| requests.with(rx, |q| !q.is_empty()))
    }
    pub(super) fn deliver_requests(&mut self) -> bool {
        if !self.has_requests() {
            return false;
        }
        let queue = self.tree.borrow().requests;
        let requests = self
            .rt
            .run(self.rt.root(), |cx| queue.update(cx, std::mem::take));
        for req in requests {
            match req {
                ui::Request::Window(request) => self.queue_window_request(request),
                ui::Request::After(entry) => self.after_requests.push(entry),
                ui::Request::Focus(id)
                    if self.available(id)
                        && self.in_scope(id)
                        && self.tree.borrow().nodes[id].focusable =>
                {
                    self.focus_inner(Some(id))
                }
                ui::Request::Blur(id) if self.focus == Some(id) => self.focus_inner(None),
                ui::Request::Reveal(id) if self.available(id) && self.in_scope(id) => {
                    self.reveal(id)
                }
                ui::Request::Scroll(id, p) if self.available(id) => self.scroll_to(id, p),
                ui::Request::ScrollBy(id, p) if self.available(id) => self.scroll_by(id, p),
                ui::Request::ScrollAt(id, point, delta)
                    if self.available(id) && self.in_scope(id) =>
                {
                    let path = self.path(self.hit_test(point));
                    if path.contains(&id)
                        && let Some(scroller) = self.scroll_target(&path, delta, true)
                    {
                        self.scroll_by(scroller, delta);
                    }
                }
                ui::Request::Edit(id, edit) => {
                    self.apply_edit_inner(id, edit);
                }
                ui::Request::Hold(id) => self.hold(id),
                ui::Request::ScrollMotion(id, serial, delta) => {
                    self.apply_motion(id, serial, delta)
                }
                ui::Request::FocusAction(action) => {
                    self.action_inner(self.action_target(), action.as_ref());
                }
                ui::Request::Action(id, action) if self.available(id) && self.in_scope(id) => {
                    self.action_inner(id, action.as_ref());
                }
                ui::Request::List(id, request) => self.tree.borrow_mut().request_list(id, request),
                _ => {}
            }
        }
        true
    }
}
