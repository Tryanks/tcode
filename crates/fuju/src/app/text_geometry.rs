use super::*;
use std::rc::Rc;

#[derive(Clone, Debug)]
pub struct TextGeometry {
    pub layout: Rc<TextLayout>,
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
    pub fn visible_at(&self, p: Point) -> bool {
        self.clip.contains(p) && self.clips.iter().all(|c| c.contains(p))
    }
    pub fn hit(&self, position: Point) -> Option<TextHit> {
        Some(
            self.layout
                .hit_caret(self.transform.inverse()?.point(position)),
        )
    }
    pub fn character_at(&self, point: Point) -> Option<usize> {
        if !self.visible_at(point) {
            return None;
        }
        self.layout
            .character_at(self.transform.inverse()?.point(point))
    }
    pub fn object_rect(&self, offset: usize) -> Option<Rect> {
        Some(self.transform.bounds(self.layout.object_rect(offset)?))
    }
    pub fn caret(&self, hit: TextHit) -> Rect {
        self.transform.bounds(self.layout.caret_rect(hit))
    }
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
    pub fn text_geometry(&self, id: NodeId) -> Option<TextGeometry> {
        self.tree.borrow().nodes.get(id)?.text_geometry()
    }
    pub fn text_system(&self) -> &dyn TextSystem {
        self.fonts.as_ref()
    }
}
impl View<'_> {
    pub fn text_geometry(&mut self) -> Read<Option<TextGeometry>> {
        self.tree.borrow_mut().nodes[self.id]
            .text_geometry
            .get_or_insert_with(|| self.rt.state(self.scope, None))
            .read()
    }
}
