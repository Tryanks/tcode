use super::{InlineToken, TokenRange};
use crate::{
    scene::Focusable,
    session::{ClientUi, Emits, Focus, ModelCx, Surface},
    touch_selection::{SelectionEdge, TouchSelectionLayout},
};
use fuju::{
    Affinity, Editor, InputPurpose, Point, Rect, ReturnKey, TextEdit, TextHit, TextSelection, Touch,
};
use smol_str::SmolStr;
use std::ops::Range;

pub type InputState = FieldState<false>;
pub type TextareaState = FieldState<true>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InputEvent {
    Change,
    Focus,
    Blur,
    PressEnter { shift: bool, secondary: bool },
}

#[derive(Clone, Debug)]
pub struct Replacement {
    pub range: Range<usize>,
    pub end: usize,
}

#[derive(Clone, Copy)]
pub(super) struct Number {
    pub step: f64,
    pub min: f64,
    pub max: f64,
}

#[derive(Clone, Copy)]
pub(crate) struct PasteTarget {
    revision: u64,
    selection: TextSelection,
}

pub struct FieldState<const MULTI: bool> {
    pub(super) focus: Focus,
    pub(super) buffer: std::rc::Rc<std::cell::RefCell<Editor>>,
    pub(super) placeholder: SmolStr,
    pub(super) lines: (usize, usize),
    pub(super) submit: bool,
    pub(super) number: Option<Number>,
    pub(super) tokens: Vec<TokenRange>,
    pub(super) disabled: bool,
    pub(super) touch: bool,
    pub(super) menu: bool,
    drag: Option<(SelectionEdge, f32)>,
    committed: SmolStr,
    selection: TextSelection,
    marked: Option<Range<usize>>,
    revision: u64,
}

impl<const M: bool> Emits<InputEvent> for FieldState<M> {}
impl<const M: bool> Emits<Replacement> for FieldState<M> {}

impl<const M: bool> Focusable for FieldState<M> {
    fn focus_handle(&self, _: &ClientUi) -> Focus {
        self.focus.clone()
    }
}

impl<const M: bool> FieldState<M> {
    pub fn new(_: &mut Surface, cx: &mut ModelCx<Self>) -> Self {
        let mut editor = Editor::default();
        editor.multiline = M;
        Self {
            focus: cx.focus_handle().tab_stop(true),
            buffer: std::rc::Rc::new(std::cell::RefCell::new(editor)),
            placeholder: SmolStr::default(),
            lines: if M { (1, usize::MAX) } else { (1, 1) },
            submit: !M,
            number: None,
            tokens: Vec::new(),
            disabled: false,
            touch: false,
            menu: false,
            drag: None,
            committed: SmolStr::default(),
            selection: TextSelection::default(),
            marked: None,
            revision: 0,
        }
    }

    pub fn default_value(mut self, text: impl AsRef<str>) -> Self {
        self.committed = SmolStr::new(text.as_ref());
        self.selection = TextSelection::caret(self.committed.len());
        self.buffer.borrow_mut().sync(&self.committed);
        self.buffer
            .borrow_mut()
            .select(self.committed.len(), self.committed.len());
        self
    }

    pub fn placeholder(mut self, value: impl Into<SmolStr>) -> Self {
        self.placeholder = value.into();
        self
    }

    pub fn masked(self, mask: bool) -> Self {
        self.buffer.borrow_mut().options.purpose = if mask {
            InputPurpose::Password
        } else {
            InputPurpose::Text
        };
        self
    }

    pub fn autocorrect(self, enabled: bool) -> Self {
        self.buffer.borrow_mut().options.autocorrect = enabled;
        self
    }
    pub fn input_action(self, action: ReturnKey) -> Self {
        self.buffer.borrow_mut().options.return_key = action;
        self
    }
    pub fn auto_grow(mut self, min: usize, max: usize) -> Self {
        self.lines = (min, max.max(min));
        self
    }
    pub fn submit_on_enter(mut self, submit: bool) -> Self {
        self.submit = submit;
        self
    }
    pub fn step(mut self, step: f64) -> Self {
        self.number = Some(Number {
            step,
            min: f64::NEG_INFINITY,
            max: f64::INFINITY,
        });
        self.buffer.borrow_mut().options.purpose = InputPurpose::Decimal;
        self
    }
    pub fn min(mut self, min: impl Into<f64>) -> Self {
        if let Some(n) = &mut self.number {
            n.min = min.into();
        }
        self
    }
    pub fn max(mut self, max: impl Into<f64>) -> Self {
        if let Some(n) = &mut self.number {
            n.max = max.into();
        }
        self
    }

    pub fn set_auto_grow(&mut self, min: usize, max: usize, cx: &mut ModelCx<Self>) {
        let new = (min, max.max(min));
        if self.lines != new {
            self.lines = new;
            cx.changed();
        }
    }
    pub fn set_placeholder(
        &mut self,
        text: impl Into<SmolStr>,
        _: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) {
        let new = text.into();
        if self.placeholder != new {
            self.placeholder = new;
            cx.changed();
        }
    }
    pub fn hint(&self) -> &str {
        &self.placeholder
    }

    pub fn focus(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) {
        self.focus.focus(window, cx);
    }

    pub fn value(&self) -> SmolStr {
        self.committed.clone()
    }
    pub fn selected_text(&self) -> SmolStr {
        let editor = self.buffer.borrow();
        SmolStr::new(&editor.presented()[editor.presented_selection().range()])
    }
    pub fn cursor(&self) -> usize {
        self.buffer.borrow().presented_caret()
    }
    pub fn selected_range(&self) -> Range<usize> {
        self.buffer.borrow().presented_selection().range()
    }
    pub fn marked_range(&self) -> Option<Range<usize>> {
        self.buffer.borrow().marked_range()
    }
    pub fn presented_len(&self) -> usize {
        self.buffer.borrow().presented().len()
    }
    pub fn is_composing(&self) -> bool {
        self.buffer.borrow().is_composing()
    }

    pub fn set_value(&mut self, text: impl AsRef<str>, _: &mut Surface, cx: &mut ModelCx<Self>) {
        let text = text.as_ref();
        if text == self.committed && !self.is_composing() {
            return;
        }
        {
            let mut e = self.buffer.borrow_mut();
            e.apply(&TextEdit::Cancel);
            e.sync(text);
            e.select(text.len(), text.len());
        }
        self.sync_buffer(cx);
    }

    pub fn replace_all(&mut self, text: impl AsRef<str>, _: &mut Surface, cx: &mut ModelCx<Self>) {
        self.replace_range(0..self.presented_len(), text.as_ref(), cx);
    }
    pub fn replace(&mut self, text: impl AsRef<str>, _: &mut Surface, cx: &mut ModelCx<Self>) {
        let range = self.marked_range().unwrap_or_else(|| self.selected_range());
        self.replace_range(range, text.as_ref(), cx);
    }
    pub fn replace_range(&mut self, range: Range<usize>, text: &str, cx: &mut ModelCx<Self>) {
        let change = Replacement {
            end: range.start + text.len(),
            range: range.clone(),
        };
        if self.buffer.borrow_mut().apply(&TextEdit::Replace {
            range: Some(range),
            text: text.to_owned(),
        }) {
            self.refresh(Some(change), cx);
        }
    }
    pub fn set_selected_range(&mut self, range: Range<usize>, cx: &mut ModelCx<Self>) {
        self.apply(
            TextEdit::Select(TextSelection::new(range.start, range.end)),
            cx,
        );
    }
    pub fn select_all(&mut self, _: &mut Surface, cx: &mut ModelCx<Self>) {
        self.apply(TextEdit::SelectAll, cx);
    }
    pub fn apply(&mut self, op: TextEdit, cx: &mut ModelCx<Self>) {
        if self.buffer.borrow_mut().apply(&op) {
            self.refresh(None, cx);
        }
    }

    pub fn commit(&mut self, cx: &mut ModelCx<Self>) {
        if self.is_composing() {
            self.apply(TextEdit::Unmark, cx);
        }
    }

    pub(super) fn refresh(&mut self, edit: Option<Replacement>, cx: &mut ModelCx<Self>) {
        let old_len = self.committed.len();
        if self.sync_buffer(cx) {
            cx.emit(edit.unwrap_or_else(|| Replacement {
                range: 0..old_len,
                end: self.committed.len(),
            }));
            cx.emit(InputEvent::Change);
        }
    }

    fn sync_buffer(&mut self, cx: &mut ModelCx<Self>) -> bool {
        let e = self.buffer.borrow();
        let selection = e.presented_selection();
        let marked = e.marked_range();
        let dirty = self.selection != selection || self.marked != marked || marked.is_some();
        self.selection = selection;
        self.marked = marked;
        if self.committed == e.text() {
            if dirty {
                cx.changed();
            }
            return false;
        }
        self.committed = SmolStr::new(e.text());
        drop(e);
        self.tokens.clear();
        self.touch = false;
        self.menu = false;
        self.drag = None;
        self.revision = self.revision.wrapping_add(1);
        cx.changed();
        true
    }

    pub(super) fn step_by(&mut self, delta: f64, window: &mut Surface, cx: &mut ModelCx<Self>) {
        if let Some(n) = self.number {
            let value = self.committed.parse::<f64>().unwrap_or(0.) + delta * n.step;
            self.replace_all(value.clamp(n.min, n.max).to_string(), window, cx);
        }
    }

    pub fn hit(&self, p: Point) -> Option<usize> {
        let editor = self.buffer.borrow();
        let geometry = editor.geometry()?;
        geometry
            .visible_at(p)
            .then(|| geometry.hit(p).map(|hit| hit.offset))
            .flatten()
    }

    pub fn range_to_bounds(&self, range: &Range<usize>) -> Option<Rect> {
        let editor = self.buffer.borrow();
        let g = editor.geometry()?;
        if range.is_empty() {
            Some(g.caret(TextHit {
                offset: range.start,
                affinity: Affinity::Downstream,
            }))
        } else {
            g.selection(range.clone()).reduce(|a, b| a.union(b))
        }
    }

    pub fn caret(&self) -> Option<(Rect, Rect)> {
        let e = self.buffer.borrow();
        let g = e.geometry()?;
        Some((g.caret(e.caret_hit()), g.clip))
    }

    pub(crate) fn touch_selection(&self) -> Option<TouchSelectionLayout> {
        if !self.touch {
            return None;
        }
        let e = self.buffer.borrow();
        let g = e.geometry()?;
        let range = e.presented_selection().range();
        let start = g.caret(TextHit {
            offset: range.start,
            affinity: Affinity::Downstream,
        });
        let end = g.caret(TextHit {
            offset: range.end,
            affinity: if range.is_empty() {
                Affinity::Downstream
            } else {
                Affinity::Upstream
            },
        });
        Some(TouchSelectionLayout {
            start,
            end,
            start_visible: g.visible_at(start.center()),
            end_visible: g.visible_at(end.center()),
            menu_open: self.menu,
            dragging: self.drag.map(|d| d.0),
        })
    }

    pub(super) fn drag_handle(
        &mut self,
        edge: SelectionEdge,
        phase: Touch,
        p: Point,
        cx: &mut ModelCx<Self>,
    ) {
        match phase {
            Touch::Start => {
                let Some(snapshot) = self.touch_selection() else {
                    return;
                };
                self.drag = Some((edge, p.y - snapshot.edge(edge).center().y));
                self.menu = false;
            }
            Touch::Move => {
                let Some((edge, dy)) = self.drag else { return };
                let Some(hit) = self
                    .buffer
                    .borrow()
                    .geometry()
                    .and_then(|g| g.hit(Point::new(p.x, p.y - dy)))
                else {
                    return;
                };
                let range = self.selected_range();
                let new = match edge {
                    SelectionEdge::Start if hit.offset < range.end => hit.offset..range.end,
                    SelectionEdge::End if hit.offset > range.start => range.start..hit.offset,
                    _ => return,
                };
                self.set_selected_range(new, cx);
            }
            Touch::End | Touch::Cancel => {
                self.drag = None;
                self.menu = true;
            }
        }
        cx.changed();
    }

    pub(super) fn copy(&mut self, cut: bool, cx: &mut ModelCx<Self>) {
        if self.is_composing() || self.buffer.borrow().options.purpose == InputPurpose::Password {
            return;
        }
        self.menu = false;
        let text = self.selected_text();
        if text.is_empty() {
            cx.propagate();
            return;
        }
        if cut {
            self.cut_as(text.to_string(), cx);
        } else {
            cx.copy_text(text.to_string());
        }
        cx.changed();
    }

    pub(crate) fn cut_as(&mut self, text: String, cx: &mut ModelCx<Self>) {
        let owner = cx.weak();
        let selection = self.selection;
        let revision = self.revision;
        cx.write_clipboard(text, move |ok, window, cx| {
            if !ok {
                return;
            }
            let _ = owner.update(cx, |state, cx| {
                if state.revision == revision
                    && !state.disabled
                    && state.selection == selection
                    && !state.is_composing()
                {
                    state.replace("", window, cx);
                }
            });
        });
    }

    pub(crate) fn paste_target(&self) -> PasteTarget {
        PasteTarget {
            revision: self.revision,
            selection: self.selection,
        }
    }

    pub(super) fn paste(&mut self, cx: &mut ModelCx<Self>) {
        self.paste_at(self.paste_target(), cx);
    }

    pub(crate) fn paste_at(&self, target: PasteTarget, cx: &mut ModelCx<Self>) {
        let owner = cx.weak();
        cx.read_clipboard_text(move |text, window, cx| {
            let Some(text) = text.filter(|t| !t.is_empty()) else {
                return;
            };
            let _ = owner.update(cx, |state, cx| {
                if !state.disabled
                    && state.focus.is_focused(window)
                    && state.revision == target.revision
                    && state.selection == target.selection
                    && !state.is_composing()
                {
                    let text = if M {
                        text.replace("\r\n", "\n").replace('\r', "\n")
                    } else {
                        text.replace(['\r', '\n'], "")
                    };
                    state.replace(text, window, cx);
                }
            });
        });
    }
}

impl FieldState<true> {
    pub(crate) fn set_tokens(
        &mut self,
        tokens: Vec<(Range<usize>, InlineToken)>,
        cx: &mut ModelCx<Self>,
    ) {
        let mut previous = 0;
        let mut tokens = tokens;
        tokens.sort_by_key(|(range, _)| range.start);
        let tokens = tokens
            .into_iter()
            .filter_map(|(range, token)| {
                if range.start < previous
                    || range.is_empty()
                    || self.committed.get(range.clone()) != Some(token.text())
                {
                    return None;
                }
                previous = range.end;
                Some(TokenRange { range, token })
            })
            .collect::<Vec<_>>();
        if self.tokens != tokens {
            self.tokens = tokens;
            cx.changed();
        }
    }

    #[cfg(test)]
    pub(crate) fn tokens(&self) -> &[TokenRange] {
        &self.tokens
    }
}
