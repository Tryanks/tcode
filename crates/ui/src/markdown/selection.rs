use crate::ui_prelude::*;
use std::{cell::RefCell, ops::RangeInclusive, rc::Rc};

use crate::scene::{Control, PointerButton};
use crate::session::{Focus, ModelId, WeakModel};
use crate::touch_selection::SelectionEdge;
use fuju::{Event, LayoutRef, Point, PointerKind, Rect, Target, Touch};

use super::{
    nodes::{BlockNode, TextPosition, VisibleText},
    state::MarkdownState,
};
use crate::touch_selection::{EditMenu, EditMenuItem, TouchSelectionLayout, TouchSelectionOverlay};

#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub(crate) struct DocPoint {
    pub(crate) entry: u64,
    pub(crate) position: TextPosition,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct RunOrigin {
    pub(crate) path: Rc<[u32]>,
    pub(crate) line: u32,
    pub(crate) base: usize,
}

impl RunOrigin {
    pub(crate) fn new(path: Rc<[u32]>) -> Self {
        Self {
            path,
            line: 0,
            base: 0,
        }
    }

    pub(crate) fn line(mut self, line: u32) -> Self {
        self.line = line;
        self
    }

    pub(crate) fn offset(mut self, offset: usize) -> Self {
        self.base += offset;
        self
    }

    fn position(&self, offset: usize) -> TextPosition {
        TextPosition {
            path: self.path.to_vec(),
            line: self.line,
            offset: self.base + offset,
        }
    }
}

pub(crate) fn render_path(path: &str) -> Rc<[u32]> {
    path.strip_prefix("root")
        .unwrap_or(path)
        .split('-')
        .filter_map(|part| part.parse().ok())
        .collect()
}

pub(crate) trait EntryText {
    fn text_between(&self, start: &TextPosition, end: &TextPosition) -> String;
    fn extent(&self) -> Option<(TextPosition, TextPosition)>;
    fn segment_text(&self, path: &[u32], line: u32) -> Option<String>;
    fn visible_text(&self) -> Option<VisibleText> {
        None
    }
}

impl EntryText for BlockNode {
    fn text_between(&self, start: &TextPosition, end: &TextPosition) -> String {
        BlockNode::text_between(self, start, end)
    }

    fn extent(&self) -> Option<(TextPosition, TextPosition)> {
        BlockNode::extent(self)
    }

    fn segment_text(&self, path: &[u32], line: u32) -> Option<String> {
        BlockNode::segment_text(self, path, line)
    }

    fn visible_text(&self) -> Option<VisibleText> {
        Some(BlockNode::visible_text(self))
    }
}

pub(crate) type EntryNodes =
    Rc<dyn Fn(RangeInclusive<u64>, &ClientUi) -> Vec<(u64, Rc<dyn EntryText>)>>;

pub(crate) struct PaintedRun {
    pub(crate) origin: RunOrigin,
    pub(crate) text: SmolStr,
    pub(crate) layout: LayoutRef,
    pub(crate) at: usize,
}

#[derive(Clone, Default)]
pub(crate) struct PaintedRuns(Rc<RefCell<Vec<PaintedRun>>>);

impl PaintedRuns {
    pub(crate) fn push(&self, run: PaintedRun) {
        let mut runs = self.0.borrow_mut();
        if runs.len() == runs.capacity() {
            runs.retain(|r| r.layout.attached());
        }
        runs.push(run);
    }

    pub(crate) fn borrow(&self) -> std::cell::Ref<'_, Vec<PaintedRun>> {
        self.0.borrow_mut().retain(|r| r.layout.attached());
        self.0.borrow()
    }

    fn char_at(&self, point: Point) -> Option<TextPosition> {
        self.borrow().iter().find_map(|run| {
            let offset = run.layout.text()?.character_at(point)?;
            (run.at..run.at + run.text.len())
                .contains(&offset)
                .then(|| run.origin.position(offset - run.at))
        })
    }

    fn position_at(&self, point: Point) -> Option<TextPosition> {
        let runs = self.borrow();
        let (run, bounds, _) = runs
            .iter()
            .filter_map(|run| {
                let mut bounds = run.layout.geometry()?.bounds;
                if let Some(layout) = run.layout.text()
                    && (run.at != 0
                        || layout
                            .layout
                            .lines
                            .last()
                            .is_some_and(|l| l.range.end > run.text.len()))
                {
                    bounds = layout
                        .selection(run.at..run.at + run.text.len())
                        .min_by(|a, b| {
                            let distance = |r: &Rect| {
                                (r.x - point.x)
                                    .max(point.x - r.right())
                                    .max(0.)
                                    .hypot((r.y - point.y).max(point.y - r.bottom()).max(0.))
                            };
                            distance(a).total_cmp(&distance(b))
                        })?;
                }
                let dx = (bounds.x - point.x).max(point.x - bounds.right()).max(0.);
                let dy = (bounds.y - point.y).max(point.y - bounds.bottom()).max(0.);
                Some((run, bounds, dx.hypot(dy)))
            })
            .min_by(|a, b| a.2.total_cmp(&b.2))?;
        let offset = if point.y < bounds.y {
            0
        } else if point.y >= bounds.bottom() {
            run.text.len()
        } else {
            run.layout
                .text()?
                .hit(point)?
                .offset
                .saturating_sub(run.at)
                .min(run.text.len())
        };
        Some(run.origin.position(offset))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Unit {
    Word,
    Line,
}

#[derive(Default)]
struct SelectionTouch {
    active: bool,
    menu_open: bool,
    panning: bool,
    dragging: Option<(SelectionEdge, Point)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionGesture {
    Began,
    Ended,
}

pub struct SelectionChanged;

pub struct SelectionDocument {
    anchor: Option<DocPoint>,
    focus: Option<DocPoint>,
    gesture: Option<DocPoint>,
    unit: Option<(Unit, DocPoint, DocPoint)>,
    entries: EntryNodes,
    frame: Rc<RefCell<Frame>>,
    touch: SelectionTouch,
    scrolled: bool,
    auto_scroll: crate::scroll::EdgeScroll,
}

#[derive(Default)]
struct Frame {
    area: Option<(LayoutRef, Target)>,
    participants: Vec<Participant>,
}

struct Participant {
    entry: u64,
    layout: LayoutRef,
    view: ModelId,
    focus: Focus,
    runs: PaintedRuns,
}

impl crate::session::Emits<SelectionGesture> for SelectionDocument {}
impl crate::session::Emits<SelectionChanged> for SelectionDocument {}

impl SelectionDocument {
    pub(crate) fn new(entries: EntryNodes) -> Self {
        Self {
            anchor: None,
            focus: None,
            gesture: None,
            unit: None,
            entries,
            frame: Rc::default(),
            touch: SelectionTouch::default(),
            scrolled: false,
            auto_scroll: Default::default(),
        }
    }

    pub(crate) fn span(&self) -> Option<(&DocPoint, &DocPoint)> {
        let (anchor, focus) = (self.anchor.as_ref()?, self.focus.as_ref()?);
        match anchor.cmp(focus) {
            std::cmp::Ordering::Less => Some((anchor, focus)),
            std::cmp::Ordering::Greater => Some((focus, anchor)),
            std::cmp::Ordering::Equal => None,
        }
    }

    pub fn has_selection(&self) -> bool {
        self.span().is_some()
    }

    pub(crate) fn settled(&self) -> bool {
        self.gesture.is_none()
    }

    fn pointer_anchor(&self) -> Option<Rect> {
        if self.touch.active || self.scrolled || !self.settled() || !self.has_selection() {
            return None;
        }
        match self.edges() {
            (Some(start), Some(end)) => Some(start.union(end)),
            (edge, None) | (None, edge) => edge,
        }
    }

    pub fn selected_text(&self, cx: &ClientUi) -> String {
        let Some((start, end)) = self.span() else {
            return String::new();
        };
        (self.entries)(start.entry..=end.entry, cx)
            .into_iter()
            .map(|(entry, node)| {
                let from = if entry == start.entry {
                    start.position.clone()
                } else {
                    TextPosition::start()
                };
                let to = if entry == end.entry {
                    end.position.clone()
                } else {
                    TextPosition::end()
                };
                node.text_between(&from, &to)
            })
            .filter(|text| !text.is_empty())
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub(crate) fn selected_span(
        &self,
        cx: &ClientUi,
    ) -> Option<(u64, std::ops::Range<usize>, String)> {
        let (start, end) = self.span()?;
        if start.entry != end.entry {
            return None;
        }
        let (_, node) = (self.entries)(start.entry..=start.entry, cx)
            .into_iter()
            .next()?;
        let visible = node.visible_text()?;
        let from = visible.offset_of(&start.position);
        let selected = visible.text.get(from..visible.offset_of(&end.position))?;
        let passage = selected.trim();
        if passage.is_empty() {
            return None;
        }
        let from = from + selected.len() - selected.trim_start().len();
        Some((start.entry, from..from + passage.len(), passage.to_owned()))
    }

    pub fn clear(&mut self, cx: &mut ModelCx<Self>) {
        if self.anchor.is_none() && !self.touch.active {
            return;
        }
        self.anchor = None;
        self.focus = None;
        self.set_gesture(None, cx);
        self.unit = None;
        self.touch = SelectionTouch::default();
        self.changed(cx);
    }

    pub(crate) fn move_entries(&mut self, by: i64, cx: &mut ModelCx<Self>) {
        if by == 0 || (self.anchor.is_none() && self.gesture.is_none() && self.unit.is_none()) {
            return;
        }
        let mut gone = false;
        let mut shift = |point: &mut DocPoint| match point.entry.checked_add_signed(by) {
            Some(entry) => point.entry = entry,
            None => gone = true,
        };
        let unit = self
            .unit
            .as_mut()
            .into_iter()
            .flat_map(|(_, start, end)| [start, end]);
        for point in [&mut self.anchor, &mut self.focus, &mut self.gesture]
            .into_iter()
            .flatten()
            .chain(unit)
        {
            shift(point);
        }
        if gone {
            self.clear(cx);
        } else {
            self.changed(cx);
        }
    }

    pub(crate) fn select_entry(&mut self, entry: u64, cx: &mut ModelCx<Self>) {
        let Some((start, end)) = (self.entries)(entry..=entry, cx)
            .into_iter()
            .next()
            .and_then(|(_, node)| node.extent())
        else {
            return;
        };
        self.set_gesture(None, cx);
        self.unit = None;
        self.set(
            DocPoint {
                entry,
                position: start,
            },
            DocPoint {
                entry,
                position: end,
            },
            cx,
        );
    }

    pub(crate) fn keep_touch(&mut self) {
        self.touch.active = self.has_selection();
        self.touch.menu_open = true;
    }

    pub(crate) fn run_range(
        &self,
        entry: u64,
        origin: &RunOrigin,
        len: usize,
    ) -> Option<std::ops::Range<usize>> {
        let (start, end) = self.span()?;
        let within = |point: &DocPoint, outside: TextPosition| match point.entry.cmp(&entry) {
            std::cmp::Ordering::Equal => point.position.clone(),
            _ => outside,
        };
        if start.entry > entry || end.entry < entry {
            return None;
        }
        span_in_run(
            &within(start, TextPosition::start()),
            &within(end, TextPosition::end()),
            origin,
            len,
        )
    }

    fn changed(&self, cx: &mut ModelCx<Self>) {
        let views: Vec<ModelId> = self
            .frame
            .borrow()
            .participants
            .iter()
            .filter(|participant| participant.layout.attached())
            .map(|participant| participant.view)
            .collect();
        let app: &mut ClientUi = cx;
        for view in views {
            app.invalidate(view);
        }
        cx.emit(SelectionChanged);
        cx.changed();
    }

    fn set(&mut self, anchor: DocPoint, focus: DocPoint, cx: &mut ModelCx<Self>) {
        if self.anchor.as_ref() == Some(&anchor) && self.focus.as_ref() == Some(&focus) {
            return;
        }
        self.anchor = Some(anchor);
        self.focus = Some(focus);
        self.scrolled = false;
        self.changed(cx);
    }

    fn point_at(&self, window_point: Point) -> Option<DocPoint> {
        let frame = self.frame.borrow();
        let participants = || {
            frame
                .participants
                .iter()
                .filter_map(|p| Some((p, p.layout.geometry()?.bounds)))
        };
        let y = window_point.y;
        if let Some((p, _)) =
            participants().find(|(_, bounds)| bounds.y <= y && y < bounds.bottom())
            && let Some(position) = p.runs.position_at(window_point)
        {
            return Some(DocPoint {
                entry: p.entry,
                position,
            });
        }
        if let Some((above, _)) = participants()
            .filter(|(_, r)| r.y <= y)
            .max_by(|a, b| a.1.bottom().total_cmp(&b.1.bottom()))
        {
            return Some(DocPoint {
                entry: above.entry,
                position: TextPosition::end(),
            });
        }
        participants()
            .min_by(|a, b| a.1.y.total_cmp(&b.1.y))
            .map(|(p, _)| DocPoint {
                entry: p.entry,
                position: TextPosition::start(),
            })
    }

    fn char_at(&self, window_point: Point) -> Option<DocPoint> {
        let frame = self.frame.borrow();
        frame.participants.iter().find_map(|participant| {
            participant.layout.geometry()?;
            let position = participant.runs.char_at(window_point)?;
            Some(DocPoint {
                entry: participant.entry,
                position,
            })
        })
    }

    fn segment_text(&self, point: &DocPoint, cx: &ClientUi) -> Option<String> {
        let (_, node) = (self.entries)(point.entry..=point.entry, cx)
            .into_iter()
            .next()?;
        node.segment_text(&point.position.path, point.position.line)
    }

    fn unit_at(&self, unit: Unit, point: &DocPoint, cx: &ClientUi) -> Option<(DocPoint, DocPoint)> {
        let text = self.segment_text(point, cx)?;
        let range = match unit {
            Unit::Word => word_at(&text, point.position.offset, cx)?,
            Unit::Line => line_range(&text, point.position.offset),
        };
        let at = |offset| DocPoint {
            entry: point.entry,
            position: TextPosition {
                offset,
                ..point.position.clone()
            },
        };
        Some((at(range.start), at(range.end)))
    }

    fn press(&mut self, point: DocPoint, extend: bool, cx: &mut ModelCx<Self>) {
        self.touch = SelectionTouch::default();
        if extend && let Some(unit) = self.unit.clone() {
            self.set_gesture(Some(point.clone()), cx);
            self.extend_unit(unit, point, cx);
            return;
        }
        self.unit = None;
        let anchor = match &self.anchor {
            Some(anchor) if extend => anchor.clone(),
            _ => point.clone(),
        };
        self.set_gesture(Some(anchor.clone()), cx);
        self.set(anchor, point, cx);
    }

    fn select_unit(&mut self, unit: Unit, point: &DocPoint, cx: &mut ModelCx<Self>) -> bool {
        self.touch = SelectionTouch::default();
        self.set_gesture(None, cx);
        let Some((start, end)) = self.unit_at(unit, point, cx) else {
            self.unit = None;
            return false;
        };
        self.unit = Some((unit, start.clone(), end.clone()));
        self.set(start, end, cx);
        true
    }

    fn hold_unit(&mut self, cx: &mut ModelCx<Self>) {
        let start = self.unit.as_ref().map(|(_, start, _)| start.clone());
        self.set_gesture(start, cx);
    }

    fn extend_unit(
        &mut self,
        (unit, start, end): (Unit, DocPoint, DocPoint),
        point: DocPoint,
        cx: &mut ModelCx<Self>,
    ) {
        let (anchor, focus) = if point < start {
            let edge = self.unit_at(unit, &point, cx).map(|(edge, _)| edge);
            (end, edge.unwrap_or(point))
        } else if point > end {
            let edge = self.unit_at(unit, &point, cx).map(|(_, edge)| edge);
            (start, edge.unwrap_or(point))
        } else {
            (start, end)
        };
        self.set(anchor, focus, cx);
    }

    fn drag(&mut self, point: DocPoint, cx: &mut ModelCx<Self>) {
        let Some(anchor) = self.gesture.clone() else {
            return;
        };
        match self.unit.clone() {
            Some(unit) => self.extend_unit(unit, point, cx),
            None => self.set(anchor, point, cx),
        }
    }

    fn release(&mut self, cx: &mut ModelCx<Self>) {
        self.set_gesture(None, cx);
    }

    fn set_gesture(&mut self, gesture: Option<DocPoint>, cx: &mut ModelCx<Self>) {
        let (held, was_held) = (gesture.is_some(), self.gesture.is_some());
        self.gesture = gesture;
        if !held {
            self.auto_scroll.stop();
        }
        if held != was_held {
            cx.emit(if held {
                SelectionGesture::Began
            } else {
                SelectionGesture::Ended
            });
            self.changed(cx);
        }
    }

    fn selection_focus(&self) -> Option<Focus> {
        let (start, _) = self.span()?;
        self.frame
            .borrow()
            .participants
            .iter()
            .find(|p| p.entry == start.entry && p.layout.attached())
            .map(|p| p.focus.clone())
    }

    pub(crate) fn touch_layout(&self) -> Option<TouchSelectionLayout> {
        if !self.touch.active {
            return None;
        }
        let (start, end) = self.edges();
        let fallback = start.or(end)?;
        Some(TouchSelectionLayout {
            start: start.unwrap_or(fallback),
            end: end.unwrap_or(fallback),
            start_visible: start.is_some(),
            end_visible: end.is_some(),
            menu_open: self.touch.menu_open && self.touch.dragging.is_none() && !self.touch.panning,
            dragging: self.touch.dragging.map(|(edge, _)| edge),
        })
    }

    fn edges(&self) -> (Option<Rect>, Option<Rect>) {
        let Some((start, end)) = self.span() else {
            return (None, None);
        };
        let frame = self.frame.borrow();
        let caret = |point: &DocPoint, at_end: bool| {
            frame
                .participants
                .iter()
                .filter(|p| p.entry == point.entry && p.layout.attached())
                .find_map(|p| {
                    p.runs.borrow().iter().find_map(|run| {
                        let origin = &run.origin;
                        let local = point.position.offset.checked_sub(origin.base)?;
                        if origin.position(local) != point.position
                            || local > run.text.len()
                            || (at_end && local == 0)
                            || (!at_end && local == run.text.len())
                        {
                            return None;
                        }
                        let layout = run.layout.text()?;
                        let caret = layout.caret(fuju::TextHit {
                            offset: run.at + local,
                            affinity: if at_end {
                                fuju::Affinity::Upstream
                            } else {
                                fuju::Affinity::Downstream
                            },
                        });
                        layout.visible_at(caret.center()).then_some(caret)
                    })
                })
        };
        (caret(start, false), caret(end, true))
    }

    pub(crate) fn participant(
        &self,
        entry: u64,
        view: ModelId,
        focus: Focus,
        runs: PaintedRuns,
    ) -> impl FnOnce(LayoutRef, Target) + use<> {
        let frame = self.frame.clone();
        move |layout, _| {
            let mut frame = frame.borrow_mut();
            frame
                .participants
                .retain(|p| p.view != view && p.layout.attached());
            frame.participants.push(Participant {
                entry,
                layout,
                view,
                focus,
                runs,
            });
        }
    }

    fn touch_drag(
        &mut self,
        edge: SelectionEdge,
        phase: Touch,
        position: Point,
        cx: &mut ModelCx<Self>,
    ) {
        match phase {
            Touch::Start => {
                let caret = match edge {
                    SelectionEdge::Start => self.edges().0,
                    SelectionEdge::End => self.edges().1,
                };
                let offset = caret.map_or(Point::default(), |caret| caret.center() - position);
                self.touch.dragging = Some((edge, offset));
                self.unit = None;
                cx.changed();
            }
            Touch::Move => {
                let Some((_, offset)) = self.touch.dragging else {
                    return;
                };
                let Some(point) = self.point_at(position + offset) else {
                    return;
                };
                let Some((start, end)) = self.span().map(|(s, e)| (s.clone(), e.clone())) else {
                    return;
                };
                match edge {
                    SelectionEdge::Start if point < end => self.set(end, point, cx),
                    SelectionEdge::End if point > start => self.set(start, point, cx),
                    _ => {}
                }
            }
            Touch::End | Touch::Cancel => {
                self.touch.dragging = None;
                self.touch.menu_open = true;
                self.changed(cx);
            }
        }
    }
}

fn word_at(text: &str, offset: usize, cx: &ClientUi) -> Option<std::ops::Range<usize>> {
    let offset = floor_boundary(text, offset);
    if offset >= text.len() {
        return None;
    }
    let Some(segmenter) = cx
        .global::<crate::remote::ClientAttachment>()
        .host()
        .word_segmenter()
    else {
        return word_range(text, offset);
    };
    let breaks = segmenter.breaks(text);
    let end = breaks.partition_point(|boundary| *boundary <= offset);
    Some(*breaks.get(end.checked_sub(1)?)?..*breaks.get(end)?)
}

fn word_range(text: &str, offset: usize) -> Option<std::ops::Range<usize>> {
    #[derive(Clone, Copy, PartialEq)]
    enum Class {
        Word,
        Space,
        Other,
    }
    let class = |c: char| {
        if c == '_'
            || c.is_ascii_alphanumeric()
            || matches!(c, '\u{00C0}'..='\u{024F}' | '\u{0400}'..='\u{04FF}' | '\u{1E00}'..='\u{1EFF}' | '\u{0300}'..='\u{036F}')
        {
            Class::Word
        } else if c.is_whitespace() && !matches!(c, '\n' | '\r') {
            Class::Space
        } else {
            Class::Other
        }
    };
    let offset = floor_boundary(text, offset);
    let at = text[offset..].chars().next()?;
    let kind = class(at);
    let joins = |c: char| kind != Class::Other && class(c) == kind;
    let start = text[..offset]
        .char_indices()
        .rev()
        .take_while(|(_, c)| joins(*c))
        .last()
        .map_or(offset, |(ix, _)| ix);
    let end = text[offset + at.len_utf8()..]
        .char_indices()
        .find(|(_, c)| !joins(*c))
        .map_or(text.len(), |(ix, _)| offset + at.len_utf8() + ix);
    Some(start..end)
}

fn line_range(text: &str, offset: usize) -> std::ops::Range<usize> {
    let offset = floor_boundary(text, offset);
    let start = text[..offset].rfind('\n').map_or(0, |newline| newline + 1);
    let end = text[offset..]
        .find('\n')
        .map_or(text.len(), |newline| offset + newline);
    start..end
}

fn floor_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

pub struct SelectionArea {
    document: Model<SelectionDocument>,
    child: Widget,
    base: crate::scene::Block,
    items: Vec<EditMenuItem>,
}

impl SelectionArea {
    pub fn new(document: &Model<SelectionDocument>, child: impl IntoWidget) -> Self {
        Self {
            document: document.clone(),
            child: child.widget(),
            base: block(),
            items: Vec::new(),
        }
    }

    pub(crate) fn items(mut self, items: Vec<EditMenuItem>) -> Self {
        self.items = items;
        self
    }
}

impl crate::scene::Decorate for SelectionArea {
    fn style(&mut self) -> &mut crate::scene::Skin {
        self.base.style()
    }
}

impl Control for SelectionArea {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let document = self.document;
        let frame = document.read(cx).frame.clone();
        let area=self.base
            .bind_layout(move|layout,target|frame.borrow_mut().area=Some((layout,target)))
            .on_press_outside(clone_move!(document=>move |_,_,cx|{
                if document.read(cx).touch.active{document.update(cx,|s,cx|s.clear(cx));}
            }))
            .on_input(true,clone_move!(document=>move|event,info,window,cx|{
                match event {
                    Event::Scroll{..}|Event::Touch{..} if document.read(cx).gesture.is_none()=>{
                        if !document.read(cx).touch.active {
                            if document.read(cx).pointer_anchor().is_some(){
                                document.update(cx, |doc,cx|{doc.scrolled=true;doc.changed(cx);});
                            }
                        } else {
                            let panning=matches!(event,Event::Touch{phase:Touch::Move,..});
                            if document.read(cx).touch.panning!=panning{
                                document.update(cx,|doc,cx|{doc.touch.panning=panning;doc.changed(cx);});
                            }
                        }
                    }
                    Event::PointerMove(_) if document.read(cx).gesture.is_some() && !document.read(cx).touch.active=>{
                        if cx.has_active_drag(){document.update(cx, |doc,cx|doc.release(cx));}
                        else{follow(&document,info.position,cx);}
                    }
                    Event::PointerUp{button:PointerButton::Primary,..}|Event::PointerCancel if document.read(cx).gesture.is_some()&&!document.read(cx).touch.active=>{
                        document.update(cx,|doc,cx|doc.release(cx));
                        focus_selection(&document,window,cx);
                    }
                    Event::Touch{phase,..} if document.read(cx).touch.active && document.read(cx).gesture.is_some()=>{
                        match phase {
                            Touch::Move=> follow(&document,info.position,cx),
                            Touch::End|Touch::Cancel=>{
                                document.update(cx, |doc,cx|{
                                    doc.set_gesture(None,cx);
                                    doc.touch.menu_open=true;
                                    doc.changed(cx);
                                });
                                focus_selection(&document,window,cx);
                            }
                            Touch::Start=>return,
                        }
                        cx.stop_propagation();
                    }
                    _=>{}
                }
            }))
            .on_input(false,clone_move!(document=>move |event,info,window,cx|{
                match event {
                    Event::PointerDown{button:PointerButton::Primary,..}=>{
                        if info.pointer==PointerKind::Touch{
                            document.update(cx, |doc,cx|doc.clear(cx));
                        }else if info.clicks>1{
                            let unit=if info.clicks==2{Unit::Word}else{Unit::Line};
                            if let Some(point)=document.read(cx).char_at(info.position){
                                document.update(cx,|doc,cx|{
                                    if doc.select_unit(unit,&point,cx){doc.hold_unit(cx);}
                                });
                                focus_selection(&document,window,cx);
                            }
                        }else if let Some(point)=document.read(cx).point_at(info.position){
                            document.update(cx,|doc,cx|doc.press(point,info.modifiers.shift,cx));
                        }else{
                            document.update(cx,|doc,cx|doc.clear(cx));
                        }
                    }
                    Event::LongPress{..}=>{
                        let Some(point)=document.read(cx).char_at(info.position) else{return};
                        let selected=document.update(cx,|doc,cx|{
                            if !doc.select_unit(Unit::Word,&point,cx){return false}
                            let start=doc.span().map(|(start,_)|start.clone());
                            doc.set_gesture(start,cx);
                            doc.touch.active=doc.has_selection();
                            doc.touch.active
                        });
                        if selected{
                            window.prevent_default();
                            cx.stop_propagation();
                            crate::haptics::long_press();
                        }
                    }
                    _=>{}
                }
            }));
        let touch = {
            let source = document.clone();
            let drag = document.clone();
            let copy = document.clone();
            let select_all = document.clone();
            TouchSelectionOverlay::new(
                ("document-touch-selection", document.id().as_u64() as usize),
                move |_, cx| source.read(cx).touch_layout(),
            )
            .handles(move |edge, phase, position, _, cx| {
                drag.update(cx, |document, cx| {
                    document.touch_drag(edge, phase, position, cx)
                });
            })
            .items([
                EditMenuItem::new("copy", tr_s!("edit_menu.copy"), move |_, cx| {
                    let text = copy.read(cx).selected_text(cx);
                    if !text.is_empty() {
                        cx.copy_text(text);
                    }
                    copy.update(cx, |document, cx| {
                        document.touch.menu_open = false;
                        cx.changed();
                    });
                }),
                EditMenuItem::new("select-all", tr_s!("edit_menu.select_all"), move |_, cx| {
                    select_all.update(cx, |document, cx| {
                        if let Some(entry) = document.span().map(|(start, _)| start.entry) {
                            document.select_entry(entry, cx);
                            document.keep_touch();
                        }
                    });
                }),
            ])
            .items(self.items.clone())
            .into_elements(window, cx)
        };
        let anchor = document.read(cx).pointer_anchor();
        let pointer = anchor.filter(|_| !self.items.is_empty()).map(|anchor| {
            EditMenu::new(
                (
                    "document-pointer-selection",
                    document.id().as_u64() as usize,
                ),
                anchor,
            )
            .pointer()
            .items(self.items)
        });
        kids!(
            area.on_action(
                clone_move!(document => move |_: &crate::widgets::input::Copy, _, cx| {
                    let text = document.read(cx).selected_text(cx);
                    if text.is_empty() {
                        cx.propagate();
                        return;
                    }
                    cx.copy_text(text);
                })
            ),
            self.child,
            ..touch,
            ..pointer
        )
    }
}

fn focus_selection(document: &Model<SelectionDocument>, window: &mut Surface, cx: &mut ClientUi) {
    if let Some(focus) = document.read(cx).selection_focus() {
        focus.focus(window, cx);
    }
}

fn follow(document: &Model<SelectionDocument>, position: Point, cx: &mut ClientUi) {
    document.update(cx, |document, cx| {
        if let Some(point) = document.point_at(position) {
            document.drag(point, cx);
        }
        let viewport = document
            .frame
            .borrow()
            .area
            .as_ref()
            .and_then(|(area, _)| area.geometry())
            .map(|g| g.visible);
        let speed = viewport.and_then(|rect| crate::scroll::EdgeScroll::speed(position.y, rect));
        document.auto_scroll.pointer = Some(position);
        document.auto_scroll.set(speed, cx, |delta, document, cx| {
            let Some(pointer) = document.auto_scroll.pointer else {
                return;
            };
            let Some((layout, target)) = document.frame.borrow().area.clone() else {
                return;
            };
            let Some(area) = layout.geometry() else {
                document.auto_scroll.stop();
                return;
            };
            let rect = area.visible;
            if rect.is_empty() {
                return;
            }
            let hit = Point::new(
                pointer.x.max(rect.x + 1.).min(rect.right() - 1.),
                pointer.y.max(rect.y + 1.).min(rect.bottom() - 1.),
            );
            cx.request(move |_, cx| target.scroll_at(cx, hit, Point::new(0., delta)));
            if let Some(point) = document.point_at(pointer) {
                document.drag(point, cx);
            }
        });
    });
}

pub(crate) fn own_document(
    state: WeakModel<MarkdownState>,
    cx: &mut ClientUi,
) -> Model<SelectionDocument> {
    cx.model(|_| {
        SelectionDocument::new(Rc::new(move |range, cx| {
            if !range.contains(&0) {
                return Vec::new();
            }
            state
                .upgrade()
                .map(|state| vec![(0, state.read(cx).parsed_root() as Rc<dyn EntryText>)])
                .unwrap_or_default()
        }))
    })
}

#[derive(Clone)]
pub(crate) struct Membership {
    pub(crate) document: Model<SelectionDocument>,
    pub(crate) entry: u64,
}

impl Membership {
    pub(crate) fn selected_range(
        &self,
        origin: &RunOrigin,
        len: usize,
        cx: &ClientUi,
    ) -> Option<std::ops::Range<usize>> {
        self.document.read(cx).run_range(self.entry, origin, len)
    }
}

pub(crate) fn span_in_run(
    start: &TextPosition,
    end: &TextPosition,
    origin: &RunOrigin,
    len: usize,
) -> Option<std::ops::Range<usize>> {
    if *end <= origin.position(0) || *start >= origin.position(len) {
        return None;
    }
    let local = |point: &TextPosition, default: usize| {
        if *point.path == *origin.path && point.line == origin.line {
            point.offset.saturating_sub(origin.base).min(len)
        } else {
            default
        }
    };
    let range = local(start, 0)..local(end, len);
    (range.start < range.end).then_some(range)
}

#[cfg(test)]
mod tests {
    use std::cell::OnceCell;

    use crate::scene::Component;
    use crate::session::ModelCx;
    use crate::test_frames::{Driver, TestPage};

    use super::*;
    use crate::{
        markdown::{MarkdownView, state::MarkdownState},
        widgets::input::{Textarea, TextareaState},
    };

    use crate::test_frames::{click_draw as tap, draw, long_press_at as long_press};

    fn document_of(markdown: &Model<MarkdownState>, cx: &ClientUi) -> Model<SelectionDocument> {
        markdown
            .read(cx)
            .selection
            .as_ref()
            .unwrap()
            .document
            .clone()
    }

    fn menu_open(markdown: &Model<MarkdownState>, cx: &mut Driver) -> Option<bool> {
        cx.update(|_, cx| {
            document_of(markdown, cx)
                .read(cx)
                .touch_layout()
                .map(|layout| layout.menu_open)
        })
    }

    fn selected(markdown: &Model<MarkdownState>, cx: &mut Driver) -> String {
        cx.update(|_, cx| document_of(markdown, cx).read(cx).selected_text(cx))
    }

    struct Body {
        markdown: Model<MarkdownState>,
    }

    impl Component for Body {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block()
                .fill()
                .child(MarkdownView::new(&self.markdown).selectable(true))
        }
    }

    fn open_body<'a>(
        text: &str,
        cx: &'a mut TestPage,
    ) -> (Model<Body>, Model<MarkdownState>, &'a mut Driver) {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let text = text.to_string();
        let body = Rc::new(OnceCell::new());
        let (_, cx) = cx.mount({
            let body = body.clone();
            move |window, cx| {
                let markdown = cx.model(|cx| MarkdownState::new(&text, cx));
                let view = cx.model(|_| Body { markdown });
                body.set(view.clone()).ok().unwrap();
                crate::overlay::Root::new(view, window, cx)
            }
        });
        let body = body.get().unwrap().clone();
        let markdown = body.read_with(cx, |body, _| body.markdown.clone());
        (body, markdown, cx)
    }

    #[test]
    fn long_press_on_a_message_offers_copy_and_select_all_past_the_viewport() {
        let cx = &mut crate::test_frames::TestPage::new();
        let paragraphs = (0..40)
            .map(|ix| format!("Paragraph {ix} of the message."))
            .collect::<Vec<_>>();
        let text = paragraphs.join("\n\n")
            + "\n\n```text\nfirst line\nsecond line\n```\n\n| name | value |\n| --- | --- |\n| alpha | beta |";
        let expected =
            paragraphs.join("\n") + "\nfirst line\nsecond line\nname\tvalue\nalpha\tbeta";
        let (_, markdown, cx) = open_body(&text, cx);
        cx.resize(fuju::Size::new(320., 120.));
        draw(cx);

        long_press(cx, fuju::Point::new(12., 8.));
        assert_eq!(selected(&markdown, cx), "Paragraph");
        assert!(cx.bounds("edit-menu-copy").is_some());
        assert!(cx.bounds("edit-menu-cut").is_none());
        assert!(cx.bounds("edit-menu-paste").is_none());

        tap(cx, "edit-menu-select-all");
        assert_eq!(selected(&markdown, cx), expected);
        tap(cx, "edit-menu-copy");
        assert_eq!(cx.clipboard_text(), Some(expected));
        assert!(cx.bounds("edit-menu").is_none());
    }

    struct Page {
        markdown: Model<MarkdownState>,
        textarea: Model<TextareaState>,
    }

    impl Component for Page {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            block()
                .fill()
                .child(
                    block()
                        .height(60.)
                        .child(MarkdownView::new(&self.markdown).selectable(true)),
                )
                .child(block().height(100.))
                .child(block().height(60.).child(Textarea::new(&self.textarea)))
        }
    }

    #[test]
    fn one_touch_selection_at_a_time_between_a_message_and_the_composer() {
        let cx = &mut crate::test_frames::TestPage::new();
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let page = Rc::new(OnceCell::new());
        let (_, cx) = cx.mount({
            let page = page.clone();
            move |window, cx| {
                let textarea =
                    cx.model(|cx| TextareaState::new(window, cx).default_value("draft text"));
                let markdown = cx.model(|cx| MarkdownState::new("quick select value", cx));
                let view = cx.model(|_| Page { markdown, textarea });
                page.set(view.clone()).ok().unwrap();
                crate::overlay::Root::new(view, window, cx)
            }
        });
        let (markdown, textarea) = page
            .get()
            .unwrap()
            .read_with(cx, |page, _| (page.markdown.clone(), page.textarea.clone()));
        cx.resize(fuju::Size::new(320., 400.));
        draw(cx);

        long_press(cx, fuju::Point::new(12., 8.));
        assert_eq!(menu_open(&markdown, cx), Some(true));

        assert!(cx.bounds("edit-menu-copy").is_some());
        assert!(cx.bounds("edit-menu-cut").is_none());

        let draft = textarea.read_with(cx, |state, _| state.range_to_bounds(&(0..1)).unwrap());
        long_press(cx, draft.center());
        assert_eq!(menu_open(&markdown, cx), None);
        assert_eq!(
            textarea.read_with(cx, |state, _| state.selected_text().to_string()),
            "draft"
        );
        assert!(cx.bounds("edit-menu-cut").is_some());

        long_press(cx, fuju::Point::new(12., 8.));
        assert_eq!(menu_open(&markdown, cx), Some(true));
        assert!(cx.bounds("edit-menu-copy").is_some());
        assert!(cx.bounds("edit-menu-cut").is_none());
    }

    #[test]
    fn long_press_on_a_link_offers_its_menu_on_a_phone() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (_, markdown, cx) = open_body("Alpha beta\n\n[click](https://example.com)", cx);
        cx.update(|_, cx| {
            crate::window_seam::force_mobile_layout(cx);
            crate::widgets::menu::init(cx);
        });
        cx.resize(fuju::Size::new(360., 640.));
        draw(cx);
        let (text, link) = cx.update(|_, cx| {
            let state = markdown.read(cx);
            let text = state.list_state.bounds_for_item(0).unwrap();
            let link = state.list_state.bounds_for_item(1).unwrap();
            (
                fuju::Point::new(5., text.center().y),
                fuju::Point::new(5., link.center().y),
            )
        });

        long_press(cx, link);
        assert_eq!(selected(&markdown, cx), "");
        tap(cx, "menu-item-0");
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));

        long_press(cx, text);
        assert_eq!(selected(&markdown, cx), "Alpha");
        assert!(cx.bounds("menu-item-0").is_none());
    }
}
