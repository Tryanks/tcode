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
    pub rows: Vec<ListRow>,
}
impl ListInfo {
    pub fn row(&self, index: usize) -> Option<&ListRow> {
        let offset = index.checked_sub(self.rows.first()?.index)?;
        self.rows.get(offset).filter(|row| row.index == index)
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
    Remeasure(Range<usize>),
}

#[derive(Default)]
pub(super) struct ListControl {
    pub requests: Vec<ListRequest>,
    pub first: usize,
    pub count: usize,
    pub top: Option<ListPosition>,
    pub following: bool,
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
    pub fn restore_position(self, cx: &mut Cx, position: ListPosition) {
        self.list(cx, ListRequest::Position(position))
    }
    /// Start following immediately, or suspend following at the current row.
    pub fn follow_tail(self, cx: &mut Cx, enabled: bool) {
        self.list(cx, ListRequest::Follow(enabled))
    }
    /// Discard stale intrinsic sizes, including estimates for offscreen rows.
    pub fn remeasure(self, cx: &mut Cx, rows: Range<usize>) {
        self.list(cx, ListRequest::Remeasure(rows))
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
            n.children[1..n.children.len() - 1]
                .iter()
                .enumerate()
                .map(|(offset, &child)| {
                    let row = &self.nodes[child];
                    ListRow {
                        index: control.first + offset,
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
    pub fn list_info(&self, id: NodeId) -> Option<ListInfo> {
        self.tree.borrow().list_info(id)
    }
    pub fn scroll_to_row(&mut self, id: NodeId, index: usize, align: ListAlign) {
        self.tree
            .borrow_mut()
            .request_list(id, ListRequest::Row(index, align));
        self.flush()
    }
}
