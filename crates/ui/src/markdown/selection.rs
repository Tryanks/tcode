use crate::ui_prelude::*;
use std::{cell::RefCell, ops::RangeInclusive, rc::Rc};

use gpui::{
    BorderStyle, Bounds, ClipboardItem, Edges, EntityId, FocusHandle, Half as _, Hitbox,
    HitboxBehavior, LongPressEvent, Modifiers, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, PlatformInput, Point, RenderOnce, ScrollDelta, ScrollEvent, TextLayout,
    TouchPhase, WeakEntity, canvas, point, quad,
};
use gpui_base::{GlobalState, SelectionEdge};

use super::{
    nodes::{BlockNode, TextPosition},
    state::MarkdownState,
};
use crate::touch_selection::{EditMenuItem, TouchSelectionLayout, TouchSelectionOverlay};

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
}

pub(crate) type EntryNodes = Rc<dyn Fn(RangeInclusive<u64>, &App) -> Vec<(u64, Rc<dyn EntryText>)>>;

pub(crate) struct PaintedRun {
    pub(crate) origin: RunOrigin,
    pub(crate) text: SharedString,
    pub(crate) layout: TextLayout,
    pub(crate) bounds: Bounds<Pixels>,
    pub(crate) visible: Bounds<Pixels>,
}

#[derive(Clone, Default)]
pub(crate) struct PaintedRuns(Rc<RefCell<Vec<PaintedRun>>>);

impl PaintedRuns {
    pub(crate) fn clear(&self) {
        self.0.borrow_mut().clear();
    }

    pub(crate) fn push(&self, run: PaintedRun) {
        self.0.borrow_mut().push(run);
    }

    pub(crate) fn borrow(&self) -> std::cell::Ref<'_, Vec<PaintedRun>> {
        self.0.borrow()
    }

    fn char_at(&self, window_point: Point<Pixels>) -> Option<TextPosition> {
        let runs = self.0.borrow();
        let run = runs.iter().find(|run| run.bounds.contains(&window_point))?;
        let offset = run.layout.index_for_position(window_point).ok()?;
        Some(run.origin.position(offset))
    }

    fn position_at(&self, window_point: Point<Pixels>) -> Option<TextPosition> {
        let runs = self.0.borrow();
        let distance = |bounds: &Bounds<Pixels>| {
            let dx = (bounds.left() - window_point.x)
                .max(window_point.x - bounds.right())
                .max(px(0.));
            let dy = (bounds.top() - window_point.y)
                .max(window_point.y - bounds.bottom())
                .max(px(0.));
            dx.as_f32().hypot(dy.as_f32())
        };
        let run = runs
            .iter()
            .min_by(|a, b| distance(&a.bounds).total_cmp(&distance(&b.bounds)))?;
        let offset = if window_point.y < run.bounds.top() {
            0
        } else if window_point.y >= run.bounds.bottom() {
            run.text.len()
        } else {
            nearest_boundary(&run.text, &run.layout, window_point)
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
struct Touch {
    active: bool,
    menu_open: bool,
    panning: bool,
    dragging: Option<(SelectionEdge, Point<Pixels>)>,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum SelectionGesture {
    Began,
    Ended,
}

pub struct SelectionDocument {
    anchor: Option<DocPoint>,
    focus: Option<DocPoint>,
    gesture: Option<DocPoint>,
    unit: Option<(Unit, DocPoint, DocPoint)>,
    entries: EntryNodes,
    frame: Rc<RefCell<Frame>>,
    touch: Touch,
    auto_scroll: gpui_base::AutoScroll,
}

#[derive(Default)]
struct Frame {
    viewport: Option<Bounds<Pixels>>,
    participants: Vec<Participant>,
    edges: (Option<Bounds<Pixels>>, Option<Bounds<Pixels>>),
}

struct Participant {
    entry: u64,
    bounds: Bounds<Pixels>,
    view: EntityId,
    focus: FocusHandle,
    runs: PaintedRuns,
}

impl gpui::EventEmitter<SelectionGesture> for SelectionDocument {}

impl SelectionDocument {
    pub(crate) fn new(entries: EntryNodes) -> Self {
        Self {
            anchor: None,
            focus: None,
            gesture: None,
            unit: None,
            entries,
            frame: Rc::default(),
            touch: Touch::default(),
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

    pub(crate) fn is_selecting(&self) -> bool {
        self.gesture.is_some()
    }

    pub(crate) fn span_positions(&self) -> Option<(DocPoint, DocPoint)> {
        let (start, end) = self.span()?;
        Some((start.clone(), end.clone()))
    }

    pub(crate) fn selection_anchor_bounds(&self) -> Option<Bounds<Pixels>> {
        let (start, _) = self.span()?;
        let frame = self.frame.borrow();
        let viewport = frame.viewport;
        for participant in &frame.participants {
            if participant.entry != start.entry {
                continue;
            }
            for run in participant.runs.borrow().iter() {
                let Some(range) = self.run_range(participant.entry, &run.origin, run.text.len())
                else {
                    continue;
                };
                let Some(start_pos) = run.layout.position_for_index(range.start) else {
                    continue;
                };
                let end_pos = run.layout.position_for_index(range.end);
                let height = run.layout.line_height();
                let right = match end_pos {
                    Some(end) if end.y == start_pos.y => end.x.max(start_pos.x + px(1.)),
                    _ => run.bounds.right().max(start_pos.x + px(1.)),
                };
                let rect = Bounds::from_corners(start_pos, point(right, start_pos.y + height));
                if viewport.is_none_or(|vp| {
                    rect.bottom() >= vp.top()
                        && rect.top() <= vp.bottom()
                        && rect.right() >= vp.left()
                        && rect.left() <= vp.right()
                }) {
                    return Some(rect);
                }
            }
        }
        None
    }

    pub fn selected_text(&self, cx: &App) -> String {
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

    pub fn clear(&mut self, cx: &mut Context<Self>) {
        if self.anchor.is_none() && !self.touch.active {
            return;
        }
        self.anchor = None;
        self.focus = None;
        self.set_gesture(None, cx);
        self.unit = None;
        self.touch = Touch::default();
        self.changed(cx);
    }

    pub(crate) fn move_entries(&mut self, by: i64, cx: &mut Context<Self>) {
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

    pub(crate) fn select_entry(&mut self, entry: u64, cx: &mut Context<Self>) {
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
        let run_start = DocPoint {
            entry,
            position: origin.position(0),
        };
        let run_end = DocPoint {
            entry,
            position: origin.position(len),
        };
        if *end <= run_start || *start >= run_end {
            return None;
        }
        let local = |point: &DocPoint, default: usize| {
            if point.entry == entry
                && *point.position.path == *origin.path
                && point.position.line == origin.line
            {
                point.position.offset.saturating_sub(origin.base).min(len)
            } else {
                default
            }
        };
        let range = local(start, 0)..local(end, len);
        (range.start < range.end).then_some(range)
    }

    fn changed(&self, cx: &mut Context<Self>) {
        let views: Vec<EntityId> = self
            .frame
            .borrow()
            .participants
            .iter()
            .map(|participant| participant.view)
            .collect();
        let app: &mut App = cx;
        for view in views {
            app.notify(view);
        }
        cx.notify();
    }

    fn set(&mut self, anchor: DocPoint, focus: DocPoint, cx: &mut Context<Self>) {
        if self.anchor.as_ref() == Some(&anchor) && self.focus.as_ref() == Some(&focus) {
            return;
        }
        self.anchor = Some(anchor);
        self.focus = Some(focus);
        self.changed(cx);
    }

    fn point_at(&self, window_point: Point<Pixels>) -> Option<DocPoint> {
        let frame = self.frame.borrow();
        let y = window_point.y;
        let on = frame
            .participants
            .iter()
            .find(|p| p.bounds.top() <= y && y < p.bounds.bottom());
        if let Some(participant) = on
            && let Some(position) = participant.runs.position_at(window_point)
        {
            return Some(DocPoint {
                entry: participant.entry,
                position,
            });
        }
        let above = frame
            .participants
            .iter()
            .filter(|p| p.bounds.top() <= y)
            .max_by_key(|p| p.bounds.bottom().as_f32().to_bits());
        if let Some(above) = above {
            return Some(DocPoint {
                entry: above.entry,
                position: TextPosition::end(),
            });
        }
        frame
            .participants
            .iter()
            .min_by_key(|p| p.bounds.top().as_f32().to_bits())
            .map(|below| DocPoint {
                entry: below.entry,
                position: TextPosition::start(),
            })
    }

    fn char_at(&self, window_point: Point<Pixels>) -> Option<DocPoint> {
        let frame = self.frame.borrow();
        frame.participants.iter().find_map(|participant| {
            let position = participant.runs.char_at(window_point)?;
            Some(DocPoint {
                entry: participant.entry,
                position,
            })
        })
    }

    fn segment_text(&self, point: &DocPoint, cx: &App) -> Option<String> {
        let (_, node) = (self.entries)(point.entry..=point.entry, cx)
            .into_iter()
            .next()?;
        node.segment_text(&point.position.path, point.position.line)
    }

    fn unit_at(&self, unit: Unit, point: &DocPoint, cx: &App) -> Option<(DocPoint, DocPoint)> {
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

    fn press(&mut self, point: DocPoint, extend: bool, cx: &mut Context<Self>) {
        self.touch = Touch::default();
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

    fn select_unit(&mut self, unit: Unit, point: &DocPoint, cx: &mut Context<Self>) -> bool {
        self.touch = Touch::default();
        self.set_gesture(None, cx);
        let Some((start, end)) = self.unit_at(unit, point, cx) else {
            self.unit = None;
            return false;
        };
        self.unit = Some((unit, start.clone(), end.clone()));
        self.set(start, end, cx);
        true
    }

    fn hold_unit(&mut self, cx: &mut Context<Self>) {
        let start = self.unit.as_ref().map(|(_, start, _)| start.clone());
        self.set_gesture(start, cx);
    }

    fn extend_unit(
        &mut self,
        (unit, start, end): (Unit, DocPoint, DocPoint),
        point: DocPoint,
        cx: &mut Context<Self>,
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

    fn drag(&mut self, point: DocPoint, cx: &mut Context<Self>) {
        let Some(anchor) = self.gesture.clone() else {
            return;
        };
        match self.unit.clone() {
            Some(unit) => self.extend_unit(unit, point, cx),
            None => self.set(anchor, point, cx),
        }
    }

    fn release(&mut self, cx: &mut Context<Self>) {
        self.set_gesture(None, cx);
    }

    fn set_gesture(&mut self, gesture: Option<DocPoint>, cx: &mut Context<Self>) {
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
        }
    }

    fn selection_focus(&self) -> Option<FocusHandle> {
        let (start, _) = self.span()?;
        self.frame
            .borrow()
            .participants
            .iter()
            .find(|p| p.entry == start.entry)
            .map(|p| p.focus.clone())
    }

    pub(crate) fn touch_layout(&self) -> Option<TouchSelectionLayout> {
        if !self.touch.active {
            return None;
        }
        let frame = self.frame.borrow();
        let (start, end) = frame.edges;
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

    pub(crate) fn register_edge(
        &self,
        entry: u64,
        origin: &RunOrigin,
        range: &std::ops::Range<usize>,
        layout: &TextLayout,
        visible: Bounds<Pixels>,
    ) {
        if !self.touch.active {
            return;
        }
        let Some((start, end)) = self.span() else {
            return;
        };
        let caret = |offset| {
            layout
                .position_for_index(offset)
                .map(|origin| Bounds::new(origin, gpui::size(px(0.), layout.line_height())))
                .filter(|caret| visible.contains(&caret.center()))
        };
        let mut frame = self.frame.borrow_mut();
        let point = |offset| DocPoint {
            entry,
            position: origin.position(offset),
        };
        if point(range.start) == *start {
            frame.edges.0 = caret(range.start);
        }
        if point(range.end) == *end {
            frame.edges.1 = caret(range.end);
        }
    }

    pub(crate) fn register_participant(
        &self,
        entry: u64,
        bounds: Bounds<Pixels>,
        view: EntityId,
        focus: &FocusHandle,
        runs: &PaintedRuns,
    ) {
        let mut frame = self.frame.borrow_mut();
        frame.participants.retain(|p| p.view != view);
        frame.participants.push(Participant {
            entry,
            bounds,
            view,
            focus: focus.clone(),
            runs: runs.clone(),
        });
    }

    fn begin_frame(&self, viewport: Bounds<Pixels>) {
        let mut frame = self.frame.borrow_mut();
        frame.participants.clear();
        frame.edges = (None, None);
        frame.viewport = Some(viewport);
    }

    fn touch_drag(
        &mut self,
        edge: SelectionEdge,
        phase: TouchPhase,
        position: Point<Pixels>,
        cx: &mut Context<Self>,
    ) {
        match phase {
            TouchPhase::Started => {
                let caret = match edge {
                    SelectionEdge::Start => self.frame.borrow().edges.0,
                    SelectionEdge::End => self.frame.borrow().edges.1,
                };
                let offset = caret.map_or(Point::default(), |caret| caret.center() - position);
                self.touch.dragging = Some((edge, offset));
                self.unit = None;
                cx.notify();
            }
            TouchPhase::Moved => {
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
            TouchPhase::Ended | TouchPhase::Cancelled => {
                self.touch.dragging = None;
                self.touch.menu_open = true;
                self.changed(cx);
            }
        }
    }
}

fn word_at(text: &str, offset: usize, cx: &App) -> Option<std::ops::Range<usize>> {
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

#[derive(IntoElement)]
pub struct SelectionArea {
    document: Entity<SelectionDocument>,
    child: AnyElement,
    base: gpui::Div,
}

impl SelectionArea {
    pub fn new(document: &Entity<SelectionDocument>, child: impl IntoElement) -> Self {
        Self {
            document: document.clone(),
            child: child.into_any_element(),
            base: div(),
        }
    }
}

impl gpui::Styled for SelectionArea {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.base.style()
    }
}

impl RenderOnce for SelectionArea {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let document = self.document;
        let listener = {
            let document = document.clone();
            let prepaint_document = document.clone();
            canvas(
                move |bounds, window, cx| {
                    let viewport = window.content_mask().bounds;
                    prepaint_document.read(cx).begin_frame(viewport);
                    window.insert_hitbox(bounds, HitboxBehavior::Normal)
                },
                move |_, hitbox, window, _| listen(&document, hitbox, window),
            )
            .absolute()
            .size_full()
        };
        let touch = {
            let source = document.clone();
            let drag = document.clone();
            let copy = document.clone();
            let select_all = document.clone();
            TouchSelectionOverlay::new(
                (
                    "document-touch-selection",
                    document.entity_id().as_u64() as usize,
                ),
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
                        cx.write_to_clipboard(ClipboardItem::new_string(text));
                    }
                    copy.update(cx, |document, cx| {
                        document.touch.menu_open = false;
                        cx.notify();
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
            .into_elements(window, cx)
        };
        kids!(
            self.base.relative().on_action(
                clone_move!(document => move |_: &gpui_base::input::Copy, _, cx| {
                    let text = document.read(cx).selected_text(cx);
                    if text.is_empty() {
                        cx.propagate();
                        return;
                    }
                    cx.write_to_clipboard(ClipboardItem::new_string(text));
                })
            ),
            listener,
            self.child,
            ..touch
        )
    }
}

fn listen(document: &Entity<SelectionDocument>, hitbox: Hitbox, window: &mut Window) {
    window.on_mouse_event(
        clone_move!(document => move |event: &ScrollEvent, phase, _, cx| {
            if !phase.capture() || !document.read(cx).touch.active {
                return;
            }
            let panning = matches!(event.touch_phase, TouchPhase::Started | TouchPhase::Moved);
            document.update(cx, |document, cx| {
                if document.touch.panning != panning {
                    document.touch.panning = panning;
                    document.changed(cx);
                }
            });
        }),
    );
    window.on_mouse_event(
        clone_move!(document, hitbox => move |event: &MouseDownEvent, phase, window, cx| {
            if !phase.bubble() || event.button != MouseButton::Left || !hitbox.is_hovered(window) {
                return;
            }
            GlobalState::init(cx);
            if GlobalState::is_touch_press(cx) {
                document.update(cx, |document, cx| document.clear(cx));
                return;
            }
            if event.click_count > 1 {
                let unit = if event.click_count == 2 {
                    Unit::Word
                } else {
                    Unit::Line
                };
                if let Some(point) = document.read(cx).char_at(event.position) {
                    document.update(cx, |document, cx| {
                        if document.select_unit(unit, &point, cx) {
                            document.hold_unit(cx);
                        }
                    });
                    focus_selection(&document, window, cx);
                }
                return;
            }
            let Some(point) = document.read(cx).point_at(event.position) else {
                document.update(cx, |document, cx| document.clear(cx));
                return;
            };
            document.update(cx, |document, cx| {
                document.press(point, event.modifiers.shift, cx)
            });
        }),
    );
    window.on_mouse_event(
        clone_move!(document => move |event: &MouseMoveEvent, phase, window, cx| {
            if !phase.capture() || document.read(cx).gesture.is_none() {
                return;
            }
            if event.pressed_button != Some(MouseButton::Left) || cx.has_active_drag() {
                document.update(cx, |document, cx| document.release(cx));
                return;
            }
            follow(&document, event.position, window, cx);
        }),
    );
    window.on_mouse_event(
        clone_move!(document => move |event: &MouseUpEvent, phase, window, cx| {
            if !phase.capture()
                || event.button != MouseButton::Left
                || document.read(cx).gesture.is_none()
            {
                return;
            }
            document.update(cx, |document, cx| document.release(cx));
            focus_selection(&document, window, cx);
        }),
    );
    window.on_mouse_event(
        clone_move!(document => move |event: &LongPressEvent, phase, window, cx| {
            let started = event.phase == TouchPhase::Started;
            if phase.capture() {
                if started && !hitbox.is_hovered(window) {
                    document.update(cx, |document, cx| document.clear(cx));
                }
                return;
            }
            if started {
                if window.default_prevented() || !hitbox.is_hovered(window) {
                    return;
                }
                let Some(point) = document.read(cx).char_at(event.start_position) else {
                    return;
                };
                document.update(cx, |document, cx| {
                    if document.select_unit(Unit::Word, &point, cx) {
                        let start = document.span().map(|(start, _)| start.clone());
                        document.set_gesture(start, cx);
                    }
                    document.touch.active = document.has_selection();
                });
                if document.read(cx).touch.active {
                    window.capture_long_press(&document);
                    window.prevent_default();
                    cx.stop_propagation();
                    crate::haptics::long_press();
                }
                return;
            }
            if !window.has_long_press_capture(&document) {
                return;
            }
            match event.phase {
                TouchPhase::Moved => {
                    if let Some(point) = document.read(cx).point_at(event.position) {
                        document.update(cx, |document, cx| document.drag(point, cx));
                    }
                }
                _ => {
                    document.update(cx, |document, cx| {
                        document.set_gesture(None, cx);
                        document.touch.menu_open = true;
                        document.changed(cx);
                    });
                    focus_selection(&document, window, cx);
                }
            }
        }),
    );
}

fn focus_selection(document: &Entity<SelectionDocument>, window: &mut Window, cx: &mut App) {
    if let Some(focus) = document.read(cx).selection_focus() {
        focus.focus(window, cx);
    }
}

fn follow(
    document: &Entity<SelectionDocument>,
    position: Point<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    if let Some(point) = document.read(cx).point_at(position) {
        document.update(cx, |document, cx| document.drag(point, cx));
    }
    let handle = window.window_handle();
    document.update(cx, |document, cx| {
        let delta = document
            .frame
            .borrow()
            .viewport
            .and_then(|viewport| gpui_base::AutoScroll::compute_delta(position.y, viewport));
        document
            .auto_scroll
            .set(delta, cx, move |delta, document, cx| {
                let Some(viewport) = document.frame.borrow().viewport else {
                    return;
                };
                let document = cx.weak_entity();
                cx.defer(move |cx| {
                    _ = handle.update(cx, |_, window, cx| {
                        let pointer = window.mouse_position();
                        window.dispatch_event(
                            PlatformInput::Scroll(ScrollEvent {
                                position: clamp_into(pointer, viewport),
                                delta: ScrollDelta::Pixels(point(px(0.), -delta)),
                                modifiers: Modifiers::default(),
                                ..Default::default()
                            }),
                            cx,
                        );
                        if let Some(document) = document.upgrade()
                            && let Some(point) = document.read(cx).point_at(pointer)
                        {
                            document.update(cx, |document, cx| document.drag(point, cx));
                        }
                    });
                });
            });
    });
}

fn clamp_into(pointer: Point<Pixels>, bounds: Bounds<Pixels>) -> Point<Pixels> {
    point(
        pointer
            .x
            .max(bounds.left() + px(1.))
            .min(bounds.right() - px(1.)),
        pointer
            .y
            .max(bounds.top() + px(1.))
            .min(bounds.bottom() - px(1.)),
    )
}

pub(crate) fn nearest_boundary(
    text: &str,
    layout: &TextLayout,
    window_point: Point<Pixels>,
) -> usize {
    let offset = match layout.index_for_position(window_point) {
        Ok(offset) => offset,
        Err(nearest) => return nearest.min(text.len()),
    };
    let Some(next_offset) = text
        .get(offset..)
        .and_then(|rest| rest.chars().next())
        .map(|character| offset + character.len_utf8())
    else {
        return offset.min(text.len());
    };
    let Some(position) = layout.position_for_index(offset) else {
        return offset;
    };
    let width = layout
        .position_for_index(next_offset)
        .filter(|next| next.y == position.y)
        .map_or_else(|| layout.line_height().half(), |next| next.x - position.x);
    if window_point.x >= position.x + width.half() {
        next_offset
    } else {
        offset
    }
}

pub(crate) fn own_document(
    state: WeakEntity<MarkdownState>,
    cx: &mut App,
) -> Entity<SelectionDocument> {
    cx.new(|_| {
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
    pub(crate) document: Entity<SelectionDocument>,
    pub(crate) entry: u64,
}

impl Membership {
    pub(crate) fn selected_range(
        &self,
        origin: &RunOrigin,
        len: usize,
        cx: &App,
    ) -> Option<std::ops::Range<usize>> {
        self.document.read(cx).run_range(self.entry, origin, len)
    }

    pub(crate) fn register_edge(
        &self,
        run: &PaintedRun,
        selected: &std::ops::Range<usize>,
        cx: &App,
    ) {
        self.document.read(cx).register_edge(
            self.entry,
            &run.origin,
            selected,
            &run.layout,
            run.visible,
        );
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum AnnotationHighlight {
    Pending,
    Draft,
    Flash,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AnnotationMark {
    pub number: usize,
    pub text: String,
    pub offset: Option<usize>,
    pub kind: AnnotationHighlight,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct ResolvedAnnotationMark {
    pub(crate) number: usize,
    pub(crate) start: TextPosition,
    pub(crate) end: TextPosition,
    pub(crate) kind: AnnotationHighlight,
}

pub(crate) fn locate_annotation_marks(
    root: &BlockNode,
    marks: &[AnnotationMark],
) -> Vec<ResolvedAnnotationMark> {
    if marks.is_empty() {
        return Vec::new();
    }
    let mut combined = String::new();
    let mut map: Vec<(Vec<u32>, u32, usize, usize)> = Vec::new();
    root.for_each_segment(&mut |path, line, text, _| {
        let path_vec = path.to_vec();
        for (byte_idx, ch) in text.char_indices() {
            combined.push(ch);
            if !ch.is_whitespace() {
                map.push((path_vec.clone(), line, byte_idx, byte_idx + ch.len_utf8()));
            }
        }
    });
    if map.is_empty() {
        return Vec::new();
    }
    let mut out = Vec::new();
    for mark in marks {
        let Some((start_ix, end_ix)) =
            tcode_core::annotations::find_compact(&combined, &mark.text, mark.offset)
        else {
            continue;
        };
        let (Some(start_pos), Some(end_pos)) = (map.get(start_ix), map.get(end_ix - 1)) else {
            continue;
        };
        out.push(ResolvedAnnotationMark {
            number: mark.number,
            start: TextPosition {
                path: start_pos.0.clone(),
                line: start_pos.1,
                offset: start_pos.2,
            },
            end: TextPosition {
                path: end_pos.0.clone(),
                line: end_pos.1,
                offset: end_pos.3,
            },
            kind: mark.kind,
        });
    }
    out
}

pub(crate) fn compact_offset_before(root: &BlockNode, position: &TextPosition) -> usize {
    let mut count = 0;
    root.for_each_segment(&mut |path, line, text, _| {
        let seg_start = TextPosition {
            path: path.to_vec(),
            line,
            offset: 0,
        };
        let seg_end = TextPosition {
            offset: text.len(),
            ..seg_start.clone()
        };
        if seg_end <= *position {
            count += text.chars().filter(|ch| !ch.is_whitespace()).count();
        } else if seg_start < *position {
            let cut = position.offset.min(text.len());
            let mut safe = cut;
            while !text.is_char_boundary(safe) {
                safe -= 1;
            }
            count += text[..safe]
                .chars()
                .filter(|ch| !ch.is_whitespace())
                .count();
        }
    });
    count
}

pub(crate) fn annotation_run_range(
    mark: &ResolvedAnnotationMark,
    origin: &RunOrigin,
    len: usize,
) -> Option<(std::ops::Range<usize>, bool)> {
    let run_start = origin.position(0);
    let run_end = origin.position(len);
    if mark.end <= run_start || mark.start >= run_end {
        return None;
    }
    let local = |point: &TextPosition, default: usize| {
        if *point.path == *origin.path && point.line == origin.line {
            point.offset.saturating_sub(origin.base).min(len)
        } else {
            default
        }
    };
    let start = local(&mark.start, 0);
    let end = local(&mark.end, len);
    if start >= end {
        return None;
    }
    let is_end = *mark.end.path == *origin.path
        && mark.end.line == origin.line
        && mark.end.offset <= origin.base + len
        && mark.end.offset > origin.base;
    Some((start..end, is_end))
}

pub(crate) fn paint_highlight_range(
    range: &std::ops::Range<usize>,
    color: gpui::Hsla,
    text_layout: &TextLayout,
    bounds: Bounds<Pixels>,
    window: &mut Window,
) {
    let (Some(start_position), Some(end_position)) = (
        text_layout.position_for_index(range.start),
        text_layout.position_for_index(range.end),
    ) else {
        return;
    };
    let line_height = text_layout.line_height();
    let paint = |bounds, window: &mut Window| {
        window.paint_quad(quad(
            bounds,
            px(0.),
            color,
            Edges::default(),
            gpui::transparent_black(),
            BorderStyle::default(),
        ));
    };
    if start_position.y == end_position.y {
        paint(
            Bounds::from_corners(
                start_position,
                point(end_position.x, end_position.y + line_height),
            ),
            window,
        );
        return;
    }
    paint(
        Bounds::from_corners(
            start_position,
            point(bounds.right(), start_position.y + line_height),
        ),
        window,
    );
    if end_position.y > start_position.y + line_height {
        paint(
            Bounds::from_corners(
                point(bounds.left(), start_position.y + line_height),
                point(bounds.right(), end_position.y),
            ),
            window,
        );
    }
    paint(
        Bounds::from_corners(
            point(bounds.left(), end_position.y),
            point(end_position.x, end_position.y + line_height),
        ),
        window,
    );
}

pub(crate) fn paint_annotation_badge(
    number: usize,
    range_end: usize,
    draft: bool,
    text_layout: &TextLayout,
    window: &mut Window,
    cx: &mut App,
) {
    let Some(end_pos) = text_layout.position_for_index(range_end) else {
        return;
    };
    let label = SharedString::from(number.to_string());
    let font_size = px(10.);
    let theme = cx.theme();
    let fg = theme.primary_foreground;
    let bg = if draft {
        theme.primary.alpha(0.85)
    } else {
        theme.primary
    };
    let text_style = window.text_style();
    let mut font = text_style.font();
    font.weight = gpui::FontWeight::SEMIBOLD;
    let run = gpui::TextRun {
        len: label.len(),
        font,
        color: fg,
        background_color: None,
        underline: None,
        strikethrough: None,
    };
    let shaped = window
        .text_system()
        .shape_line(label, font_size, &[run], None);
    let badge_h = px(16.);
    let badge_w = (shaped.width + px(8.)).max(badge_h);
    let visible = window.content_mask().bounds;
    if visible.size.width < badge_w
        || visible.size.height < badge_h
        || end_pos.y < visible.top()
        || end_pos.y >= visible.bottom()
        || end_pos.x < visible.left()
        || end_pos.x > visible.right()
    {
        return;
    }
    let origin = point(
        (end_pos.x - badge_w * 0.35).clamp(visible.left(), visible.right() - badge_w),
        (end_pos.y - badge_h * 0.65).clamp(visible.top(), visible.bottom() - badge_h),
    );
    window.paint_quad(quad(
        Bounds::new(origin, gpui::size(badge_w, badge_h)),
        badge_h * 0.5,
        bg,
        Edges::default(),
        gpui::transparent_black(),
        BorderStyle::default(),
    ));
    let text_origin = point(
        origin.x + (badge_w - shaped.width) * 0.5,
        origin.y + (badge_h - font_size) * 0.5 - px(1.),
    );
    let _ = shaped.paint(
        text_origin,
        font_size,
        gpui::TextAlign::Left,
        None,
        window,
        cx,
    );
}

pub(crate) fn paint_selected(
    selected: &std::ops::Range<usize>,
    text_layout: &TextLayout,
    bounds: Bounds<Pixels>,
    window: &mut Window,
    cx: &mut App,
) {
    paint_highlight_range(selected, cx.theme().selection, text_layout, bounds, window);
}

#[cfg(test)]
mod tests {
    use std::cell::OnceCell;

    use gpui::{Context, Render, TestAppContext, VisualTestContext, size};

    use super::*;
    use crate::{
        markdown::{MarkdownView, state::MarkdownState},
        widgets::input::{Textarea, TextareaState},
    };

    use crate::test_frames::{click_draw as tap, draw, long_press_at as long_press};

    fn document_of(markdown: &Entity<MarkdownState>, cx: &App) -> Entity<SelectionDocument> {
        markdown
            .read(cx)
            .selection
            .as_ref()
            .unwrap()
            .document
            .clone()
    }

    fn menu_open(markdown: &Entity<MarkdownState>, cx: &mut VisualTestContext) -> Option<bool> {
        cx.update(|_, cx| {
            document_of(markdown, cx)
                .read(cx)
                .touch_layout()
                .map(|layout| layout.menu_open)
        })
    }

    fn selected(markdown: &Entity<MarkdownState>, cx: &mut VisualTestContext) -> String {
        cx.update(|_, cx| document_of(markdown, cx).read(cx).selected_text(cx))
    }

    struct Body {
        markdown: Entity<MarkdownState>,
    }

    impl Render for Body {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(MarkdownView::new(&self.markdown).selectable(true))
        }
    }

    fn open_body<'a>(
        text: &str,
        cx: &'a mut TestAppContext,
    ) -> (
        Entity<Body>,
        Entity<MarkdownState>,
        &'a mut VisualTestContext,
    ) {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let text = text.to_string();
        let body = Rc::new(OnceCell::new());
        let (_, cx) = cx.add_window_view({
            let body = body.clone();
            move |window, cx| {
                let markdown = cx.new(|cx| MarkdownState::new(&text, cx));
                let view = cx.new(|_| Body { markdown });
                body.set(view.clone()).ok().unwrap();
                gpui_base::Root::new(view, window, cx)
            }
        });
        let body = body.get().unwrap().clone();
        let markdown = body.read_with(cx, |body, _| body.markdown.clone());
        (body, markdown, cx)
    }

    #[gpui::test]
    fn long_press_on_a_message_offers_copy_and_select_all_past_the_viewport(
        cx: &mut TestAppContext,
    ) {
        let paragraphs = (0..40)
            .map(|ix| format!("Paragraph {ix} of the message."))
            .collect::<Vec<_>>();
        let text = paragraphs.join("\n\n")
            + "\n\n```text\nfirst line\nsecond line\n```\n\n| name | value |\n| --- | --- |\n| alpha | beta |";
        let expected =
            paragraphs.join("\n") + "\nfirst line\nsecond line\nname\tvalue\nalpha\tbeta";
        let (_, markdown, cx) = open_body(&text, cx);
        cx.simulate_resize(size(px(320.), px(120.)));
        draw(cx);

        long_press(cx, point(px(12.), px(8.)));
        assert_eq!(selected(&markdown, cx), "Paragraph");
        assert!(cx.debug_bounds("edit-menu-copy").is_some());
        assert!(cx.debug_bounds("edit-menu-select-all").is_some());
        assert!(cx.debug_bounds("edit-menu-cut").is_none());
        assert!(cx.debug_bounds("edit-menu-paste").is_none());

        tap(cx, "edit-menu-select-all");
        assert_eq!(selected(&markdown, cx), expected);
        assert!(cx.debug_bounds("edit-menu-copy").is_some());

        tap(cx, "edit-menu-copy");
        assert_eq!(
            cx.update(|_, cx| cx.read_from_clipboard().and_then(|item| item.text())),
            Some(expected)
        );
        assert!(cx.debug_bounds("edit-menu").is_none());

        cx.simulate_click(point(px(200.), px(8.)), Modifiers::default());
        draw(cx);
        assert_eq!(menu_open(&markdown, cx), None);
        assert!(cx.debug_bounds("edit-menu").is_none());
    }

    struct Page {
        markdown: Entity<MarkdownState>,
        textarea: Entity<TextareaState>,
    }

    impl Render for Page {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            div()
                .size_full()
                .child(
                    div()
                        .h(px(60.))
                        .child(MarkdownView::new(&self.markdown).selectable(true)),
                )
                .child(div().h(px(100.)))
                .child(div().h(px(60.)).child(Textarea::new(&self.textarea)))
        }
    }

    #[gpui::test]
    fn one_touch_selection_at_a_time_between_a_message_and_the_composer(cx: &mut TestAppContext) {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        cx.update(crate::test_client::init);
        cx.update(crate::markdown::init);
        let page = Rc::new(OnceCell::new());
        let (_, cx) = cx.add_window_view({
            let page = page.clone();
            move |window, cx| {
                let textarea =
                    cx.new(|cx| TextareaState::new(window, cx).default_value("draft text"));
                let markdown = cx.new(|cx| MarkdownState::new("quick select value", cx));
                let view = cx.new(|_| Page { markdown, textarea });
                page.set(view.clone()).ok().unwrap();
                gpui_base::Root::new(view, window, cx)
            }
        });
        let (markdown, textarea) = page
            .get()
            .unwrap()
            .read_with(cx, |page, _| (page.markdown.clone(), page.textarea.clone()));
        cx.simulate_resize(size(px(320.), px(400.)));
        draw(cx);

        long_press(cx, point(px(12.), px(8.)));
        assert_eq!(menu_open(&markdown, cx), Some(true));

        assert!(cx.debug_bounds("edit-menu-copy").is_some());
        assert!(cx.debug_bounds("edit-menu-cut").is_none());

        let draft = textarea.read_with(cx, |state, _| state.range_to_bounds(&(0..1)).unwrap());
        long_press(cx, draft.center());
        assert_eq!(menu_open(&markdown, cx), None);
        assert_eq!(
            textarea.read_with(cx, |state, _| state.selected_text().to_string()),
            "draft"
        );
        assert!(cx.debug_bounds("edit-menu-cut").is_some());

        long_press(cx, point(px(12.), px(8.)));
        assert_eq!(menu_open(&markdown, cx), Some(true));
        assert!(cx.debug_bounds("edit-menu-copy").is_some());
        assert!(cx.debug_bounds("edit-menu-cut").is_none());
    }

    #[gpui::test]
    fn long_press_on_a_link_offers_its_menu_on_a_phone(cx: &mut TestAppContext) {
        let (_, markdown, cx) = open_body("Alpha beta\n\n[click](https://example.com)", cx);
        cx.update(|_, cx| {
            crate::window_seam::force_mobile_layout(cx);
            crate::widgets::menu::init(cx);
        });
        cx.simulate_resize(size(px(360.), px(640.)));
        draw(cx);
        let (text, link) = cx.update(|_, cx| {
            let state = markdown.read(cx);
            let text = state.list_state.bounds_for_item(0).unwrap();
            let link = state.list_state.bounds_for_item(1).unwrap();
            (
                point(px(5.), text.center().y),
                point(px(5.), link.center().y),
            )
        });

        long_press(cx, link);
        assert_eq!(selected(&markdown, cx), "");
        tap(cx, "menu-item-0");
        assert_eq!(cx.opened_url().as_deref(), Some("https://example.com"));

        long_press(cx, text);
        assert_eq!(selected(&markdown, cx), "Alpha");
        assert!(cx.debug_bounds("menu-item-0").is_none());
    }
}
