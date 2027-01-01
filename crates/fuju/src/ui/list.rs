//! Keyed children and a vertical list with measured row heights.
use super::list_control::{Jump, ListControl, RetainedRow};
use super::*;
use std::collections::HashMap;
use taffy::util::ResolveOrZero;

pub(super) fn reorder(tree: &TreeRef, parent: NodeId, children: Vec<NodeId>) -> bool {
    let mut tree = tree.borrow_mut();
    if tree.nodes[parent].children == children {
        return false;
    }
    tree.nodes[parent].children = children;
    tree.structure = true;
    tree.change(parent, true);
    true
}

/// Each row owns its local state, independently of the collection entry.
fn mount(
    rt: &mut Runtime,
    tree: &TreeRef,
    parent: NodeId,
    fragment: bool,
    build: impl FnOnce(&mut Ui),
) -> NodeId {
    mount_child(rt, tree, parent, fragment, build).0
}

pub(super) fn mount_child<R>(
    rt: &mut Runtime,
    tree: &TreeRef,
    parent: NodeId,
    fragment: bool,
    build: impl FnOnce(&mut Ui) -> R,
) -> (NodeId, R) {
    let scope = rt.child(tree.borrow().nodes[parent].scope);
    let id = {
        let mut t = tree.borrow_mut();
        let id = t.insert(Some(parent), scope);
        if fragment {
            t.nodes[id].fragment = true;
        } else {
            t.nodes[id].role = Role::ListItem;
        }
        id
    };
    let result = build(&mut Ui {
        rt,
        tree: tree.clone(),
        parent: id,
        scope,
    });
    (id, result)
}

pub(super) fn unmount(rt: &mut Runtime, tree: &TreeRef, id: NodeId, detached: bool) {
    let scope = tree.borrow().nodes[id].scope;
    if detached {
        tree.borrow_mut().drop_branch(id)
    } else {
        tree.borrow_mut().remove(id)
    }
    rt.dispose(scope);
}

impl Ui<'_> {
    /// Builds every entry once, preserving its children across moves and
    /// replacements. Removing and re-inserting a key starts a new lifetime.
    pub fn each<K: Eq + Hash + Clone + 'static, T: 'static>(
        &mut self,
        items: Keyed<K, T>,
        mut build: impl FnMut(&mut Ui, &K, Read<T>) + 'static,
    ) {
        let v = self.add().modify(|n| n.fragment = true);
        let (tree, parent) = (v.tree, v.id);
        let mut rows = HashMap::<K, (NodeId, Read<T>)>::new();
        v.rt.watch_keys(v.scope, items, move |rt, change| {
            let make = |rt: &mut Runtime,
                        k: &K,
                        r: Read<T>,
                        build: &mut dyn FnMut(&mut Ui, &K, Read<T>)| {
                mount(rt, &tree, parent, true, |ui| build(ui, k, r))
            };
            match change {
                KeyDelta::Reset(keys) => {
                    let mut next = HashMap::with_capacity(keys.len());
                    let mut order = Vec::with_capacity(keys.len());
                    for k in keys {
                        let r = rt.peek(|rx| items.item(rx, &k)).unwrap();
                        let id = if let Some(&(id, old)) = rows.get(&k)
                            && old == r
                        {
                            rows.remove(&k);
                            id
                        } else {
                            make(rt, &k, r, &mut build)
                        };
                        order.push(id);
                        next.insert(k, (id, r));
                    }
                    reorder(&tree, parent, order);
                    for (_, (id, _)) in rows.drain() {
                        unmount(rt, &tree, id, true)
                    }
                    rows = next;
                }
                KeyDelta::Insert { index, key } => {
                    let r = rt.peek(|rx| items.item(rx, &key)).unwrap();
                    let id = make(rt, &key, r, &mut build);
                    rows.insert(key, (id, r));
                    let mut t = tree.borrow_mut();
                    let children = &mut t.nodes[parent].children;
                    children[index..].rotate_right(1);
                }
                KeyDelta::Remove { key, .. } => {
                    let (id, _) = rows.remove(&key).unwrap();
                    unmount(rt, &tree, id, false);
                }
                KeyDelta::Move { from, to } => {
                    let mut t = tree.borrow_mut();
                    let children = &mut t.nodes[parent].children;
                    let moved = children.remove(from);
                    children.insert(to, moved);
                    t.structure = true;
                    t.change(parent, true);
                }
            }
        })
    }

    /// Reconciles a snapshot by unique key. Prefer [Ui::each] for a model
    /// that already supplies incremental updates.
    pub fn each_by<K: Eq + Hash + 'static, T: PartialEq + 'static>(
        &mut self,
        source: impl Input<Vec<T>>,
        key: impl Fn(&T) -> K + 'static,
        build: impl FnMut(&mut Ui, &K, Read<T>) + 'static,
    ) {
        self.each_by_with(source, key, PartialEq::eq, build)
    }

    /// Like [Ui::each_by], with a caller-supplied equality test for values.
    pub fn each_by_with<K: Eq + Hash + 'static, T: 'static>(
        &mut self,
        source: impl Input<Vec<T>>,
        key: impl Fn(&T) -> K + 'static,
        same: impl Fn(&T, &T) -> bool + 'static,
        mut build: impl FnMut(&mut Ui, &K, Read<T>) + 'static,
    ) {
        let v = self.add().modify(|n| n.fragment = true);
        let (tree, parent, scope) = (v.tree, v.id, v.scope);
        let mut rows = HashMap::<K, (NodeId, State<T>)>::new();
        v.rt.structure_input(scope, source, move |rt, values: Vec<T>| {
            let mut next = HashMap::with_capacity(values.len());
            let mut order = Vec::with_capacity(values.len());
            for value in values {
                let k = key(&value);
                assert!(!next.contains_key(&k), "duplicate row key");
                let (id, state) = if let Some((id, state)) = rows.remove(&k) {
                    if !rt.peek(|rx| state.with(rx, |old| same(old, &value))) {
                        rt.run(scope, |cx| state.update(cx, |old| *old = value));
                    }
                    (id, state)
                } else {
                    mount_child(rt, &tree, parent, true, |ui| {
                        let state = ui.state(value);
                        build(ui, &k, state.read());
                        state
                    })
                };
                next.insert(k, (id, state));
                order.push(id);
            }
            reorder(&tree, parent, order);
            for (_, (id, _)) in rows.drain() {
                unmount(rt, &tree, id, true)
            }
            rows = next;
        });
    }

    /// A scrolling column that mounts the visible range and a margin around
    /// it. A row with keyboard focus stays mounted until it loses focus or
    /// leaves the collection. Other rows lose local state when scrolled out
    /// of range. Keep persistent state in the model. Give the list a bounded
    /// height or use [View::grow].
    pub fn list<K: Eq + Hash + Clone + 'static, T: 'static>(
        &mut self,
        items: Keyed<K, T>,
        build: impl FnMut(&mut Ui, &K, Read<T>) + 'static,
    ) -> View<'_> {
        let v = self.scroll(|_| {}).role(Role::List);
        let (tree, parent) = (v.tree.clone(), v.id);
        let leading = tree.borrow_mut().insert(Some(parent), v.scope);
        let trailing = tree.borrow_mut().insert(Some(parent), v.scope);
        let window = Rc::new(RefCell::new(Window {
            items,
            build,
            leading,
            trailing,
            rows: HashMap::new(),
            heights: Heights::default(),
            jump: None,
            anchor: None,
            previous: None,
            changed: true,
        }));
        let watcher = window.clone();
        v.rt.watch_keys(v.scope, items, move |rt, change| {
            watcher.borrow_mut().edit(rt, &tree, change);
            tree.borrow_mut().change(parent, true)
        });
        v.modify(|n| {
            n.list = Some(Box::new(ListState {
                options: Options {
                    estimate: 28.,
                    overscan: 112.,
                    follow: false,
                },
                control: Default::default(),
                rows: window,
            }))
        })
    }
}

#[derive(Clone, Copy)]
struct Options {
    estimate: f32,
    overscan: f32,
    follow: bool,
}

mod metrics;
pub use metrics::ListMetrics;

// Both the layout pass and the public coordinate queries use the same
// height index. Only the list and its key observer keep the rows alive.
trait Rows {
    fn refresh(
        &self,
        rt: &mut Runtime,
        tree: &TreeRef,
        id: NodeId,
        opts: &mut Options,
        control: &mut ListControl,
        focused: Option<NodeId>,
    ) -> bool;
    fn heights(&self) -> Option<std::cell::Ref<'_, Heights>>;
}

impl<K: Eq + Hash + Clone + 'static, T: 'static, F: FnMut(&mut Ui, &K, Read<T>)> Rows
    for RefCell<Window<K, T, F>>
{
    fn refresh(
        &self,
        rt: &mut Runtime,
        tree: &TreeRef,
        id: NodeId,
        opts: &mut Options,
        control: &mut ListControl,
        focused: Option<NodeId>,
    ) -> bool {
        self.borrow_mut()
            .refresh(rt, tree, id, opts, control, focused)
    }
    fn heights(&self) -> Option<std::cell::Ref<'_, Heights>> {
        let window = self.try_borrow().ok()?;
        if window.changed || window.heights.rows.len() != window.heights.sums.len() {
            return None;
        }
        Some(std::cell::Ref::map(window, |w| &w.heights))
    }
}

pub(crate) struct ListState {
    options: Options,
    pub(super) control: ListControl,
    rows: Rc<dyn Rows>,
}

impl ListState {
    pub(crate) fn retained_origin(&self) -> Option<(NodeId, f64)> {
        self.control
            .retained
            .map(|r| (r.id, r.top - self.control.offset))
    }
    /// First row of the scrolling range, before padding.
    pub(crate) fn origin_and_gap(&self) -> (f64, f64) {
        (
            self.control.first_top - self.control.offset,
            self.control.gap,
        )
    }
}

impl View<'_> {
    fn list_option(self, f: impl FnOnce(&mut Options)) -> Self {
        self.modify(|n| f(&mut n.list.as_mut().expect("expected a virtual list").options))
    }

    /// Height in logical pixels to reserve for each unmeasured row.
    pub fn estimated_row_height(self, px: f32) -> Self {
        assert!(px.is_finite() && px > 0.);
        self.list_option(|o| o.estimate = px)
    }

    /// Extra logical pixels to materialize on both sides of the viewport.
    pub fn overscan(self, px: f32) -> Self {
        assert!(px.is_finite() && px >= 0.);
        self.list_option(|o| o.overscan = px)
    }

    /// Start at the end and keep it visible as rows grow or arrive. Scrolling
    /// up suspends following until the user returns to the end.
    pub fn follow_tail(self, follow: bool) -> Self {
        self.list_option(|o| o.follow = follow)
    }
}

pub(crate) fn refresh_lists(rt: &mut Runtime, tree: &TreeRef, focus_path: &[NodeId]) -> bool {
    let mut changed = false;
    let mut cursor = 0;
    loop {
        // The placement order stays fixed until the next layout. A row's
        // removal may already have dropped a nested list from the slot map.
        let (id, mut state) = {
            let mut t = tree.borrow_mut();
            loop {
                let Some(&id) = t.order.get(cursor) else {
                    return changed;
                };
                cursor += 1;
                if let Some(state) = t.nodes.get_mut(id).and_then(|n| n.list.take()) {
                    break (id, state);
                }
            }
        };
        let focused = focus_path
            .windows(2)
            .find(|pair| pair[1] == id)
            .map(|pair| pair[0]);
        // No tree borrow can span user code, including row disposal.
        changed |= state.rows.refresh(
            rt,
            tree,
            id,
            &mut state.options,
            &mut state.control,
            focused,
        );
        if let Some(n) = tree.borrow_mut().nodes.get_mut(id) {
            n.list = Some(state)
        }
    }
}

#[derive(Clone, Copy)]
enum Height {
    Unknown,
    Estimate(f32),
    Measured(f32),
}

impl Height {
    fn pixels(self, fallback: f32) -> f32 {
        match self {
            Self::Unknown => fallback,
            Self::Estimate(px) | Self::Measured(px) => px,
        }
    }
}

/// A Fenwick tree over measured and estimated heights. Height changes and
/// offset lookups are logarithmic. Middle edits rebuild sums once per batch,
/// while appending at the tail extends the tree in place.
#[derive(Default)]
struct Heights {
    rows: Vec<Height>,
    sums: Vec<f64>,
    estimate: f32,
    gap: f32,
    width: f32,
}

impl Heights {
    fn insert(&mut self, index: usize) {
        self.rows.insert(index, Height::Unknown);
        if index == self.sums.len() && self.rows.len() == index + 1 {
            let low = index & (index + 1);
            let sum = self.prefix(index) - self.prefix(low) + f64::from(self.estimate);
            self.sums.push(sum);
        } else {
            self.sums.clear();
        }
    }

    fn resize(&mut self, width: f32) {
        if width != self.width {
            self.rows.fill(Height::Unknown);
            self.width = width;
            self.sums.clear();
        }
    }

    fn prepare(&mut self, estimate: f32, gap: f32) {
        self.gap = gap;
        if estimate == self.estimate && self.sums.len() == self.rows.len() {
            return;
        }
        self.estimate = estimate;
        self.sums.clear();
        self.sums.resize(self.rows.len(), 0.);
        for (i, height) in self.rows.iter().enumerate() {
            self.sums[i] += f64::from(height.pixels(estimate));
            let parent = i | (i + 1);
            if parent < self.sums.len() {
                self.sums[parent] += self.sums[i]
            }
        }
    }

    fn set(&mut self, mut i: usize, value: Height) {
        let previous = self.rows[i].pixels(self.estimate);
        self.rows[i] = value;
        let height = value.pixels(self.estimate);
        if height == previous {
            return;
        }
        let delta = f64::from(height) - f64::from(previous);
        while i < self.sums.len() {
            self.sums[i] += delta;
            i |= i + 1;
        }
    }

    fn reset(&mut self, rows: std::ops::Range<usize>, estimate: Option<f32>) {
        let value = estimate.map_or(Height::Unknown, Height::Estimate);
        // Update short ranges in place. When a rebuild costs less than
        // the individual walks up the tree, defer it to prepare().
        if rows.len() > self.sums.len() / (self.rows.len().ilog2() as usize + 1) {
            self.rows[rows].fill(value);
            self.sums.clear();
        } else {
            for index in rows {
                self.set(index, value);
            }
        }
    }

    fn prefix(&self, mut count: usize) -> f64 {
        let mut sum = 0.;
        while count != 0 {
            sum += self.sums[count - 1];
            count &= count - 1;
        }
        sum
    }

    fn top(&self, i: usize) -> f64 {
        self.prefix(i) + i as f64 * f64::from(self.gap)
    }

    fn span(&self, start: usize, end: usize) -> f64 {
        if start == end {
            return 0.;
        }
        self.prefix(end) - self.prefix(start) + (end - start - 1) as f64 * f64::from(self.gap)
    }

    fn index(&self, y: f64) -> usize {
        let mut index = 0;
        let mut sum = 0.;
        let mut bit = self.rows.len().next_power_of_two();
        while bit != 0 {
            let next = index + bit;
            if next <= self.sums.len() {
                let candidate = sum + self.sums[next - 1];
                if candidate + next as f64 * f64::from(self.gap) <= y {
                    index = next;
                    sum = candidate;
                }
            }
            bit >>= 1;
        }
        index.min(self.rows.len().saturating_sub(1))
    }
}

struct Row<T> {
    id: NodeId,
    item: Read<T>,
    index: usize,
}

#[derive(Clone, Copy)]
struct Anchor {
    index: usize,
    offset: f64,
}

struct Position {
    scroll: f64,
    at_end: bool,
}

struct Window<K, T, F> {
    items: Keyed<K, T>,
    build: F,
    leading: NodeId,
    trailing: NodeId,
    rows: HashMap<K, Row<T>>,
    heights: Heights,
    jump: Option<Jump>,
    anchor: Option<Anchor>,
    previous: Option<Position>,
    changed: bool,
}

impl<K: Eq + Hash + Clone + 'static, T: 'static, F: FnMut(&mut Ui, &K, Read<T>)> Window<K, T, F> {
    fn shift(&mut self, map: impl Fn(usize) -> usize) {
        if let Some(a) = self.anchor.as_mut() {
            a.index = map(a.index)
        }
        for row in self.rows.values_mut() {
            row.index = map(row.index)
        }
    }

    fn edit(&mut self, rt: &mut Runtime, tree: &TreeRef, change: KeyDelta<K>) {
        self.changed = true;
        match change {
            KeyDelta::Reset(keys) => {
                // Reset also covers a missed remove plus re-insert. A matching
                // key alone is insufficient to preserve the old row's state.
                let mut next = HashMap::new();
                let mut anchor = None;
                for (index, k) in keys.iter().enumerate() {
                    if let Some(row) = self.rows.get(k)
                        && rt.peek(|rx| self.items.item(rx, k)) == Some(row.item)
                    {
                        let mut row = self.rows.remove(k).unwrap();
                        if let Some(a) = self.anchor
                            && a.index == row.index
                        {
                            anchor = Some(Anchor { index, ..a });
                        }
                        row.index = index;
                        next.insert(k.clone(), row);
                    }
                }
                for (_, row) in self.rows.drain() {
                    unmount(rt, tree, row.id, false)
                }
                self.rows = next;
                self.anchor = anchor;
                self.heights.rows = vec![Height::Unknown; keys.len()];
                self.heights.sums.clear();
            }
            KeyDelta::Insert { index, .. } => {
                self.heights.insert(index);
                self.shift(|i| if i >= index { i + 1 } else { i });
            }
            KeyDelta::Remove { index, key } => {
                self.heights.rows.remove(index);
                if index == self.heights.rows.len() {
                    self.heights.sums.pop();
                } else {
                    self.heights.sums.clear()
                }
                if let Some(row) = self.rows.remove(&key) {
                    unmount(rt, tree, row.id, false)
                }
                if let Some(a) = self.anchor.as_mut()
                    && a.index == index
                {
                    a.offset = 0.
                }
                self.shift(|i| if i > index { i - 1 } else { i });
            }
            KeyDelta::Move { from, to } => {
                let height = self.heights.rows.remove(from);
                self.heights.rows.insert(to, height);
                self.heights.sums.clear();
                self.shift(|i| {
                    if i == from {
                        to
                    } else if from < i && i <= to {
                        i - 1
                    } else if to <= i && i < from {
                        i + 1
                    } else {
                        i
                    }
                });
            }
        }
    }

    /// Return whether to jump to the end even if the reader scrolled up.
    fn apply_requests(&mut self, opts: &mut Options, control: &mut ListControl) -> bool {
        let count = self.heights.rows.len();
        let mut force_end = false;
        for req in control.requests.drain(..) {
            match req {
                ListRequest::Row(index, align) if index < count => {
                    self.jump = Some(Jump {
                        position: ListPosition { index, offset: 0. },
                        align,
                    });
                    force_end = false;
                }
                ListRequest::Position(position)
                    if position.index < count && position.offset.is_finite() =>
                {
                    self.jump = Some(Jump {
                        position,
                        align: ListAlign::Start,
                    });
                    force_end = false;
                }
                ListRequest::Follow(follow) => {
                    opts.follow = follow;
                    force_end = follow;
                    if follow {
                        self.jump = None
                    }
                }
                ListRequest::ResetHeights(range, estimate)
                    if range.start < count && !range.is_empty() =>
                {
                    self.heights
                        .reset(range.start..range.end.min(count), estimate);
                }
                _ => {}
            }
        }
        self.jump = self.jump.filter(|j| j.position.index < count);
        force_end
    }

    fn refresh(
        &mut self,
        rt: &mut Runtime,
        tree: &TreeRef,
        parent: NodeId,
        opts: &mut Options,
        control: &mut ListControl,
        focused: Option<NodeId>,
    ) -> bool {
        let count = self.heights.rows.len();
        // Invalidate mounted rows first. Keep the old prefix sums until
        // the next layout so that a simultaneous scroll uses the old sizes
        // to identify the reader's anchor. Apply estimates in request order.
        let mut remeasure = false;
        for req in &mut control.requests {
            if let ListRequest::Remeasure(range, estimate) = req {
                for row in self.rows.values().filter(|row| range.contains(&row.index)) {
                    invalidate(&mut tree.borrow_mut(), row.id);
                    remeasure = true;
                }
                *req = ListRequest::ResetHeights(range.clone(), *estimate);
            }
        }
        if remeasure {
            return true;
        }
        let t = tree.borrow();
        let node = &t.nodes[parent];
        let clipped = node.world.inverse().map_or(Rect::default(), |inverse| {
            inverse
                .bounds(node.viewport)
                .intersection(node.local_size.into())
        });
        let view = f64::from(clipped.height);
        let overscan = f64::from(opts.overscan);
        let width = node.content_size.width;
        let pad = f64::from(node.padding.y - clipped.y);
        let viewport = f64::from(node.content_size.height);
        let gap = node
            .layout
            .style
            .gap
            .height
            .resolve_or_zero(Some(node.content_size.height), |_, _| 0.)
            .max(0.);
        let current = control.offset;
        // A scroll reported by the host takes precedence over the anchor.
        // A clamp caused by the last row shrinking is not a user scroll.
        let moved = self.previous.as_ref().is_some_and(|p| current != p.scroll);
        if moved && !self.changed && count > 0 {
            let index = self.heights.index(current - pad);
            self.anchor = Some(Anchor {
                index,
                offset: current - self.heights.top(index),
            });
        }

        self.heights.resize(width);
        let force_end = self.apply_requests(opts, control);
        let keep_end = self.jump.is_none()
            && opts.follow
            && (force_end
                || if moved {
                    current >= control.max_offset
                } else {
                    self.previous.as_ref().is_none_or(|p| p.at_end)
                });
        self.heights.prepare(opts.estimate, gap);
        for row in self.rows.values() {
            self.heights.set(
                row.index,
                Height::Measured(t.nodes[row.id].local_size.height),
            );
        }
        let max = (self.heights.span(0, count) - viewport).max(0.);
        let desired = if let Some(jump) = self.jump {
            let i = jump.position.index;
            let start = self.heights.top(i);
            let end = start + self.heights.span(i, i + 1) - viewport;
            match jump.align {
                ListAlign::Start => start + f64::from(jump.position.offset),
                ListAlign::Center => (start + end) * 0.5,
                ListAlign::End => end,
                ListAlign::Nearest => current.clamp(start.min(end), start.max(end)),
            }
        } else if keep_end {
            max
        } else if let Some(a) = self.anchor
            && a.index < count
            && (!moved || !self.changed)
        {
            self.heights.top(a.index) + a.offset
        } else {
            current
        };
        let scroll = desired.clamp(0., max);
        drop(t);

        let mut start = self.heights.index(scroll - pad - overscan);
        let mut end = (self.heights.index(scroll - pad + view + overscan) + 1).min(count);
        // A large estimate can predict only one new row per layout pass.
        // Grow a short measured range geometrically while it still fails to
        // fill the viewport. Once covered, trim to the requested overscan.
        if !moved && !self.changed && !self.rows.is_empty() {
            let first = control.first;
            let length = self.rows.len() - usize::from(control.retained.is_some());
            let last = first + length;
            if self.heights.span(first, last) < view + overscan * 2. {
                if start < first && end >= first {
                    start = start.min(first.saturating_sub(length));
                }
                if end > last && start <= last {
                    end = end.max(last.saturating_add(length).min(count));
                }
            }
        }

        // Keep a focused editor alive without materializing every row
        // between it and the viewport. Layout places it at its actual top.
        let retained = focused.and_then(|id| {
            let row = self.rows.values().find(|row| row.id == id)?;
            (!(start..end).contains(&row.index)).then(|| RetainedRow {
                id,
                index: row.index,
                top: self.heights.top(row.index),
            })
        });
        let keep = |row: &Row<T>| {
            (start..end).contains(&row.index) || retained.is_some_and(|r| r.id == row.id)
        };
        let wanted = end - start + usize::from(retained.is_some());
        let mut changed = false;
        if self.changed || self.rows.len() != wanted || !self.rows.values().all(keep) {
            self.changed = false;
            self.rows.retain(|_, row| {
                if keep(row) {
                    return true;
                }
                unmount(rt, tree, row.id, false);
                changed = true;
                false
            });
            let mut order = Vec::with_capacity(wanted + 2);
            order.push(self.leading);
            if let Some(r) = retained.filter(|r| r.index < start) {
                order.push(r.id);
            }
            for index in start..end {
                let key = rt.peek(|rx| self.items.key_at(rx, index)).unwrap();
                let row = self.rows.entry(key).or_insert_with_key(|key| {
                    let item = rt.peek(|rx| self.items.item(rx, key)).unwrap();
                    let id = mount(rt, tree, parent, false, |ui| (self.build)(ui, key, item));
                    changed = true;
                    Row { id, item, index }
                });
                order.push(row.id);
            }
            if let Some(r) = retained.filter(|r| r.index >= end) {
                order.push(r.id);
            }
            order.push(self.trailing);
            changed |= reorder(tree, parent, order);
        }
        let mut t = tree.borrow_mut();
        for (id, range) in [(self.leading, 0..start), (self.trailing, end..count)] {
            let mut height = self.heights.span(range.start, range.end);
            let mut missing = range.len();
            if let Some(r) = retained.filter(|r| range.contains(&r.index)) {
                // Flex already accounts for this row and its gap.
                height -= self.heights.top(r.index + 1) - r.top;
                missing -= 1;
            }
            changed |= spacer(&mut t, id, height.max(0.) as f32, missing == 0);
        }
        // Spacers reserve space in the parent flex layout. Never recover
        // row positions from the rounded sum of a spacer and a row height.
        let first_top = self.heights.top(start);
        let first = self.heights.index(scroll - pad);
        self.anchor = (count > 0).then(|| Anchor {
            index: first,
            offset: scroll - self.heights.top(first),
        });
        self.previous = Some(Position {
            scroll,
            at_end: scroll >= max,
        });
        control.first = start;
        control.count = count;
        control.top = self.anchor.map(|a| ListPosition {
            index: a.index,
            offset: a.offset as f32,
        });
        control.following = opts.follow && scroll >= max;
        if self.jump.is_some() || force_end {
            // An explicit jump wins over automatic keyboard following,
            // even if the focused row stays mounted in the overscan.
            t.nodes[parent].scroll_source = ScrollSource::Program;
        }
        if !changed {
            self.jump = None;
        }
        let placed = current != scroll
            || control.first_top != first_top
            || control.gap != f64::from(gap)
            || control.retained != retained;
        control.retained = retained;
        control.first_top = first_top;
        control.gap = f64::from(gap);
        control.offset = scroll;
        control.max_offset = max;
        t.nodes[parent].scroll.y = scroll as f32;
        t.nodes[parent].scroll_max.y = max as f32;
        t.changed |= placed;
        changed || placed
    }
}

// A missing spacer must take up no gap either.
fn spacer(t: &mut Tree, id: NodeId, height: f32, hidden: bool) -> bool {
    let n = &mut t.nodes[id];
    if n.hidden == hidden && n.layout.style.size.height == length(height) {
        return false;
    }
    n.hidden = hidden;
    n.layout.style.size.height = length(height);
    t.change(id, true);
    true
}

fn invalidate(tree: &mut Tree, id: NodeId) {
    tree.change(id, true);
    for index in 0..tree.nodes[id].children.len() {
        invalidate(tree, tree.nodes[id].children[index])
    }
}
