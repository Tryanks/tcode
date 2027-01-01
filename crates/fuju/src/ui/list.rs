//! Keyed children and a vertical list with measured row heights.
use super::list_control::{Jump, ListControl};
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
pub(super) fn mount(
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
    /// it. Rows leaving that range lose their local state. Keep persistent
    /// state in the model. Give the list a bounded height or use [View::grow].
    pub fn list<K: Eq + Hash + Clone + 'static, T: 'static>(
        &mut self,
        items: Keyed<K, T>,
        build: impl FnMut(&mut Ui, &K, Read<T>) + 'static,
    ) -> View<'_> {
        let v = self.scroll(|_| {}).role(Role::List);
        let (tree, parent) = (v.tree.clone(), v.id);
        let leading = tree.borrow_mut().insert(Some(parent), v.scope);
        let trailing = tree.borrow_mut().insert(Some(parent), v.scope);
        let metrics = ListMetrics::default();
        let window = Rc::new(RefCell::new(Window {
            items,
            build,
            leading,
            trailing,
            rows: HashMap::new(),
            metrics: metrics.clone(),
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
                metrics,
                refresh: Box::new(move |rt, tree, id, opts, control| {
                    window.borrow_mut().refresh(rt, tree, id, opts, control)
                }),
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

type Refresh =
    Box<dyn FnMut(&mut Runtime, &TreeRef, NodeId, &mut Options, &mut ListControl) -> bool>;

pub(crate) struct ListState {
    options: Options,
    metrics: ListMetrics,
    pub(super) control: ListControl,
    refresh: Refresh,
}

impl ListState {
    /// First mounted row in viewport coordinates, before padding.
    pub(crate) fn origin_and_gap(&self) -> (f64, f64) {
        (
            self.control.first_top - self.control.offset,
            self.control.gap,
        )
    }
}

impl View<'_> {
    pub fn list_metrics(&self) -> ListMetrics {
        self.tree.borrow().nodes[self.id]
            .list
            .as_ref()
            .expect("expected a virtual list")
            .metrics
            .clone()
    }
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

pub(crate) fn refresh_lists(rt: &mut Runtime, tree: &TreeRef) -> bool {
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
        // No tree borrow can span user code, including row disposal.
        changed |= (state.refresh)(rt, tree, id, &mut state.options, &mut state.control);
        if let Some(n) = tree.borrow_mut().nodes.get_mut(id) {
            n.list = Some(state)
        }
    }
}

/// A Fenwick tree over measured and estimated heights. Height changes and
/// offset lookups are logarithmic. Middle edits rebuild sums once per batch,
/// while appending at the tail extends the tree in place.
#[derive(Default)]
struct Heights {
    rows: Vec<Option<f32>>,
    sums: Vec<f64>,
    estimate: f32,
    gap: f32,
    width: f32,
}

#[derive(Clone, Default)]
pub struct ListMetrics(Rc<RefCell<Heights>>);

impl ListMetrics {
    fn read(&self) -> Option<std::cell::Ref<'_, Heights>> {
        let h = self.0.try_borrow().ok()?;
        (h.rows.len() == h.sums.len() && !h.rows.is_empty()).then_some(h)
    }
    pub fn offset(&self, position: ListPosition) -> Option<f64> {
        let h = self.read()?;
        (position.index < h.rows.len()).then(|| h.top(position.index) + f64::from(position.offset))
    }
    pub fn position(&self, offset: f64) -> Option<ListPosition> {
        let h = self.read()?;
        let index = h.index(offset);
        Some(ListPosition {
            index,
            offset: (offset - h.top(index)) as f32,
        })
    }
    pub fn row(&self, index: usize) -> Option<std::ops::Range<f64>> {
        let h = self.read()?;
        let height = h.rows.get(index)?.unwrap_or(h.estimate);
        let top = h.top(index);
        Some(top..top + f64::from(height))
    }
    pub fn extent(&self) -> Option<f64> {
        let h = self.read()?;
        Some(h.span(0, h.rows.len()))
    }
}

impl Heights {
    fn insert(&mut self, index: usize) {
        self.rows.insert(index, None);
        if index == self.sums.len() && self.rows.len() == index + 1 {
            let low = index & (index + 1);
            let sum = self.prefix(index) - self.prefix(low) + f64::from(self.estimate);
            self.sums.push(sum);
        } else {
            self.sums.clear();
        }
    }

    fn prepare(&mut self, estimate: f32, width: f32, gap: f32) {
        self.gap = gap;
        if width != self.width {
            self.rows.fill(None);
            self.width = width;
            self.sums.clear();
        }
        if estimate == self.estimate && self.sums.len() == self.rows.len() {
            return;
        }
        self.estimate = estimate;
        self.sums.clear();
        self.sums.resize(self.rows.len(), 0.);
        for (i, height) in self.rows.iter().enumerate() {
            self.sums[i] += f64::from(height.unwrap_or(estimate));
            let parent = i | (i + 1);
            if parent < self.sums.len() {
                self.sums[parent] += self.sums[i]
            }
        }
    }

    fn measured(&mut self, mut i: usize, height: f32) {
        let previous = self.rows[i].replace(height).unwrap_or(self.estimate);
        if height == previous {
            return;
        }
        let delta = f64::from(height) - f64::from(previous);
        while i < self.sums.len() {
            self.sums[i] += delta;
            i |= i + 1;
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
    metrics: ListMetrics,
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
        let metrics = self.metrics.clone();
        let mut heights = metrics.0.borrow_mut();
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
                heights.rows = vec![None; keys.len()];
                heights.sums.clear();
            }
            KeyDelta::Insert { index, .. } => {
                heights.insert(index);
                self.shift(|i| if i >= index { i + 1 } else { i });
            }
            KeyDelta::Remove { index, key } => {
                heights.rows.remove(index);
                if index == heights.rows.len() {
                    heights.sums.pop();
                } else {
                    heights.sums.clear()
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
                let height = heights.rows.remove(from);
                heights.rows.insert(to, height);
                heights.sums.clear();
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

    fn refresh(
        &mut self,
        rt: &mut Runtime,
        tree: &TreeRef,
        parent: NodeId,
        opts: &mut Options,
        control: &mut ListControl,
    ) -> bool {
        let mut heights = self.metrics.0.borrow_mut();
        let count = heights.rows.len();
        let mut force_end = false;
        let mut remeasure = false;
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
                ListRequest::Remeasure(range) if range.start < count && !range.is_empty() => {
                    heights.rows[range.start..range.end.min(count)].fill(None);
                    heights.sums.clear();
                    for row in self.rows.values().filter(|row| range.contains(&row.index)) {
                        invalidate(&mut tree.borrow_mut(), row.id);
                        remeasure = true;
                    }
                }
                _ => {}
            }
        }
        if remeasure {
            if force_end {
                control.requests.push(ListRequest::Follow(true))
            }
            return true;
        }
        self.jump = self.jump.filter(|j| j.position.index < count);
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
            .style
            .gap
            .height
            .resolve_or_zero(Some(node.content_size.height), |_, _| 0.)
            .max(0.);
        let current = control.offset;
        // A scroll reported by the host takes precedence over the anchor.
        // A clamp caused by the last row shrinking is not a user scroll.
        let moved = self.previous.as_ref().is_some_and(|p| current != p.scroll);
        let keep_end = self.jump.is_none()
            && opts.follow
            && (force_end
                || if moved {
                    current >= control.max_offset
                } else {
                    self.previous.as_ref().is_none_or(|p| p.at_end)
                });
        if moved && !self.changed && heights.sums.len() == count && count > 0 {
            let index = heights.index(current - pad);
            self.anchor = Some(Anchor {
                index,
                offset: current - heights.top(index),
            });
        }

        heights.prepare(opts.estimate, width, gap);
        for row in self.rows.values() {
            heights.measured(row.index, t.nodes[row.id].local_size.height);
        }
        let max = (heights.span(0, count) - viewport).max(0.);
        let desired = if let Some(jump) = self.jump {
            let i = jump.position.index;
            let start = heights.top(i);
            let end = start + heights.span(i, i + 1) - viewport;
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
            heights.top(a.index) + a.offset
        } else {
            current
        };
        let scroll = desired.clamp(0., max);
        drop(t);

        let mut start = heights.index(scroll - pad - overscan);
        let mut end = (heights.index(scroll - pad + view + overscan) + 1).min(count);
        // A large estimate can predict only one new row per layout pass.
        // Grow a short measured range geometrically while it still fails to
        // fill the viewport. Once covered, trim to the requested overscan.
        if !moved && !self.changed && !self.rows.is_empty() {
            let first = self.rows.values().map(|row| row.index).min().unwrap();
            let last = first + self.rows.len();
            if heights.span(first, last) < view + overscan * 2. {
                if start < first && end >= first {
                    start = start.min(first.saturating_sub(self.rows.len()));
                }
                if end > last && start <= last {
                    end = end.max(last.saturating_add(self.rows.len()).min(count));
                }
            }
        }

        drop(heights);
        let mut changed = false;
        if self.changed
            || self.rows.len() != end - start
            || self
                .rows
                .values()
                .any(|row| !(start..end).contains(&row.index))
        {
            self.changed = false;
            self.rows.retain(|_, row| {
                if (start..end).contains(&row.index) {
                    return true;
                }
                unmount(rt, tree, row.id, false);
                changed = true;
                false
            });
            let mut order = Vec::with_capacity(end - start + 2);
            order.push(self.leading);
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
            order.push(self.trailing);
            changed |= reorder(tree, parent, order);
        }
        let heights = self.metrics.0.borrow();
        let mut t = tree.borrow_mut();
        changed |= spacer(
            &mut t,
            self.leading,
            heights.span(0, start) as f32,
            start == 0,
        );
        changed |= spacer(
            &mut t,
            self.trailing,
            heights.span(end, count) as f32,
            end == count,
        );
        // Spacers reserve space in the parent flex layout. Never recover
        // row positions from the rounded sum of a spacer and a row height.
        let first_top = heights.top(start);
        let first = heights.index(scroll - pad);
        self.anchor = (count > 0).then(|| Anchor {
            index: first,
            offset: scroll - heights.top(first),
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
        if !changed {
            self.jump = None;
        }
        let placed =
            current != scroll || control.first_top != first_top || control.gap != f64::from(gap);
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
    if n.hidden == hidden && n.style.size.height == length(height) {
        return false;
    }
    n.hidden = hidden;
    n.style.size.height = length(height);
    t.change(id, true);
    true
}

fn invalidate(tree: &mut Tree, id: NodeId) {
    tree.change(id, true);
    for index in 0..tree.nodes[id].children.len() {
        invalidate(tree, tree.nodes[id].children[index])
    }
}
