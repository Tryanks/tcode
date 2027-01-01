//! Final placement and observation of layout boxes.
use super::*;
use std::cell::RefCell;
use std::rc::Weak;

/// The most recent placement of one particular view. Reading this handle
/// never subscribes a computation or borrows the window tree. Keep one per
/// selectable fragment when tracking a selection across many views.
#[derive(Clone, Debug, Default)]
pub struct LayoutRef {
    sample: Weak<RefCell<LayoutSample>>,
    // The editor follows the field across passes. Collected fragments
    // belong to the presentation that registered them.
    pass: Option<u64>,
}

#[derive(Debug, Default)]
pub(crate) struct LayoutSample {
    pass: u64,
    geometry: Geometry,
    text: Option<TextGeometry>,
}

impl LayoutRef {
    fn read<T>(&self, f: impl FnOnce(&LayoutSample) -> T) -> Option<T> {
        let sample = self.sample.upgrade()?;
        let sample = sample.borrow();
        self.pass
            .is_none_or(|p| p == sample.pass)
            .then(|| f(&sample))
    }

    /// A hidden view remains attached. Removal or a new [Branch::node]
    /// presentation retires this reference, even when the key survives.
    pub fn attached(&self) -> bool {
        self.read(|_| ()).is_some()
    }

    /// None when hidden, not placed yet or removed.
    pub fn geometry(&self) -> Option<Geometry> {
        let geometry = self.read(|s| s.geometry)?;
        geometry.arranged.then_some(geometry)
    }

    /// The placed paragraph with the same transform and clip used for drawing.
    pub fn text(&self) -> Option<TextGeometry> {
        self.read(|s| s.text.clone())?
    }
}

impl View<'_> {
    /// Take a weak, untracked reference to placement. Use [View::geometry]
    /// instead when a change in layout should schedule an update.
    pub fn layout_ref(&self) -> LayoutRef {
        let mut tree = self.tree.borrow_mut();
        let sample = tree.nodes[self.id]
            .layout_sample
            .get_or_insert_with(Default::default);
        LayoutRef {
            sample: Rc::downgrade(sample),
            pass: Some(sample.borrow().pass),
        }
    }
}

impl Node {
    pub(crate) fn retire_layout_refs(&self) {
        if let Some(s) = &self.layout_sample {
            let mut s = s.borrow_mut();
            s.pass = s.pass.wrapping_add(1);
        }
    }
    pub(crate) fn attach_editor(&mut self, editor: Option<edit::SharedEditor>) {
        if let Some(old) = &self.editor {
            if editor.as_ref().is_some_and(|next| Rc::ptr_eq(old, next)) {
                return;
            }
            if let Some(sample) = &self.layout_sample {
                let mut old = old.borrow_mut();
                if old
                    .placement
                    .as_ref()
                    .is_some_and(|p| p.sample.ptr_eq(&Rc::downgrade(sample)))
                {
                    old.placement = None;
                }
            }
        }
        if let Some(e) = &editor {
            let sample = self.layout_sample.get_or_insert_with(Default::default);
            sample.borrow_mut().text = None;
            e.borrow_mut().placement = Some(LayoutRef {
                sample: Rc::downgrade(sample),
                pass: None,
            });
        }
        self.editor = editor;
    }
    pub(super) fn sample_layout(&self) {
        if let Some(sample) = &self.layout_sample {
            let mut sample = sample.borrow_mut();
            sample.geometry = self.geometry();
            sample.text = self.text_geometry();
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Geometry {
    /// False before the first layout and for a hidden or omitted node.
    pub arranged: bool,
    /// The local border box, before transforms.
    pub size: Size,
    /// Content box within the border box, excluding padding.
    pub content: Rect,
    /// Local border-box coordinates to window coordinates.
    pub transform: Affine,
    /// Window-space enclosure of the transformed border box.
    pub bounds: Rect,
    /// Window-space rectangular clip in effect while drawing.
    pub clip: Rect,
    /// Intersection of the enclosure and the clip. For precise pointer
    /// targeting, use [App::hit_test] to include rounded and rotated clips.
    pub visible: Rect,
    pub scroll: Point,
    pub max_scroll: Point,
}

impl Geometry {
    /// Map a point in the window into the view, even outside its clip.
    pub fn local(self, point: Point) -> Option<Point> {
        self.arranged
            .then_some(self.transform.inverse()?.point(point))
    }

    /// Map an unscrolled content position into the window.
    pub fn content_to_window(self, point: Point) -> Point {
        self.transform
            .point(self.content.origin() + point - self.scroll)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ChildGeometry {
    pub id: NodeId,
    /// Border box relative to the parent's border box, before transforms
    /// and scrolling. This stays stable as the viewport moves.
    pub layout: Rect,
    pub geometry: Geometry,
}

/// A final adjustment after measurement. Transforms affect the whole
/// subtree, including drawing, input, text geometry and native surfaces.
pub struct Arrangement {
    pub(super) size: Size,
    /// Origin inherited from the parent in window coordinates, including
    /// ancestor placement and scrolling, before this box's layout offset.
    pub inherited: Point,
    /// Cumulative translations from ancestor [View::place] adjustments,
    /// in window coordinates. Subtract this from the current origin to
    /// locate a landing slot while its ancestors animate. Layout offsets,
    /// scrolling and ordinary transforms are not adjustments.
    pub placement_offset: Point,
    /// Maps the local border box into the window.
    pub transform: Affine,
    /// Rectangular clip in window coordinates. An adjustment can narrow
    /// this clip but cannot expand it beyond an ancestor's clip.
    pub clip: Rect,
}

impl Arrangement {
    pub fn size(&self) -> Size {
        self.size
    }

    pub fn bounds(&self) -> Rect {
        self.transform.bounds(self.size.into())
    }

    /// Move the box by a distance measured in window coordinates.
    pub fn translate(&mut self, delta: Point) {
        self.transform.tx += delta.x;
        self.transform.ty += delta.y;
    }
}

impl View<'_> {
    /// Observe one view after placement. Avoid feeding its geometry back
    /// into its own measurement.
    pub fn geometry(&mut self) -> Read<Geometry> {
        self.tree.borrow_mut().nodes[self.id]
            .geometry
            .get_or_insert_with(|| self.rt.state(self.scope, Geometry::default()))
            .read()
    }

    /// Observe direct layout children, in declaration order. Structural
    /// branches are transparent. Popups and unplaced boxes are excluded.
    pub fn child_geometry(&mut self) -> Read<Rc<[ChildGeometry]>> {
        self.tree.borrow_mut().nodes[self.id]
            .child_geometry
            .get_or_insert_with(|| self.rt.state(self.scope, Rc::default()))
            .read()
    }

    /// Adjust the final transform or clip without changing measurement.
    /// The closure may run several times before a frame is drawn.
    pub fn place(self, adjust: impl Fn(&mut Arrangement) + 'static) -> Self {
        {
            let n = &mut self.tree.borrow_mut().nodes[self.id];
            n.adjust = Some(match n.adjust.take() {
                None => Box::new(adjust),
                Some(previous) => Box::new(move |a| {
                    previous(a);
                    let clip = a.clip;
                    adjust(a);
                    a.clip = a.clip.intersection(clip);
                }),
            });
        }
        self
    }

    /// Bind an input used only for placement. Changing this input moves
    /// the existing draws without remeasuring the node.
    pub fn place_with<T: 'static>(
        self,
        input: impl Input<T>,
        adjust: impl Fn(&mut Arrangement, &T) + 'static,
    ) -> Self {
        let current = Rc::new(std::cell::RefCell::new(None));
        let saved = current.clone();
        let tree = self.tree.clone();
        self.rt.bind(self.scope, input, move |v| {
            *saved.borrow_mut() = Some(v);
            tree.borrow_mut().changed = true;
        });
        self.place(move |a| {
            if let Some(v) = current.borrow().as_ref() {
                adjust(a, v);
            }
        })
    }
}

impl Node {
    pub(super) fn geometry(&self) -> Geometry {
        if !self.layout.visible {
            return Geometry::default();
        }
        Geometry {
            arranged: true,
            size: self.local_size,
            content: Rect::from(self.content_size).offset(self.padding),
            transform: self.world,
            bounds: self.bounds,
            clip: self.draw_clip,
            visible: self.viewport,
            scroll: self.scroll,
            max_scroll: self.scroll_max,
        }
    }
}

impl Tree {
    fn child_geometry(&self, parent: NodeId) -> impl Iterator<Item = ChildGeometry> {
        let parent = &self.nodes[parent];
        parent.layout.children.iter().filter_map(|key| {
            let id = engine::node(*key);
            let node = self.nodes.get(id)?;
            if !parent.layout.visible || !node.layout.visible || node.overlay.is_some() {
                return None;
            }
            let l = node.layout.result;
            Some(ChildGeometry {
                id,
                layout: Rect::new(
                    l.location.x + parent.content_shift_x(),
                    l.location.y,
                    l.size.width,
                    l.size.height,
                ),
                geometry: node.geometry(),
            })
        })
    }

    pub(super) fn publish_children(
        &self,
        rt: &mut Runtime,
        id: NodeId,
        state: State<Rc<[ChildGeometry]>>,
    ) -> bool {
        if rt.peek(|rx| state.with(rx, |old| old.iter().copied().eq(self.child_geometry(id)))) {
            return false;
        }
        let next = self.child_geometry(id).collect();
        rt.run(self.nodes[id].scope, |cx| state.set(cx, next))
    }
}

impl App {
    /// Return the latest completed placement of a mounted node.
    pub fn geometry(&self, id: NodeId) -> Option<Geometry> {
        self.tree.borrow().nodes.get(id).map(Node::geometry)
    }

    /// Collect direct child placements from the most recent layout. A missing parent returns
    /// `None`.
    pub fn child_geometry(&self, id: NodeId) -> Option<Vec<ChildGeometry>> {
        let tree = self.tree.borrow();
        tree.nodes.get(id)?;
        Some(tree.child_geometry(id).collect())
    }
}

// The samples outlive a refreshed handler on a keyed view. Merely
// replacing the callback must not create a layout -> publish -> layout loop.
type Placed = Box<dyn FnMut(&mut Cx, Geometry)>;
type ChildrenPlaced = Box<dyn FnMut(&mut Cx, &[Rect])>;

#[derive(Default)]
pub(crate) struct Observations {
    placed: RefCell<Option<Placed>>,
    children: RefCell<Option<ChildrenPlaced>>,
    last: std::cell::Cell<Option<Geometry>>,
    boxes: RefCell<Option<Vec<Rect>>>,
}

impl Observations {
    pub(crate) fn reset(&mut self) {
        *self.placed.get_mut() = None;
        *self.children.get_mut() = None;
    }

    pub(super) fn publish(&self, tree: &Tree, id: NodeId, cx: &mut Cx) -> bool {
        let mut changed = false;
        if let Some(f) = self.children.borrow_mut().as_mut() {
            let current = || tree.child_geometry(id).map(|child| child.geometry.bounds);
            let mut previous = self.boxes.borrow_mut();
            if previous
                .as_ref()
                .is_none_or(|old| !old.iter().copied().eq(current()))
            {
                let boxes = previous.get_or_insert_default();
                boxes.clear();
                boxes.extend(current());
                f(cx, boxes);
                changed = true;
            }
        } else {
            self.boxes.borrow_mut().take();
        }
        if let Some(f) = self.placed.borrow_mut().as_mut() {
            let geometry = tree.nodes[id].geometry();
            if self.last.replace(Some(geometry)) != Some(geometry) {
                f(cx, geometry);
                changed = true;
            }
        } else {
            self.last.set(None);
        }
        changed
    }
}

impl View<'_> {
    fn observe(&mut self, set: impl FnOnce(&mut Observations)) {
        let mut tree = self.tree.borrow_mut();
        set(tree.nodes[self.id].observations.get_or_insert_default());
        tree.changed = true;
    }

    /// Receive completed placements and changes, including scrolling.
    /// Geometry and list bindings have run for this placement. Callbacks
    /// visit parents before descendants and siblings in declaration order.
    /// Replaces the previous handler. A refresh with unchanged geometry
    /// does not trigger another call.
    pub fn observe_geometry(&mut self, f: impl FnMut(&mut Cx, Geometry) + 'static) {
        self.observe(|o| *o.placed.get_mut() = Some(Box::new(f)));
    }

    /// Receive window-space border boxes for placed children in declaration
    /// order, after scrolling and transforms. The slice is valid for the call.
    pub fn observe_children(&mut self, f: impl FnMut(&mut Cx, &[Rect]) + 'static) {
        self.observe(|o| *o.children.get_mut() = Some(Box::new(f)));
    }
}
