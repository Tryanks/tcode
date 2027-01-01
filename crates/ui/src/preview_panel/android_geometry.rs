use fuju::{Point, Rect};

pub(super) fn physical_bounds(content_bounds: Rect, safe_origin: Point, scale: f32) -> [i32; 4] {
    let origin = content_bounds.origin + safe_origin;
    let left = (f32::from(origin.x) * scale).round() as i32;
    let top = (f32::from(origin.y) * scale).round() as i32;
    let right = (f32::from(origin.x + content_bounds.width) * scale).round() as i32;
    let bottom = (f32::from(origin.y + content_bounds.height) * scale).round() as i32;
    [left, top, (right - left).max(0), (bottom - top).max(0)]
}
