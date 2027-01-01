//! Final placement and observation of layout boxes.
use super::*;
use std::cell::RefCell;
use std::rc::Weak;

/// The most recent placement of one particular view. Reading this handle
/// never subscribes a computation or borrows the window tree. Keep one per
/// selectable fragment when tracking a selection across many views.
#[derive(Clone, Debug, Default)]
pub struct LayoutRef(Weak<RefCell<LayoutSample>>);

#[derive(Debug, Default)]
pub(crate) struct LayoutSample {
    geometry: Geometry,
    text: Option<TextGeometry>,
}

impl LayoutRef {
    /// A hidden view remains attached. An unmounted instance never revives.
    pub fn attached(&self) -> bool {
        self.0.strong_count() > 0
    }

    /// None when hidden, not placed yet or removed.
    pub fn geometry(&self) -> Option<Geometry> {
        let geometry = self.0.upgrade()?.borrow().geometry;
        geometry.arranged.then_some(geometry)
    }

    /// The placed paragraph with the same transform and clip used for drawing.
    pub fn text(&self) -> Option<TextGeometry> {
        self.0.upgrade()?.borrow().text.clone()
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
        let result = LayoutRef(Rc::downgrade(sample));
        tree.nodes[self.id].sample_layout();
        result
    }
}

impl Node {
    pub(super) fn sample_layout(&self) {
        if let Some(sample) = &self.layout_sample {
            sample.replace(LayoutSample {
                geometry: self.geometry(),
                text: self.text_geometry(),
            });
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
    pub placement_offset: Point,
    pub(super) size: Size,
    /// Origin inherited from the parent in window coordinates, including
    /// ancestor placement and scrolling, before this box's layout offset.
    pub inherited: Point,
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
                layout: Rect::new(l.location.x, l.location.y, l.size.width, l.size.height),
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

    pub fn child_geometry(&self, id: NodeId) -> Option<Vec<ChildGeometry>> {
        let tree = self.tree.borrow();
        tree.nodes.get(id)?;
        Some(tree.child_geometry(id).collect())
    }
}
