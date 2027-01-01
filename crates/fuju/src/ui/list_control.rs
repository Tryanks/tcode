//! Commands and published geometry for variable-height virtual lists.
use super::*;
use std::ops::Range;

/// How to bring a virtual row into the viewport.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum ListAlign {
    Start,
    Center,
    End,
    /// Move only far enough to reveal the row.
    #[default]
    Nearest,
}

/// A logical reading position relative to the start of a row.
/// A positive offset puts that part of the row above the content origin.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ListPosition {
    pub index: usize,
    pub offset: f32,
}

#[derive(Clone, Debug, PartialEq)]
pub struct ListRow {
    pub index: usize,
    pub id: NodeId,
    pub bounds: Rect,
    pub visible: Rect,
}

/// A snapshot published after layout. Only mounted rows occupy space here.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct ListInfo {
    pub count: usize,
    pub top: Option<ListPosition>,
    pub following_tail: bool,
    /// Total distance from the start, including offscreen estimates.
    pub offset: f64,
    /// The furthest offset under the current estimates.
    pub max_offset: f64,
    pub rows: Vec<ListRow>,
}
impl ListInfo {
    /// Compare scroll state and mounted row geometry, ignoring node identity.
    ///
    /// An overlay can use this to skip repositioning when new items fill the
    /// same rectangles. Keep the new snapshot if you also need its node IDs.
    /// Ordinary equality detects a remount even when every position matches.
    pub fn same_layout(&self, other: &Self) -> bool {
        let geometry = |r: &ListRow| (r.index, r.bounds, r.visible);
        self.count == other.count
            && self.top == other.top
            && self.following_tail == other.following_tail
            && self.offset == other.offset
            && self.max_offset == other.max_offset
            && self
                .rows
                .iter()
                .map(geometry)
                .eq(other.rows.iter().map(geometry))
    }

    pub fn row(&self, index: usize) -> Option<&ListRow> {
        let offset = self
            .rows
            .binary_search_by_key(&index, |row| row.index)
            .ok()?;
        Some(&self.rows[offset])
    }
    pub fn visible(&self) -> impl Iterator<Item = &ListRow> {
        self.rows.iter().filter(|r| !r.visible.is_empty())
    }
}

#[derive(Clone, Copy)]
pub(super) struct Jump {
    pub position: ListPosition,
    pub align: ListAlign,
}

pub(crate) enum ListRequest {
    Row(usize, ListAlign),
    Position(ListPosition),
    Follow(bool),
    Remeasure(Range<usize>, Option<f32>),
    ResetHeights(Range<usize>, Option<f32>),
}

/// The row holding keyboard focus can be separate from the scrolling range.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct RetainedRow {
    pub id: NodeId,
    pub index: usize,
    pub top: f64,
}

#[derive(Default)]
pub(super) struct ListControl {
    pub retained: Option<RetainedRow>,
    pub requests: Vec<ListRequest>,
    pub first: usize,
    pub count: usize,
    pub top: Option<ListPosition>,
    pub following: bool,
    pub offset: f64,
    pub max_offset: f64,
    pub first_top: f64,
    pub gap: f64,
    pub watch: Option<State<ListInfo>>,
}

impl View<'_> {
    /// Observe the current logical position and the mounted rows. A list
    /// that is hidden keeps its place but reports no visible rows.
    pub fn list_info(&mut self) -> Read<ListInfo> {
        let mut t = self.tree.borrow_mut();
        let state = t.nodes[self.id]
            .list
            .as_mut()
            .expect("expected a virtual list");
        state
            .control
            .watch
            .get_or_insert_with(|| self.rt.state(self.scope, ListInfo::default()))
            .read()
    }
}

impl Target {
    fn list(self, cx: &mut Cx, request: ListRequest) {
        self.requests
            .update(cx, |q| q.push(Request::List(self.id, request)));
    }
    /// Resolve the index against the model at the next layout boundary.
    pub fn scroll_to_row(self, cx: &mut Cx, index: usize, align: ListAlign) {
        self.list(cx, ListRequest::Row(index, align))
    }
    /// Ask a virtual list to restore a saved row anchor and its offset.
    pub fn restore_position(self, cx: &mut Cx, position: ListPosition) {
        self.list(cx, ListRequest::Position(position))
    }
    /// Start following immediately, or suspend following at the current row.
    pub fn follow_tail(self, cx: &mut Cx, enabled: bool) {
        self.list(cx, ListRequest::Follow(enabled))
    }
    /// Remeasure mounted rows and use the given height for each offscreen
    /// row in this range until measured. Use logical pixels, excluding gaps.
    /// Estimates apply at the current content width. Supply a new estimate
    /// after a change of width, a collection reset or [Self::remeasure].
    pub fn remeasure_with_estimate(self, cx: &mut Cx, rows: Range<usize>, px: f32) {
        assert!(px.is_finite() && px > 0.);
        self.list(cx, ListRequest::Remeasure(rows, Some(px)))
    }
    /// Discard stale intrinsic sizes, including estimates for offscreen rows.
    pub fn remeasure(self, cx: &mut Cx, rows: Range<usize>) {
        self.list(cx, ListRequest::Remeasure(rows, None))
    }
}

impl Node {
    pub(crate) fn vertical_scroll(&self) -> (f64, f64) {
        if let Some(list) = &self.list {
            (list.control.offset, list.control.max_offset)
        } else {
            (self.scroll.y.into(), self.scroll_max.y.into())
        }
    }

    pub(crate) fn scroll_to(&mut self, offset: Point) {
        self.scroll = offset;
        if let Some(list) = &mut self.list {
            list.control.offset = if offset.y >= self.scroll_max.y {
                list.control.max_offset
            } else {
                f64::from(offset.y).max(0.)
            };
            self.scroll.y = list.control.offset as f32;
        }
    }

    /// Keep the vertical component of a virtual list in double precision.
    /// Return the distance actually consumed, local to this viewport.
    pub(crate) fn scroll_by(&mut self, delta: Point) -> Point {
        let old = self.scroll;
        self.scroll.x = (old.x + delta.x).clamp(0., self.scroll_max.x);
        let moved_y = if let Some(list) = &mut self.list {
            let c = &mut list.control;
            let before = c.offset;
            c.offset = (before + f64::from(delta.y)).clamp(0., c.max_offset);
            self.scroll.y = c.offset as f32;
            (c.offset - before) as f32
        } else {
            self.scroll.y = (old.y + delta.y).clamp(0., self.scroll_max.y);
            self.scroll.y - old.y
        };
        Point::new(self.scroll.x - old.x, moved_y)
    }
}

impl Tree {
    pub(crate) fn request_list(&mut self, id: NodeId, request: ListRequest) {
        if let Some(list) = self.nodes.get_mut(id).and_then(|n| n.list.as_mut()) {
            list.control.requests.push(request);
            self.changed = true;
        }
    }
    pub(crate) fn list_info(&self, id: NodeId) -> Option<ListInfo> {
        let n = self.nodes.get(id)?;
        let control = &n.list.as_ref()?.control;
        let rows = if n.layout.visible {
            let mut next = control.first;
            n.children[1..n.children.len() - 1]
                .iter()
                .map(|&child| {
                    let row = &self.nodes[child];
                    let index = if let Some(r) = control.retained.filter(|r| r.id == child) {
                        r.index
                    } else {
                        next += 1;
                        next - 1
                    };
                    ListRow {
                        index,
                        id: child,
                        bounds: row.bounds,
                        visible: row.viewport,
                    }
                })
                .collect()
        } else {
            Vec::new()
        };
        Some(ListInfo {
            count: control.count,
            top: control.top,
            following_tail: control.following,
            offset: control.offset,
            max_offset: control.max_offset,
            rows,
        })
    }
    pub(crate) fn publish_list(&self, rt: &mut Runtime, id: NodeId) -> bool {
        let n = &self.nodes[id];
        let Some(state) = n.list.as_ref().and_then(|s| s.control.watch) else {
            return false;
        };
        rt.run(n.scope, |cx| state.set(cx, self.list_info(id).unwrap()))
    }
}

impl App {
    /// Return current scroll estimates and mounted row positions for a virtual list.
    pub fn list_info(&self, id: NodeId) -> Option<ListInfo> {
        self.tree.borrow().list_info(id)
    }
    /// Ask a virtual list to align a zero-based row in its viewport and flush the resulting
    /// layout.
    pub fn scroll_to_row(&mut self, id: NodeId, index: usize, align: ListAlign) {
        self.tree
            .borrow_mut()
            .request_list(id, ListRequest::Row(index, align));
        self.flush()
    }
}
