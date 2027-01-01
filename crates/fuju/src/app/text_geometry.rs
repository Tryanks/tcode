//! Share the result of a completed text layout with the application.
use super::*;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct TextGeometry {
    pub layout: Rc<TextLayout>,
    /// Maps paragraph coordinates to the window, including field scrolling.
    pub transform: Affine,
    pub clip: Rect,
    pub clips: std::sync::Arc<[ClipShape]>,
}

impl PartialEq for TextGeometry {
    fn eq(&self, other: &Self) -> bool {
        Rc::ptr_eq(&self.layout, &other.layout)
            && self.transform == other.transform
            && self.clip == other.clip
            && self.clips == other.clips
    }
}
impl TextGeometry {
    /// Tests both the rectangular viewport and any transformed clip shapes.
    pub fn visible_at(&self, p: Point) -> bool {
        self.clip.contains(p) && self.clips.iter().all(|c| c.contains(p))
    }
    /// Finds the nearest caret even during a drag outside the viewport.
    pub fn hit(&self, position: Point) -> Option<TextHit> {
        Some(
            self.layout
                .hit_caret(self.transform.inverse()?.point(position)),
        )
    }
    /// The UTF-8 start of the grapheme under a window-space point.
    /// A point outside the clip or beyond the last glyph misses.
    pub fn character_at(&self, point: Point) -> Option<usize> {
        if !self.visible_at(point) {
            return None;
        }
        self.layout
            .character_at(self.transform.inverse()?.point(point))
    }
    /// Box of a placed inline object in window coordinates, before clipping.
    pub fn object_rect(&self, offset: usize) -> Option<Rect> {
        Some(self.transform.bounds(self.layout.object_rect(offset)?))
    }
    pub fn caret(&self, hit: TextHit) -> Rect {
        self.transform.bounds(self.layout.caret_rect(hit))
    }
    /// Window-space rectangles before clipping. For paint or hit testing
    /// in a viewport, intersect with the clip.
    pub fn selection(&self, range: Range<usize>) -> impl Iterator<Item = Rect> + '_ {
        self.layout
            .selection(range)
            .map(|rect| self.transform.bounds(rect))
    }
}
impl Node {
    pub(super) fn text_geometry(&self) -> Option<TextGeometry> {
        if !self.layout.visible || self.text.is_none() {
            return None;
        }
        let offset = self.padding
            - self
                .editor
                .as_ref()
                .map_or(Point::ZERO, |e| e.borrow().offset);
        Some(TextGeometry {
            layout: self.text_layout.clone(),
            transform: self.world * Affine::translate(offset.x, offset.y),
            clip: self.draw_clip,
            clips: self.clips.clone(),
        })
    }
}
impl App {
    /// Get a snapshot of the last arranged paragraph and its transform and clipping in window
    /// coordinates.
    pub fn text_geometry(&self, id: NodeId) -> Option<TextGeometry> {
        self.tree.borrow().nodes.get(id)?.text_geometry()
    }
    /// Borrow the current text measurer and shaper for this window.
    pub fn text_system(&self) -> &dyn TextSystem {
        self.fonts.as_ref()
    }
}
impl View<'_> {
    /// Observe line and range geometry after layout, for example to anchor
    /// selection handles or preserve a document position across reflow.
    pub fn text_geometry(&mut self) -> Read<Option<TextGeometry>> {
        self.tree.borrow_mut().nodes[self.id]
            .text_geometry
            .get_or_insert_with(|| self.rt.state(self.scope, None))
            .read()
    }
}
