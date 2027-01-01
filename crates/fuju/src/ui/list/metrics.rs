use super::*;
use std::{ops::Range, rc::Weak};

/// A weak, live view of the measured and estimated offsets of a vertical
/// list. Coordinates start at the top of the first row, excluding padding.
/// Queries are untracked. Use [View::list_info] to follow the viewport.
///
/// Queries read the most recent layout. After resizing a window, call
/// [App::flush] before reading the new positions. An unmounted list has
/// no metrics. Queries during an edit or row construction may return
/// `None`. No query materializes a row.
#[derive(Clone)]
pub struct ListMetrics(Weak<dyn Rows>);

impl ListMetrics {
    fn query<T>(&self, read: impl FnOnce(&Heights) -> Option<T>) -> Option<T> {
        let rows = self.0.upgrade()?;
        let heights = rows.heights()?;
        read(&heights)
    }

    /// Full content height, including gaps but no trailing gap.
    pub fn extent(&self) -> Option<f64> {
        self.query(|h| Some(h.span(0, h.rows.len())))
    }

    /// Content coordinates of a row, excluding its following gap.
    pub fn row(&self, index: usize) -> Option<Range<f64>> {
        self.query(|h| {
            let height = h.rows.get(index)?.pixels(h.estimate);
            let top = h.top(index);
            Some(top..top + f64::from(height))
        })
    }

    /// Has layout measured this row at the current width?
    pub fn measured(&self, index: usize) -> Option<bool> {
        self.query(|h| Some(matches!(h.rows.get(index)?, Height::Measured(_))))
    }

    /// Convert a logical position into a content offset. A signed offset
    /// can deliberately refer to a point beyond that row's bounds.
    pub fn offset(&self, position: ListPosition) -> Option<f64> {
        self.query(|h| {
            (position.offset.is_finite() && position.index < h.rows.len())
                .then(|| h.top(position.index) + f64::from(position.offset))
        })
    }

    /// Clamp to the document. Points in a gap belong to the preceding row,
    /// just as they do when the list chooses its scroll anchor.
    pub fn position(&self, offset: f64) -> Option<ListPosition> {
        self.query(|h| {
            if !offset.is_finite() || h.rows.is_empty() {
                return None;
            }
            let y = offset.clamp(0., h.span(0, h.rows.len()));
            let index = h.index(y);
            Some(ListPosition {
                index,
                offset: (y - h.top(index)) as f32,
            })
        })
    }
}

impl View<'_> {
    /// Obtain a handle to the list's index, valid after layout.
    pub fn list_metrics(&self) -> ListMetrics {
        let t = self.tree.borrow();
        let list = t.nodes[self.id]
            .list
            .as_ref()
            .expect("expected a virtual list");
        ListMetrics(Rc::downgrade(&list.rows))
    }
}

impl App {
    /// Obtain a live coordinate index for an existing virtual list.
    pub fn list_metrics(&self, id: NodeId) -> Option<ListMetrics> {
        let t = self.tree.borrow();
        Some(ListMetrics(Rc::downgrade(
            &t.nodes.get(id)?.list.as_ref()?.rows,
        )))
    }
}
