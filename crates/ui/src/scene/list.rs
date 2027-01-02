use super::{Block, Container, Decorate, Key, ListPosition, Typography, Widget, block};
use crate::session::{ClientUi, Page, Projection, Surface};
use fuju::{Addr, Cx, Keyed, ListAlign, ListInfo, ListMetrics, Read, Rect, Target, Ui};
use std::{
    cell::{Cell, RefCell},
    ops::Range,
    rc::Rc,
};

type ScrollHandler = Box<dyn Fn(Range<usize>, &mut Surface, &mut ClientUi)>;
type DrawRow = Box<dyn FnMut(usize, &mut Surface, &mut ClientUi) -> Widget>;

#[derive(Clone)]
pub struct RowList(Rc<Rows>);

struct Rows {
    keys: RefCell<Vec<u64>>,
    next: Cell<u64>,
    overscan: f32,
    estimate: Cell<f32>,
    leading: Cell<f32>,
    info: RefCell<ListInfo>,
    viewport: Cell<Rect>,
    metrics: RefCell<Option<ListMetrics>>,
    handler: RefCell<Option<ScrollHandler>>,
    follow: Cell<bool>,
    dragging: Cell<bool>,
    link: RefCell<Option<(fuju::NodeId, Addr<()>)>>,
    pending: RefCell<Pending>,
    scheduled: Cell<bool>,
}

#[derive(Default)]
struct Pending {
    replace: bool,
    edits: Vec<Splice>,
    remeasure: Vec<Range<usize>>,
    follow: Option<bool>,
    scroll: Option<Jump>,
}

impl Pending {
    fn changes_position(&self) -> bool {
        self.scroll.is_some() || self.follow.is_some() || self.replace || !self.edits.is_empty()
    }
}

struct Splice {
    at: usize,
    removed: Vec<u64>,
    added: Range<u64>,
}

#[derive(Clone, Copy)]
enum Jump {
    Position(ListPosition),
    Reveal(usize),
}

impl RowList {
    pub fn new(count: usize, overscan: f32) -> Self {
        Self(Rc::new(Rows {
            keys: RefCell::new((0..count as u64).collect()),
            next: Cell::new(count as u64),
            estimate: Cell::new(28.),
            leading: Cell::default(),
            overscan,
            info: Default::default(),
            viewport: Default::default(),
            metrics: Default::default(),
            handler: Default::default(),
            follow: Default::default(),
            dragging: Default::default(),
            link: Default::default(),
            pending: Default::default(),
            scheduled: Default::default(),
        }))
    }

    pub fn len(&self) -> usize {
        self.0.keys.borrow().len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn viewport(&self) -> Rect {
        self.0.viewport.get()
    }
    pub fn top(&self) -> ListPosition {
        self.0.info.borrow().top.unwrap_or_default()
    }
    pub fn offset(&self) -> f32 {
        self.0.info.borrow().offset as f32
    }
    pub fn limit(&self) -> f32 {
        self.0.info.borrow().max_offset as f32
    }
    pub fn at_end(&self) -> Option<bool> {
        let info = self.0.info.borrow();
        (info.count == self.len() && !self.viewport().is_empty())
            .then_some(info.offset >= info.max_offset)
    }
    pub fn following(&self) -> bool {
        self.0.info.borrow().following_tail
    }
    pub fn dragging(&self) -> bool {
        self.0.dragging.get()
    }
    pub fn set_dragging(&self, dragging: bool) {
        self.0.dragging.set(dragging);
    }
    pub(crate) fn layout_range(&self) -> Option<Range<usize>> {
        let info = self.0.info.borrow();
        (!info.layout_range.is_empty()).then(|| info.layout_range.clone())
    }
    pub fn bounds_for_item(&self, index: usize) -> Option<Rect> {
        self.0.info.borrow().row(index).map(|row| row.bounds)
    }
    pub fn extent(&self) -> f32 {
        self.0
            .metrics
            .borrow()
            .as_ref()
            .and_then(ListMetrics::extent)
            .map_or_else(|| self.len() as f32 * self.0.estimate.get(), |v| v as f32)
    }
    pub fn estimate(&self, height: f32) {
        if height.is_finite() && height > 0. {
            self.0.estimate.set(height);
        }
    }
    pub fn offset_of(&self, position: ListPosition) -> f32 {
        self.0
            .metrics
            .borrow()
            .as_ref()
            .and_then(|m| m.offset(position))
            .map_or_else(
                || position.index as f32 * self.0.estimate.get() + position.offset,
                |n| n as f32,
            )
    }
    pub fn position(&self, offset: f32) -> Option<ListPosition> {
        self.0
            .metrics
            .borrow()
            .as_ref()?
            .position(f64::from(offset))
    }
    pub fn reveal_offset(&self, index: usize) -> Option<f32> {
        let range = self.0.metrics.borrow().as_ref()?.row(index)?;
        let top = range.start as f32;
        let bottom = range.end as f32 - self.viewport().height;
        Some(self.offset().clamp(top.min(bottom), top.max(bottom)))
    }
    pub fn on_scroll(&self, handler: impl Fn(Range<usize>, &mut Surface, &mut ClientUi) + 'static) {
        self.0.handler.replace(Some(Box::new(handler)));
    }

    fn schedule(&self) {
        if !self.0.scheduled.replace(true)
            && let Some((_, addr)) = self.0.link.borrow().as_ref()
        {
            let _ = addr.send(());
        }
    }

    pub fn follow(&self, enabled: bool) {
        self.0.follow.set(enabled);
        let mut pending = self.0.pending.borrow_mut();
        pending.follow = Some(enabled);
        let mut info = self.0.info.borrow_mut();
        info.following_tail = enabled;
        if enabled {
            pending.scroll = None;
            info.offset = info.max_offset;
            info.top = self
                .0
                .metrics
                .borrow()
                .as_ref()
                .and_then(|m| m.position(info.offset));
        }
        self.schedule();
    }

    pub fn pause(&self) {
        if self.following() {
            self.restore(self.top());
        }
    }

    pub fn restore(&self, position: ListPosition) {
        let mut info = self.0.info.borrow_mut();
        info.top = Some(position);
        info.offset = self
            .0
            .metrics
            .borrow()
            .as_ref()
            .and_then(|m| m.offset(position))
            .unwrap_or_else(|| f64::from(self.offset_of(position)))
            .max(0.);
        info.following_tail = false;
        self.0.pending.borrow_mut().scroll = Some(Jump::Position(position));
        self.schedule();
    }

    pub fn reveal(&self, index: usize) {
        if index >= self.len() {
            return;
        }
        if let Some(y) = self.reveal_offset(index)
            && y != self.offset()
        {
            self.set_offset(y);
        }
        self.0.pending.borrow_mut().scroll = Some(Jump::Reveal(index));
        self.schedule();
    }

    pub fn scroll_by(&self, delta: f32) {
        let offset = self.0.info.borrow().offset;
        self.place(offset + f64::from(delta));
    }
    pub fn set_offset(&self, offset: f32) {
        self.place(f64::from(offset));
    }
    fn place(&self, offset: f64) {
        let end = self.0.info.borrow().max_offset;
        if self.0.follow.get() && offset >= end && offset > 0. {
            self.follow(true);
            return;
        }
        let offset = offset.clamp(0., end);
        let position = self
            .0
            .metrics
            .borrow()
            .as_ref()
            .and_then(|m| m.position(offset))
            .unwrap_or_default();
        self.restore(position);
    }
    pub fn reset(&self, count: usize) {
        {
            let mut info = self.0.info.borrow_mut();
            info.rows.clear();
            info.layout_range = 0..0;
        }
        self.splice(0..self.len(), count);
        if !self.following() {
            self.restore(ListPosition::default());
        }
    }
    pub fn splice(&self, range: Range<usize>, count: usize) {
        let mut keys = self.0.keys.borrow_mut();
        let at = range.start;
        let first = self.0.next.get();
        let added = first..first + count as u64;
        self.0.next.set(added.end);
        let removed: Vec<_> = keys.splice(range.clone(), added.clone()).collect();
        let mut pending = self.0.pending.borrow_mut();
        let mut info = self.0.info.borrow_mut();
        if let Some(top) = info.top.as_mut() {
            if top.index >= range.end {
                top.index = top.index - range.len() + count;
            } else if range.contains(&top.index) {
                top.index = at;
                top.offset = 0.;
            }
            top.index = top.index.min(keys.len().saturating_sub(1));
            if let Some(Jump::Position(ref mut pos)) = pending.scroll {
                *pos = *top;
            }
        }
        if removed.len() + count > 192 || removed.len() == info.count && at == 0 {
            pending.replace = true;
            pending.edits.clear();
        } else if !pending.replace {
            pending.edits.push(Splice { at, removed, added });
        }
        self.schedule();
    }
    pub fn reserve_leading_space(&self, height: f32) {
        if self.0.leading.replace(height) != height {
            self.remeasure_rows(0..1);
        }
    }

    pub fn remeasure(&self) {
        self.remeasure_rows(0..self.len());
    }
    pub fn remeasure_rows(&self, range: Range<usize>) {
        self.0.pending.borrow_mut().remeasure.push(range);
        self.schedule();
    }

    fn sync(&self, cx: &mut Cx, items: Keyed<u64, usize>, target: Target) {
        if !self.0.scheduled.replace(false) {
            return;
        }
        let pending = self.0.pending.take();
        let keys = self.0.keys.borrow();
        if pending.replace {
            items.reconcile(cx, keys.iter().copied().zip(0..));
        } else {
            let mut shift = keys.len();
            for Splice { at, removed, added } in pending.edits {
                let count = (added.end - added.start) as usize;
                if removed.len() != count {
                    shift = shift.min(at + count);
                }
                for k in removed {
                    items.remove(cx, &k);
                }
                for (index, k) in (at..).zip(added) {
                    items.insert_at(cx, index, k, index);
                }
            }
            for (index, &k) in keys.iter().enumerate().skip(shift) {
                items.insert(cx, k, index);
            }
        }
        let leading = self.0.leading.get();
        let mut first = pending.replace;
        if !pending.replace && !pending.remeasure.is_empty() {
            for row in &self.0.info.borrow().rows {
                if pending
                    .remeasure
                    .iter()
                    .any(|range| range.contains(&row.index))
                    && let Some(&key) = keys.get(row.index)
                {
                    items.insert(cx, key, row.index);
                }
            }
        }
        for mut range in pending.remeasure {
            if leading > 0. && range.contains(&0) {
                first = true;
                range.start = 1;
            }
            if !range.is_empty() {
                target.remeasure(cx, range);
            }
        }
        if first && leading > 0. {
            target.remeasure_with_estimate(cx, 0..1, leading + self.0.estimate.get());
        }
        if let Some(enabled) = pending.follow {
            target.follow_tail(cx, enabled);
        }
        match pending.scroll {
            Some(Jump::Position(position)) => target.restore_position(cx, position),
            Some(Jump::Reveal(index)) => target.scroll_to_row(cx, index, ListAlign::Nearest),
            None => {}
        }
    }

    fn mount<T: 'static>(
        &self,
        ui: &mut Ui,
        frame: Read<Frame<T>>,
        page: Page,
        parent: Rc<Projection>,
    ) {
        let items = ui.keyed::<u64, usize>();
        let list = self.clone();
        let owner = parent.owner;
        let rows = page.clone();
        let mut view = ui
            .list(items, move |ui, key, index| {
                let key = *key;
                let list = list.clone();
                let row = Projection::new(owner);
                let local = RefCell::new(Default::default());
                let app = rows.clone();
                let target = rows.clone();
                ui.compose(
                    move |rx: &fuju::Rx| {
                        let index = index.try_with(rx, |ix| *ix).ok()?;
                        if list.0.keys.borrow().get(index) != Some(&key) {
                            return None;
                        }
                        frame.with(rx, |frame| {
                            let widget = app.project(rx, &row, |surface, cx| {
                                surface.begin(&mut local.borrow_mut());
                                let mut widget = (frame.draw.borrow_mut())(index, surface, cx);
                                widget.resolve(surface, cx);
                                surface.end(&mut local.borrow_mut());
                                widget
                            });
                            Some((frame.text.clone(), widget))
                        })
                    },
                    move |branch, row: Option<(Typography, Widget)>| {
                        if let Some((text, widget)) = row {
                            widget.place(0, branch, &text, &target);
                        }
                    },
                );
            })
            .fill()
            .middle_scroll(true)
            .overscan(self.0.overscan)
            .estimated_row_height(self.0.estimate.get())
            .follow_tail(self.0.follow.get());
        let target = view.target();
        let info = view.list_info();
        let geometry = view.geometry();
        self.0.metrics.replace(Some(view.list_metrics()));
        let list = self.clone();
        let address = view.inbox(move |cx, ()| list.sync(cx, items, target));
        self.0.link.replace(Some((target.id(), address)));
        let list = self.clone();
        view.on_dispose(move || {
            if list
                .0
                .link
                .borrow()
                .as_ref()
                .is_some_and(|(id, _)| *id == target.id())
            {
                list.0.link.take();
            }
        });
        self.0.scheduled.set(true);
        {
            let mut pending = self.0.pending.borrow_mut();
            pending.replace = true;
            if pending.scroll.is_none() && !self.following() && self.0.info.borrow().top.is_some() {
                pending.scroll = Some(Jump::Position(self.top()));
            }
        }
        let list = self.clone();
        view.effect(
            move |rx| frame.with(rx, |_| ()),
            move |cx, ()| list.sync(cx, items, target),
        );
        let list = self.clone();
        let mut width = 0.;
        view.effect(
            move |rx| (geometry.get(rx), info.cloned(rx)),
            move |cx, (geom, snapshot)| {
                if !geom.arranged
                    || snapshot.count != list.len()
                    || list.0.pending.borrow().changes_position()
                {
                    return;
                }
                let moved = list.0.viewport.replace(geom.bounds) != geom.bounds;
                if width != geom.content.width {
                    width = geom.content.width;
                    let leading = list.0.leading.get();
                    if leading > 0. {
                        target.remeasure_with_estimate(cx, 0..1, leading + list.0.estimate.get());
                    }
                }
                let changed = !list.0.info.borrow().same_layout(&snapshot);
                list.0.info.replace(snapshot);
                if moved || changed {
                    parent.signal.invalidate(cx);
                }
            },
        );
        let list = self.clone();
        view.on_event(move |cx, event| {
            if let fuju::Event::Scrolled { source, .. } = event
                && source.is_user()
            {
                let range = info.with(cx, |state| {
                    let mut visible = state.visible();
                    let first = visible.next()?.index;
                    Some(first..visible.last().map_or(first + 1, |r| r.index + 1))
                });
                if let (Some(range), Some(handler)) = (range, list.0.handler.borrow().as_ref()) {
                    page.event(cx, |surface, client| handler(range, surface, client));
                }
            }
            false
        });
    }
}

struct Frame<T> {
    input: Option<T>,
    text: Typography,
    draw: RefCell<DrawRow>,
}

pub fn list(
    list: RowList,
    draw: impl FnMut(usize, &mut Surface, &mut ClientUi) -> Widget + 'static,
) -> Block {
    list_by(list, None::<()>, draw)
}

pub(crate) fn list_by<T: PartialEq + 'static>(
    list: RowList,
    input: Option<T>,
    draw: impl FnMut(usize, &mut Surface, &mut ClientUi) -> Widget + 'static,
) -> Block {
    block().fill().child(Widget::build(move |surface, _| {
        let parent = surface.current_projection().clone();
        Widget::retained(
            Some(Key::List(Rc::as_ptr(&list.0) as usize)),
            move |branch, key, page, text| {
                let frame = Frame {
                    input,
                    text: text.clone(),
                    draw: RefCell::new(Box::new(draw)),
                };
                branch.bind_by(
                    key,
                    frame,
                    |a, b| a.input.is_some() && a.input == b.input && a.text == b.text,
                    move |ui, frame| list.mount(ui, frame, page.clone(), parent),
                );
            },
        )
    }))
}
