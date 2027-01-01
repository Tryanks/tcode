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
    pub fn character_at(&self, position: Point) -> Option<usize> {
        if !self.visible_at(position) {
            return None;
        }
        let point = self.transform.inverse()?.point(position);
        let lines = &self.layout.lines;
        let line = lines.get(lines.partition_point(|l| l.top + l.height <= point.y))?;
        if point.y < line.top {
            return None;
        }
        let run = line
            .runs
            .get(line.runs.partition_point(|r| r.right() <= point.x))?;
        let x = point.x - run.left;
        let pair = run.metrics.carets.windows(2).find(|pair| {
            let (a, b) = (pair[0].1, pair[1].1);
            a.min(b) <= x && x < a.max(b)
        })?;
        Some(run.range.start + pair[0].0)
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
                .map_or(Point::ZERO, |e| e.read().offset);
        Some(TextGeometry {
            layout: self.text_layout.clone(),
            transform: self.world * Affine::translate(offset.x, offset.y),
            clip: self.draw_clip,
            clips: self.clips.clone(),
        })
    }
}
impl App {
    pub fn text_geometry(&self, id: NodeId) -> Option<TextGeometry> {
        self.tree.borrow().nodes.get(id)?.text_geometry()
    }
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
