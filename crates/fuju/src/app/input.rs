use super::*;

impl Node {
    pub(super) fn publish_edit(&mut self, cx: &mut Cx, changed: bool) {
        let Some(editor) = &self.editor else { return };
        let editor = editor.borrow();
        if let Some(buffer) = self.edit_buffer {
            buffer.input(cx);
        }
        if let Some(value) = self.value
            && self.text.as_deref() != Some(editor.text())
        {
            value.set(cx, editor.text().to_owned());
        }
        if let Some(state) = self.editing {
            state.set(cx, self.layout.visible.then(|| editor.input_state()));
        }
        drop(editor);
        if changed {
            for f in &mut self.edits {
                f(cx);
            }
        }
    }
    pub(crate) fn publish_editing(&self, rt: &mut Runtime) -> bool {
        let Some(state) = self.editing else {
            return false;
        };
        let input = self.layout.visible.then(|| self.input_state()).flatten();
        rt.run(self.scope, |cx| state.set(cx, input))
    }
    pub(super) fn input_state(&self) -> Option<TextInputState> {
        if let Some(e) = &self.editor {
            Some(e.borrow().input_state())
        } else {
            self.custom.as_ref()?.text_input()
        }
    }
}
impl App {
    pub fn set_editing_convention(&mut self, convention: EditingConvention) {
        self.update_window(|w| w.convention = convention);
    }

    pub(super) fn apply_convention(&mut self, convention: EditingConvention) {
        let mut t = self.tree.borrow_mut();
        t.editing_convention = convention;
        t.changed = true;
        t.shortcuts_changed();
        for n in t.nodes.values_mut() {
            if let Some(e) = &mut n.editor {
                e.borrow_mut().convention = convention;
            }
        }
    }
    pub fn editing_convention(&self) -> EditingConvention {
        self.tree.borrow().editing_convention
    }

    pub fn text_input(&self, id: NodeId) -> Option<TextInputState> {
        let t = self.tree.borrow();
        let n = t.nodes.get(id)?;
        if n.layout.visible {
            n.input_state()
        } else {
            None
        }
    }
    pub fn apply_edit(&mut self, id: NodeId, edit: TextEdit) -> bool {
        if !self.begin_input() {
            return false;
        }
        let accepted = self.apply_edit_inner(id, edit);
        self.flush();
        accepted
    }
    pub(super) fn apply_edit_inner(&mut self, id: NodeId, edit: TextEdit) -> bool {
        if !self.in_scope(id) || !self.available(id) {
            return false;
        }
        self.send(id, &Event::Edit(edit), false)
    }
    pub(super) fn composing(&self, id: NodeId) -> bool {
        let t = self.tree.borrow();
        let n = &t.nodes[id];
        if let Some(editor) = &n.editor {
            editor.borrow().is_composing()
        } else {
            n.input_state().is_some_and(|s| s.marked.is_some())
        }
    }
    pub fn input_purpose(&self) -> Option<InputPurpose> {
        let t = self.tree.borrow();
        let n = t.nodes.get(self.focus?)?;
        if let Some(e) = &n.editor {
            let e = e.borrow();
            (!e.options.read_only).then_some(e.options.purpose)
        } else {
            let custom = n.custom.as_ref()?;
            match custom.text_input() {
                Some(state) => (!state.options.read_only).then_some(state.options.purpose),
                None => custom.caret().map(|_| InputPurpose::Text),
            }
        }
    }
    pub fn text_rects(&self, id: NodeId, range: Range<usize>) -> Vec<Rect> {
        let t = self.tree.borrow();
        let Some(n) = t.nodes.get(id).filter(|n| n.layout.visible) else {
            return vec![];
        };
        if let Some(custom) = &n.custom {
            return custom
                .text_rects(range)
                .into_iter()
                .map(|r| n.world.bounds(r))
                .collect();
        }
        let Some(g) = n.text_geometry() else {
            return vec![];
        };
        if range.is_empty() {
            vec![g.caret(TextHit {
                offset: range.start,
                affinity: Affinity::Downstream,
            })]
        } else {
            g.selection(range).collect()
        }
    }
    pub fn text_position(&self, id: NodeId, point: Point) -> Option<TextHit> {
        let t = self.tree.borrow();
        let n = t.nodes.get(id).filter(|n| n.layout.visible)?;
        if let Some(custom) = &n.custom {
            custom.text_position(n.world.inverse()?.point(point))
        } else {
            n.text_geometry()?.hit(point)
        }
    }
}

impl Target {
    pub fn edit(self, cx: &mut Cx, edit: TextEdit) {
        self.requests
            .update(cx, |q| q.push(ui::Request::Edit(self.id(), edit)))
    }
}
impl View<'_> {
    pub fn on_edit(self, f: impl FnMut(&mut Cx) + 'static) -> Self {
        self.tree.borrow_mut().nodes[self.id]
            .edits
            .push(Box::new(f));
        self
    }

    pub fn editing(&mut self) -> Read<Option<TextInputState>> {
        self.tree.borrow_mut().nodes[self.id]
            .editing
            .get_or_insert_with(|| self.rt.state(self.scope, None))
            .read()
    }
}
