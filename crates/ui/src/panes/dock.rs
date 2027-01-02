use super::{
    Axis, DropTarget, EvenSplit, HandleHeld, Placement, ThreadPanel, drop_placeholder, glide,
    render_slot,
};
use crate::{
    session::ModelId,
    ui_prelude::*,
    widgets::split::{GRIP, MIN_PANE, grip},
};
use fuju::{Element, LayoutChildren, Limits, Point, Rect, Size};
use std::{cell::Cell, collections::HashMap, rc::Rc};

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct PanelId(u64);

impl From<ModelId> for PanelId {
    fn from(value: ModelId) -> Self {
        Self(value.as_u64())
    }
}

impl PanelId {
    pub(crate) fn planned(index: usize) -> Self {
        Self(u64::MAX - index as u64)
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub(crate) struct NodeId(u64);

#[derive(Clone)]
pub(crate) struct PaneTree {
    next: u64,
    root: PaneNode,
}

#[derive(Clone)]
pub(crate) struct PaneNode {
    id: NodeId,
    content: Content,
}

#[derive(Clone)]
enum Content {
    Panel(PanelId),
    Split {
        axis: Axis,
        children: Vec<PaneNode>,
        sizes: Vec<Option<f32>>,
    },
}

pub(crate) enum PaneRef<'a> {
    Panel(PanelId),
    Split {
        axis: Axis,
        children: &'a [PaneNode],
        sizes: &'a [Option<f32>],
    },
}

impl PaneNode {
    fn single(id: NodeId, panel: PanelId) -> Self {
        Self {
            id,
            content: Content::Panel(panel),
        }
    }

    pub(crate) fn id(&self) -> NodeId {
        self.id
    }

    pub(crate) fn kind(&self) -> PaneRef<'_> {
        match &self.content {
            Content::Panel(id) => PaneRef::Panel(*id),
            Content::Split {
                axis,
                children,
                sizes,
            } => PaneRef::Split {
                axis: *axis,
                children,
                sizes,
            },
        }
    }

    pub(crate) fn walk(&self, f: &mut impl FnMut(&Self)) {
        f(self);
        if let Content::Split { children, .. } = &self.content {
            for child in children {
                child.walk(f);
            }
        }
    }

    fn find_mut(&mut self, id: NodeId) -> Option<&mut Self> {
        if self.id == id {
            return Some(self);
        }
        if let Content::Split { children, .. } = &mut self.content {
            children.iter_mut().find_map(|child| child.find_mut(id))
        } else {
            None
        }
    }

    fn remove(&mut self, panel: PanelId) -> bool {
        let Content::Split {
            children, sizes, ..
        } = &mut self.content
        else {
            return false;
        };
        if let Some(ix) = children
            .iter()
            .position(|c| matches!(c.content,Content::Panel(id) if id==panel))
        {
            children.remove(ix);
            sizes.remove(ix);
            if children.len() == 1 {
                *self = children.pop().unwrap();
            }
            return true;
        }
        children.iter_mut().any(|child| child.remove(panel))
    }

    fn insert(
        &mut self,
        target: NodeId,
        axis: Axis,
        before: bool,
        panel: PanelId,
        next: &mut u64,
    ) -> bool {
        if self.id == target {
            let added = Self::single(NodeId(*next), panel);
            *next += 1;
            let parent = Self {
                id: NodeId(*next),
                content: Content::Split {
                    axis,
                    children: vec![],
                    sizes: vec![None, None],
                },
            };
            *next += 1;
            let old = std::mem::replace(self, parent);
            let Content::Split { children, .. } = &mut self.content else {
                unreachable!()
            };
            children.extend(if before { [added, old] } else { [old, added] });
            return true;
        }
        let Content::Split {
            axis: parent,
            children,
            sizes,
        } = &mut self.content
        else {
            return false;
        };
        if *parent == axis
            && let Some(ix) = children.iter().position(|c| c.id == target)
        {
            let index = ix + usize::from(!before);
            let share = sizes
                .iter()
                .copied()
                .collect::<Option<Vec<_>>>()
                .map(|values| values.iter().sum::<f32>() / values.len() as f32);
            sizes.insert(index, share);
            children.insert(index, Self::single(NodeId(*next), panel));
            *next += 1;
            return true;
        }
        children
            .iter_mut()
            .any(|child| child.insert(target, axis, before, panel, next))
    }

    pub(super) fn collect_rects(&self, area: Rect, rects: &mut Vec<(PanelId, Rect)>) {
        let mut out = Regions::default();
        self.regions(area, &mut out);
        rects.extend(out.panels);
    }

    fn regions(&self, area: Rect, out: &mut Regions) {
        match self.kind() {
            PaneRef::Panel(panel) => out.panels.push((panel, area)),
            PaneRef::Split {
                axis,
                children,
                sizes,
            } => {
                let extent = area.size().along(axis);
                let shares = glide::tree_shares(sizes, extent);
                let lengths: Vec<_> = shares.iter().map(|f| extent * f).collect();
                let mut offset = 0.;
                for (index, (child, &length)) in children.iter().zip(&lengths).enumerate() {
                    let region = |start, span| match axis {
                        Axis::Horizontal => Rect::new(area.x + start, area.y, span, area.height),
                        Axis::Vertical => Rect::new(area.x, area.y + start, area.width, span),
                    };
                    child.regions(region(offset, length), out);
                    offset += length;
                    if index + 1 < children.len() {
                        out.grips.push(Divider {
                            node: self.id,
                            index,
                            axis,
                            rect: region(offset - GRIP / 2., GRIP),
                        });
                    }
                }
                out.extents.insert(self.id, lengths);
            }
        }
    }

    fn remap(&mut self, panels: &HashMap<PanelId, Model<ThreadPanel>>) {
        match &mut self.content {
            Content::Panel(id) => *id = panels[id].id().into(),
            Content::Split { children, .. } => {
                for child in children {
                    child.remap(panels);
                }
            }
        }
    }
}

impl PaneTree {
    fn new(first: PanelId) -> Self {
        Self {
            next: 1,
            root: PaneNode::single(NodeId(0), first),
        }
    }
    pub(crate) fn root(&self) -> &PaneNode {
        &self.root
    }

    pub(crate) fn panels(&self) -> impl Iterator<Item = PanelId> + use<> {
        let mut ids = Vec::new();
        self.root.walk(&mut |node| {
            if let PaneRef::Panel(id) = node.kind() {
                ids.push(id)
            }
        });
        ids.into_iter()
    }

    pub(crate) fn find_panel_node(&self, panel: PanelId) -> Option<NodeId> {
        let mut found = None;
        self.root.walk(&mut |node| {
            if matches!(node.content,Content::Panel(id) if panel==id) {
                found = Some(node.id)
            }
        });
        found
    }

    pub(crate) fn remove_panel(&mut self, panel: PanelId) -> bool {
        self.root.remove(panel)
    }

    pub(crate) fn split(&mut self, target: NodeId, panel: PanelId, placement: Placement) -> bool {
        if self.find_panel_node(panel).is_some() {
            return false;
        }
        let axis = match placement {
            Placement::Left | Placement::Right => Axis::Horizontal,
            _ => Axis::Vertical,
        };
        let before = matches!(placement, Placement::Left | Placement::Top);
        self.root
            .insert(target, axis, before, panel, &mut self.next)
    }

    fn regions(&self, size: Size) -> Regions {
        let mut regions = Regions::default();
        self.root.regions(size.into(), &mut regions);
        regions
    }
}

pub(crate) trait Along: Sized {
    fn along(self, axis: Axis) -> f32;
    fn apply_along(self, axis: Axis, f: impl FnOnce(f32) -> f32) -> Self;
}

impl Along for Size {
    fn along(self, axis: Axis) -> f32 {
        match axis {
            Axis::Horizontal => self.width,
            Axis::Vertical => self.height,
        }
    }
    fn apply_along(mut self, axis: Axis, f: impl FnOnce(f32) -> f32) -> Self {
        match axis {
            Axis::Horizontal => self.width = f(self.width),
            Axis::Vertical => self.height = f(self.height),
        }
        self
    }
}

#[derive(Default)]
struct Regions {
    panels: Vec<(PanelId, Rect)>,
    grips: Vec<Divider>,
    extents: HashMap<NodeId, Vec<f32>>,
}

struct Divider {
    node: NodeId,
    index: usize,
    axis: Axis,
    rect: Rect,
}

pub(crate) struct ThreadPanes {
    tree: PaneTree,
    panels: HashMap<PanelId, Model<ThreadPanel>>,
    area: Rc<Cell<Rect>>,
    drop_target: DropTarget,
    held: HandleHeld,
    even: EvenSplit,
}

impl ThreadPanes {
    pub(crate) fn new(
        first: Model<ThreadPanel>,
        drop_target: DropTarget,
        held: HandleHeld,
        even: EvenSplit,
    ) -> Self {
        let id = PanelId::from(first.id());
        Self {
            tree: PaneTree::new(id),
            panels: HashMap::from([(id, first)]),
            area: Rc::default(),
            drop_target,
            held,
            even,
        }
    }
    pub(crate) fn bounds(&self) -> Rect {
        self.area.get()
    }
    pub(crate) fn tree(&self) -> &PaneTree {
        &self.tree
    }
    pub(crate) fn panel(&self, id: PanelId) -> Option<&Model<ThreadPanel>> {
        self.panels.get(&id)
    }
    pub(crate) fn panels(&self) -> Vec<Model<ThreadPanel>> {
        self.tree
            .panels()
            .map(|id| self.panels[&id].clone())
            .collect()
    }

    pub(crate) fn add(
        &mut self,
        from: NodeId,
        placement: Placement,
        pane: Model<ThreadPanel>,
        cx: &mut ModelCx<Self>,
    ) {
        let id = pane.id().into();
        if self.tree.split(from, id, placement) {
            self.panels.insert(id, pane);
            cx.changed();
        }
    }

    pub(crate) fn remove(&mut self, pane: Model<ThreadPanel>, cx: &mut ModelCx<Self>) {
        let id = pane.id().into();
        if self.tree.remove_panel(id) {
            self.panels.remove(&id);
            cx.changed();
        }
    }

    pub(crate) fn replace(
        &mut self,
        mut tree: PaneTree,
        panels: &HashMap<PanelId, Model<ThreadPanel>>,
        cx: &mut ModelCx<Self>,
    ) {
        tree.root.remap(panels);
        self.tree = tree;
        self.panels = panels
            .values()
            .map(|p| (p.id().into(), p.clone()))
            .collect();
        cx.changed();
    }

    pub(crate) fn set_split_sizes(
        &mut self,
        node: NodeId,
        lengths: Vec<f32>,
        cx: &mut ModelCx<Self>,
    ) {
        let Some(PaneNode {
            content: Content::Split { sizes, .. },
            ..
        }) = self.tree.root.find_mut(node)
        else {
            return;
        };
        if sizes.len() != lengths.len() {
            return;
        }
        let next: Vec<_> = lengths.into_iter().map(|v| Some(v.max(0.))).collect();
        if *sizes != next {
            *sizes = next;
            cx.changed();
        }
    }

    fn adjust(&mut self, node: NodeId, index: usize, delta: f32, cx: &mut ModelCx<Self>) {
        let Some(mut lengths) = self
            .tree
            .regions(self.bounds().size())
            .extents
            .remove(&node)
        else {
            return;
        };
        if index + 1 >= lengths.len() {
            return;
        }
        let sum = lengths[index] + lengths[index + 1];
        let floor = MIN_PANE.min(sum / 2.);
        lengths[index] = (lengths[index] + delta).clamp(floor, sum - floor);
        lengths[index + 1] = sum - lengths[index];
        self.set_split_sizes(node, lengths, cx);
    }
}

impl Component for ThreadPanes {
    fn view(&mut self, window: &mut Surface, cx: &mut ModelCx<Self>) -> impl IntoWidget {
        let owner = cx.owner_id();
        let area = self.area.clone();
        let mut group = block()
            .id("thread-panes")
            .fill()
            .layout_children(FloorPlan(self.tree.clone()))
            .on_layout(move |bounds, _, cx| {
                if area.replace(bounds) != bounds {
                    cx.invalidate(owner);
                }
            });
        let slots = self.tree.regions(self.bounds().size());
        for (id, _) in slots.panels {
            let pane = self.panels[&id].clone();
            group = group.child(render_slot(pane, window, cx));
        }
        for Divider {
            node, index, axis, ..
        } in slots.grips
        {
            let even = self.even.clone();
            let held = self.held.clone();
            let panes = cx.weak();
            let key = ViewKey::from((("pane-divider", node.0), index));
            group = group.child(grip(
                key,
                axis,
                move |at, w, cx| even(axis, at, w, cx),
                move |delta, w, cx| {
                    held.set(Some((axis, w.mouse_position())));
                    let _ = panes.update(cx, |panes, cx| panes.adjust(node, index, delta, cx));
                },
            ));
        }
        let target = self.drop_target.clone();
        block()
            .fill()
            .on_input(false, move |event, _, _, cx| {
                if let fuju::Event::Drag { data, .. } = event
                    && data.get::<crate::store::ThreadKey>().is_some()
                {
                    cx.invalidate(owner);
                }
            })
            .child(group)
            .child(Widget::build(move |w, cx| {
                drop_placeholder(target(w, cx), w, cx)
            }))
    }
}

struct FloorPlan(PaneTree);

impl Element for FloorPlan {
    fn layout(&mut self, limits: Limits, children: &mut LayoutChildren) -> Size {
        let size = limits.min;
        if children.is_final() {
            let regions = self.0.regions(size);
            let count = regions.panels.len();
            for (i, (_, rect)) in regions.panels.into_iter().enumerate() {
                children.place_clipped(i, rect, rect);
            }
            for (i, divider) in regions.grips.into_iter().enumerate() {
                children.place(count + i, divider.rect);
            }
        }
        size
    }
}

pub(crate) fn landing(bounds: Rect, at: Point) -> (Option<Placement>, Rect) {
    let x = (at.x - bounds.x) / bounds.width.max(1.);
    let y = (at.y - bounds.y) / bounds.height.max(1.);
    let (mut half_w, mut half_h) = (bounds, bounds);
    half_w.width /= 2.;
    half_h.height /= 2.;
    [
        (x, Placement::Left, half_w),
        (
            1. - x,
            Placement::Right,
            half_w.offset(Point::new(half_w.width, 0.)),
        ),
        (y, Placement::Top, half_h),
        (
            1. - y,
            Placement::Bottom,
            half_h.offset(Point::new(0., half_h.height)),
        ),
    ]
    .into_iter()
    .filter(|(distance, ..)| *distance < 0.25)
    .min_by(|a, b| a.0.total_cmp(&b.0))
    .map_or((None, bounds), |(_, side, region)| (Some(side), region))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn nested_splits_preserve_the_untouched_branch_when_a_sibling_closes() {
        let mut tree = PaneTree::new(PanelId(1));
        let left = tree.root.id;
        assert!(tree.split(left, PanelId(2), Placement::Right));
        let right = tree.find_panel_node(PanelId(2)).unwrap();
        assert!(tree.split(left, PanelId(3), Placement::Bottom));
        assert!(tree.split(right, PanelId(4), Placement::Bottom));
        let size = Size::new(1200., 700.);
        let grid = tree.regions(size);
        assert_eq!(
            grid.panels[3],
            (PanelId(4), Rect::new(600., 350., 600., 350.))
        );
        assert_eq!(grid.grips.len(), 3);
        assert!(tree.remove_panel(PanelId(1)));
        let next = tree.regions(size);
        assert_eq!(next.panels[0], (PanelId(3), Rect::new(0., 0., 600., 700.)));
        assert_eq!(next.panels[1..], grid.panels[2..]);
        assert_eq!(tree.find_panel_node(PanelId(2)), Some(right));
        assert_eq!(next.grips.len(), 2);
        assert!(!tree.split(left, PanelId(1), Placement::Right));
    }
}
