//! Run custom layout alongside flex and grid, with one cache per mounted node.
use super::*;
use slotmap::{KeyData, SlotMap};
use taffy::{
    AvailableSpace as Space, CacheTree, Display, Layout, LayoutInput, LayoutOutput,
    LayoutPartialTree, NodeId as Id, ResolveOrZero, RunMode, Size as Pair, Style,
};

#[derive(Default)]
pub(crate) struct LayoutNode {
    pub(crate) style: Style,
    pub(super) children: Vec<Id>,
    pub(super) override_style: Option<Box<Style>>,
    pub(super) result: Layout,
    pub(super) cache: taffy::Cache,
    measured_parent_height: Option<f32>,
    pub(crate) visible: bool,
    // An index is valid only if the parent's current list still points back.
    // Changing layout methods can discard that list between passes.
    placement_index: usize,
    pub(crate) placed: Option<Vec<(NodeId, Option<Rect>)>>,
    grid: Option<taffy::DetailedLayoutInfo>,
}

impl LayoutNode {
    pub(crate) fn new(style: Style) -> Self {
        Self {
            style,
            ..Self::default()
        }
    }
}

impl Node {
    pub(super) fn layout_style(&self) -> &Style {
        self.layout
            .override_style
            .as_deref()
            .unwrap_or(&self.layout.style)
    }
}

pub(super) fn node(key: Id) -> NodeId {
    KeyData::from_ffi(key.into()).into()
}

fn pair(size: Size) -> Pair<f32> {
    Pair {
        width: size.width,
        height: size.height,
    }
}
fn logical(s: Pair<f32>) -> Size {
    Size::new(s.width, s.height)
}

fn available(space: Space) -> f32 {
    match space {
        Space::Definite(v) => v.max(0.),
        Space::MinContent => 0.,
        Space::MaxContent => f32::INFINITY,
    }
}

struct Engine<'a> {
    nodes: &'a mut SlotMap<NodeId, Node>,
    fonts: &'a dyn TextSystem,
}

pub(super) fn compute(tree: &mut Tree, fonts: &dyn TextSystem, size: Size) {
    let mut engine = Engine {
        nodes: &mut tree.nodes,
        fonts,
    };
    taffy::compute_root_layout(
        &mut engine,
        tree.root.to_u64().into(),
        pair(size).map(Space::Definite),
    );
}

/// A view of the mounted, visible children of a custom container. Structural
/// branches are transparent. Popups have a separate layout against the window.
pub struct LayoutChildren<'a> {
    engine: Engine<'a>,
    parent: NodeId,
    size: Size,
    inset: Point,
    final_pass: bool,
    extent: Size,
    baseline: Option<f32>,
}

impl LayoutChildren<'_> {
    fn place_inline(&mut self) {
        let count = self.engine.nodes[self.parent]
            .inline
            .as_ref()
            .unwrap()
            .boxes
            .len();
        for i in (0..count).rev() {
            let parent = &self.engine.nodes[self.parent];
            let (child, span) = &parent.inline.as_ref().unwrap().boxes[i];
            if let Some(rect) = parent.text_layout.object_rect(span.range.start) {
                self.place(*child, rect);
            }
        }
    }

    pub fn len(&self) -> usize {
        self.engine.nodes[self.parent].layout.children.len()
    }
    pub fn is_empty(&self) -> bool {
        self.len() == 0
    }
    pub fn id(&self, index: usize) -> NodeId {
        node(self.engine.nodes[self.parent].layout.children[index])
    }
    pub fn fonts(&self) -> &dyn TextSystem {
        self.engine.fonts
    }
    pub fn font(&self) -> &Font {
        &self.engine.nodes[self.parent].inherited_font
    }
    /// Only the final pass commits child rectangles. Keep any state used for
    /// painting from this pass, never from an intrinsic measurement.
    pub fn is_final(&self) -> bool {
        self.final_pass
    }
    /// First baseline in the content box, measured from the top.
    pub fn set_baseline(&mut self, y: f32) {
        assert!(y.is_finite());
        self.baseline = Some(y)
    }
    /// Measure without committing a size, position, focus or scroll offset.
    pub fn measure(&mut self, index: usize, limits: Limits) -> Size {
        self.measure_inner(index, limits, false).0
    }
    /// Return the child's first baseline when it supplies one.
    pub fn measure_with_baseline(&mut self, index: usize, limits: Limits) -> (Size, Option<f32>) {
        self.measure_inner(index, limits, true)
    }
    fn measure_inner(
        &mut self,
        index: usize,
        limits: Limits,
        baseline: bool,
    ) -> (Size, Option<f32>) {
        let child = self.id(index);
        let key = child.to_u64().into();
        let mut input = self.input(limits, RunMode::ComputeSize);
        // Custom containers can keep the same child limits as their own
        // height changes. Taffy's size-only cache compares parent width
        // alone, but percentages also need the current parent height.
        let child_layout = &mut self.engine.nodes[child].layout;
        if child_layout.measured_parent_height != input.parent_size.height {
            child_layout.measured_parent_height = input.parent_size.height;
            child_layout.cache.clear();
        }
        // A width clamped by the parent can change wrapping and thus height.
        // Taffy's size-only cache stores no baseline.
        for _ in 0..3 {
            let out = if baseline {
                self.engine.uncached(key, input, None)
            } else {
                self.engine.compute_child_layout(key, input)
            };
            let size = logical(out.size);
            let bounded = limits.constrain(size);
            if bounded == size {
                return (bounded, out.baselines.first);
            }
            if bounded.width != size.width && input.known_dimensions.width.is_none() {
                input.known_dimensions.width = Some(bounded.width);
            } else if bounded.height != size.height && input.known_dimensions.height.is_none() {
                input.known_dimensions.height = Some(bounded.height);
            } else {
                return (bounded, out.baselines.first);
            }
        }
        unreachable!()
    }
    fn input(&self, limits: Limits, run_mode: RunMode) -> LayoutInput {
        let known_dimensions = pair(limits.min).zip_map(pair(limits.max), |lo, hi| {
            assert!(
                lo.is_finite() && lo >= 0. && hi >= lo,
                "invalid child limits"
            );
            (lo == hi).then_some(lo)
        });
        LayoutInput {
            run_mode,
            known_dimensions,
            parent_size: pair(self.size).map(|v| v.is_finite().then_some(v)),
            available_space: pair(limits.max).map(|v| {
                if v.is_finite() {
                    Space::Definite(v)
                } else {
                    Space::MaxContent
                }
            }),
            ..LayoutInput::HIDDEN
        }
    }
    /// Set the border box relative to the parent's content origin. Children
    /// draw and hit-test in placement order. Unplaced children stay mounted
    /// and have no paint, hit area or accessibility entry.
    pub fn place(&mut self, index: usize, rect: Rect) {
        self.commit(index, rect, None)
    }
    /// Clip the child and its descendants in the same coordinates as rect.
    pub fn place_clipped(&mut self, index: usize, rect: Rect, clip: Rect) {
        self.commit(index, rect, Some(clip))
    }
    fn commit(&mut self, index: usize, rect: Rect, clip: Option<Rect>) {
        if !self.final_pass {
            return;
        }
        assert!(
            rect.x.is_finite() && rect.y.is_finite(),
            "invalid child origin"
        );
        let child = self.id(index);
        let placed = self.engine.nodes[self.parent]
            .layout
            .placed
            .as_ref()
            .unwrap();
        let previous = self.engine.nodes[child].layout.placement_index;
        assert!(
            !placed.get(previous).is_some_and(|&(id, _)| id == child),
            "a custom container placed a child twice"
        );
        self.engine.nodes[child].layout.placement_index = placed.len();
        let input = self.input(Limits::tight(rect.size()), RunMode::PerformLayout);
        let output = self
            .engine
            .compute_child_layout(child.to_u64().into(), input);
        let css = self.engine.nodes[child].layout_style();
        let resolve = |_, _| 0.;
        let width = input.parent_size.width;
        let layout = Layout {
            order: index as u32,
            location: taffy::Point {
                x: self.inset.x + rect.x,
                y: self.inset.y + rect.y,
            },
            size: output.size,
            scrollable_overflow_rect: output.scrollable_overflow_rect,
            padding: css.padding.resolve_or_zero(width, resolve),
            border: css.border.resolve_or_zero(width, resolve),
            margin: css.margin.resolve_or_zero(width, resolve),
            scrollbar_size: scrollbars(css),
        };
        self.engine.nodes[child].layout.result = layout;
        let placed = self.engine.nodes[self.parent]
            .layout
            .placed
            .as_mut()
            .unwrap();
        placed.push((child, clip.map(|r| r.offset(self.inset))));
        self.extent.width = self.extent.width.max(rect.right());
        self.extent.height = self.extent.height.max(rect.bottom());
    }
}

fn scrollbars(style: &Style) -> Pair<f32> {
    style
        .overflow
        .transpose()
        .map(|v| {
            if v == taffy::Overflow::Scroll {
                style.scrollbar_width
            } else {
                0.
            }
        })
        .into()
}
impl Engine<'_> {
    fn children(
        &mut self,
        parent: NodeId,
        inset: Point,
        size: Size,
        final_pass: bool,
    ) -> LayoutChildren<'_> {
        if final_pass {
            self.nodes[parent].layout.placed.as_mut().unwrap().clear();
        }
        LayoutChildren {
            engine: Engine {
                nodes: self.nodes,
                fonts: self.fonts,
            },
            parent,
            final_pass,
            inset,
            size,
            extent: Size::default(),
            baseline: None,
        }
    }

    fn measure_inline(&mut self, id: NodeId) {
        let mut children = self.children(id, Point::ZERO, Limits::UNBOUNDED.max, false);
        let mut seen = std::collections::HashSet::new();
        let mut boxes = Vec::new();
        for i in (0..children.len()).rev() {
            let child = &children.engine.nodes[children.id(i)];
            let declared = children.engine.nodes[id]
                .inline
                .as_ref()
                .and_then(|data| data.offsets.get(i).copied())
                .map(|offset| (offset, InlineAlign::Center));
            let Some((offset, align)) = child.inline.as_ref().and_then(|c| c.anchor).or(declared)
            else {
                continue;
            };
            if !seen.insert(offset) {
                continue;
            }
            let (size, baseline) = children.measure_with_baseline(i, Limits::UNBOUNDED);
            let span = TextSpan::object(
                offset,
                InlineObject {
                    size,
                    align,
                    baseline,
                },
            );
            boxes.push((i, span));
        }
        let parent = &mut self.nodes[id];
        let inline = parent.inline.as_mut().expect("expected inline children");
        if inline.boxes != boxes {
            inline.boxes = boxes;
            parent.text_width = f32::NAN;
            parent.text_revision = None;
        }
    }

    fn leaf(&mut self, key: Id, input: LayoutInput, container: bool) -> LayoutOutput {
        let id = node(key);
        let style = self.nodes[id].layout_style().clone();
        let width = input.parent_size.width;
        let padding = style.padding.resolve_or_zero(width, |_, _| 0.);
        let border = style.border.resolve_or_zero(width, |_, _| 0.);
        let edges = padding + border;
        let inset = Point::new(edges.left, edges.top);
        let reserved = edges.sum_axes() + scrollbars(&style);
        let mut baseline = None;
        let mut custom = if container {
            self.nodes[id].custom.take()
        } else {
            None
        };
        if container && custom.is_none() {
            self.measure_inline(id);
        }
        let mut output = taffy::compute_leaf_layout(
            input,
            &style,
            |_, _| 0.,
            |known, space| {
                let min = known.zip_map(reserved, |v, p| v.map_or(0., |size| (size - p).max(0.)));
                let max = space.map(available).zip_map(min, f32::max);
                let limits = Limits {
                    min: logical(min),
                    max: logical(max),
                };
                if let Some(el) = &mut custom {
                    let mut children = self.children(id, inset, limits.max, false);
                    let size = el.layout(limits, &mut children);
                    baseline = children.baseline;
                    pair(size)
                } else {
                    let n = &mut self.nodes[id];
                    let measured = n.measure(self.fonts, limits);
                    baseline = n.text_layout.lines.first().map(|l| l.baseline);
                    pair(measured)
                }
            },
        );
        // An explicitly sized leaf can skip measurement. Baseline alignment
        // still needs its actual text metrics at the resolved width.
        if self.nodes[id].text.is_some() {
            let n = &mut self.nodes[id];
            n.typeset(self.fonts, (output.size.width - reserved.width).max(0.));
            baseline = n.text_layout.lines.first().map(|l| l.baseline);
        }
        if container && input.run_mode == RunMode::PerformLayout {
            let size = logical((output.size - reserved).map(|s| s.max(0.)));
            let mut children = self.children(id, inset, size, true);
            if let Some(el) = &mut custom {
                el.layout(Limits::tight(size), &mut children);
                baseline = children.baseline;
                output.scrollable_overflow_rect.right =
                    padding.left + children.extent.width + padding.right;
                output.scrollable_overflow_rect.bottom =
                    padding.top + children.extent.height + padding.bottom;
                self.nodes[id].redraw = true;
            } else {
                children.place_inline();
            }
        }
        if custom.is_some() {
            self.nodes[id].custom = custom;
        }
        output.baselines.first = baseline.map(|v| v + inset.y);
        output
    }
    fn run(
        &mut self,
        key: Id,
        input: LayoutInput,
        block: Option<&mut taffy::BlockContext<'_>>,
    ) -> LayoutOutput {
        if input.run_mode == RunMode::PerformHiddenLayout {
            return taffy::compute_hidden_layout(self, key);
        }
        taffy::compute_cached_layout(self, key, input, |tree, key, input| {
            tree.uncached(key, input, block)
        })
    }
    fn uncached(
        &mut self,
        key: Id,
        input: LayoutInput,
        block: Option<&mut taffy::BlockContext<'_>>,
    ) -> LayoutOutput {
        let n = &self.nodes[node(key)];
        let l = &n.layout;
        let mut output = match n.layout_style().display {
            Display::None => return taffy::compute_hidden_layout(self, key),
            _ if l.placed.is_some() => self.leaf(key, input, true),
            _ if l.children.is_empty() => self.leaf(key, input, false),
            Display::Flex => taffy::compute_flexbox_layout(self, key, input),
            Display::Grid => taffy::compute_grid_layout(self, key, input),
            Display::Block => taffy::compute_block_layout(self, key, input, block),
            Display::FlowRoot => taffy::compute_block_layout(self, key, input, None),
        };
        if input.run_mode == RunMode::PerformLayout {
            taffy::compute_oof_layout(self, key, &mut output);
        }
        output
    }
}

impl taffy::TraversePartialTree for Engine<'_> {
    type ChildIter<'a>
        = std::iter::Copied<std::slice::Iter<'a, Id>>
    where
        Self: 'a;
    fn child_ids(&self, key: Id) -> Self::ChildIter<'_> {
        self.nodes[node(key)].layout.children.iter().copied()
    }
    fn child_count(&self, key: Id) -> usize {
        self.nodes[node(key)].layout.children.len()
    }
    fn get_child_id(&self, key: Id, i: usize) -> Id {
        self.nodes[node(key)].layout.children[i]
    }
}
impl LayoutPartialTree for Engine<'_> {
    type CustomIdent = String;
    type CoreContainerStyle<'a>
        = &'a Style
    where
        Self: 'a;
    fn get_core_container_style(&self, key: Id) -> &Style {
        self.nodes[node(key)].layout_style()
    }
    fn set_unrounded_layout(&mut self, key: Id, layout: &Layout) {
        self.nodes[node(key)].layout.result = *layout
    }
    fn compute_child_layout(&mut self, key: Id, input: LayoutInput) -> LayoutOutput {
        self.run(key, input, None)
    }
}
impl CacheTree for Engine<'_> {
    fn cache_get(&mut self, key: Id, input: &LayoutInput) -> Option<LayoutOutput> {
        self.nodes[node(key)].layout.cache.get(input)
    }
    fn cache_store(&mut self, key: Id, input: &LayoutInput, layout: LayoutOutput) {
        self.nodes[node(key)].layout.cache.store(input, layout)
    }
    fn cache_clear(&mut self, key: Id) {
        self.nodes[node(key)].layout.cache.clear();
    }
}
impl taffy::LayoutContainingBlock for Engine<'_> {
    type OofItemStyle<'a>
        = &'a Style
    where
        Self: 'a;
    fn get_oof_item_style(&self, key: Id) -> &Style {
        self.get_core_container_style(key)
    }
    // Draws follow the logical tree. Hoisted IDs are only needed by Taffy's
    // optional pixel-rounding walk.
    fn clear_hoisted_children(&mut self, _: Id) {}
    fn add_hoisted_children(&mut self, _: Id, _: &[Id]) {}
    fn get_detailed_layout_info(&self, key: Id) -> &taffy::DetailedLayoutInfo {
        self.nodes[node(key)]
            .layout
            .grid
            .as_ref()
            .unwrap_or(&taffy::DetailedLayoutInfo::None)
    }
}
impl taffy::LayoutFlexboxContainer for Engine<'_> {
    type FlexboxContainerStyle<'a>
        = &'a Style
    where
        Self: 'a;
    type FlexboxItemStyle<'a>
        = &'a Style
    where
        Self: 'a;
    fn get_flexbox_container_style(&self, key: Id) -> &Style {
        self.get_core_container_style(key)
    }
    fn get_flexbox_child_style(&self, key: Id) -> &Style {
        self.get_core_container_style(key)
    }
}
impl taffy::LayoutGridContainer for Engine<'_> {
    type GridContainerStyle<'a>
        = &'a Style
    where
        Self: 'a;
    type GridItemStyle<'a>
        = &'a Style
    where
        Self: 'a;
    fn get_grid_container_style(&self, key: Id) -> &Style {
        self.get_core_container_style(key)
    }
    fn get_grid_child_style(&self, key: Id) -> &Style {
        self.get_core_container_style(key)
    }
    fn set_detailed_grid_info(&mut self, key: Id, info: taffy::DetailedGridInfo) {
        self.nodes[node(key)].layout.grid = Some(taffy::DetailedLayoutInfo::Grid(Box::new(info)));
    }
}
impl taffy::LayoutBlockContainer for Engine<'_> {
    type BlockContainerStyle<'a>
        = &'a Style
    where
        Self: 'a;
    type BlockItemStyle<'a>
        = &'a Style
    where
        Self: 'a;
    fn get_block_container_style(&self, key: Id) -> &Style {
        self.get_core_container_style(key)
    }
    fn get_block_child_style(&self, key: Id) -> &Style {
        self.get_core_container_style(key)
    }
    fn compute_block_child_layout(
        &mut self,
        key: Id,
        input: LayoutInput,
        block: Option<&mut taffy::BlockContext<'_>>,
    ) -> LayoutOutput {
        self.run(key, input, block)
    }
}
