//! Coordinates are logical pixels. Colors hold straight alpha in sRGB.
use crate::{Field, NodeId};
use std::sync::Arc;
mod color;
pub use color::{Color, ParseColorError};
mod geometry;
pub use geometry::*;
mod vector;
pub use vector::*;
#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct Point {
    pub x: f32,
    pub y: f32,
}
impl Point {
    pub const ZERO: Self = Self::new(0., 0.);
    pub const fn new(x: f32, y: f32) -> Self {
        Self { x, y }
    }
}
impl std::ops::Add for Point {
    type Output = Self;
    fn add(self, b: Self) -> Self {
        Self::new(self.x + b.x, self.y + b.y)
    }
}
impl std::ops::Mul<f32> for Point {
    type Output = Self;
    fn mul(self, scale: f32) -> Self {
        Self::new(self.x * scale, self.y * scale)
    }
}
impl std::ops::Div<f32> for Point {
    type Output = Self;
    fn div(self, scale: f32) -> Self {
        Self::new(self.x / scale, self.y / scale)
    }
}
impl std::ops::AddAssign for Point {
    fn add_assign(&mut self, delta: Self) {
        *self = *self + delta;
    }
}
impl std::ops::SubAssign for Point {
    fn sub_assign(&mut self, delta: Self) {
        *self = *self - delta;
    }
}
impl std::ops::Neg for Point {
    type Output = Self;
    fn neg(self) -> Self {
        Self::new(-self.x, -self.y)
    }
}
impl std::ops::Sub for Point {
    type Output = Self;
    fn sub(self, b: Self) -> Self {
        Self::new(self.x - b.x, self.y - b.y)
    }
}
#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct Size {
    pub width: f32,
    pub height: f32,
}
impl Size {
    pub const fn new(width: f32, height: f32) -> Self {
        Self { width, height }
    }
}
#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub struct Rect {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
}
impl Rect {
    pub const fn new(x: f32, y: f32, width: f32, height: f32) -> Self {
        Self {
            x,
            y,
            width,
            height,
        }
    }
    pub const fn at(origin: Point, size: Size) -> Self {
        Self::new(origin.x, origin.y, size.width, size.height)
    }
    /// The bounding rectangle of two points, in either order.
    pub fn from_corners(a: Point, b: Point) -> Self {
        Self::new(
            a.x.min(b.x),
            a.y.min(b.y),
            (a.x - b.x).abs(),
            (a.y - b.y).abs(),
        )
    }
    pub const fn center(self) -> Point {
        Point::new(self.x + self.width * 0.5, self.y + self.height * 0.5)
    }
    pub const fn top_right(self) -> Point {
        Point::new(self.right(), self.y)
    }
    pub const fn bottom_left(self) -> Point {
        Point::new(self.x, self.bottom())
    }
    pub const fn bottom_right(self) -> Point {
        Point::new(self.right(), self.bottom())
    }
    pub const fn origin(self) -> Point {
        Point::new(self.x, self.y)
    }
    pub const fn size(self) -> Size {
        Size::new(self.width, self.height)
    }
    pub const fn left(self) -> f32 {
        self.x
    }
    pub const fn top(self) -> f32 {
        self.y
    }
    pub const fn right(self) -> f32 {
        self.x + self.width
    }
    pub const fn bottom(self) -> f32 {
        self.y + self.height
    }
    pub fn contains(self, p: Point) -> bool {
        p.x >= self.x && p.x < self.right() && p.y >= self.y && p.y < self.bottom()
    }
    pub fn is_empty(self) -> bool {
        self.width <= 0. || self.height <= 0.
    }
    pub fn offset(self, p: Point) -> Self {
        Self::new(self.x + p.x, self.y + p.y, self.width, self.height)
    }
    /// True when the overlap has positive area. Touching edges do not count.
    pub fn intersects(self, other: Self) -> bool {
        !self.intersection(other).is_empty()
    }
    pub fn intersection(self, r: Self) -> Self {
        let x = self.x.max(r.x);
        let y = self.y.max(r.y);
        Self::new(
            x,
            y,
            (self.right().min(r.right()) - x).max(0.),
            (self.bottom().min(r.bottom()) - y).max(0.),
        )
    }
    pub fn union(self, r: Self) -> Self {
        if self.is_empty() {
            return r;
        }
        if r.is_empty() {
            return self;
        }
        let x = self.x.min(r.x);
        let y = self.y.min(r.y);
        Self::new(
            x,
            y,
            self.right().max(r.right()) - x,
            self.bottom().max(r.bottom()) - y,
        )
    }
}
impl From<Size> for Rect {
    fn from(s: Size) -> Self {
        Self::at(Point::ZERO, s)
    }
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Affine {
    pub a: f32,
    pub b: f32,
    pub c: f32,
    pub d: f32,
    pub tx: f32,
    pub ty: f32,
}
impl Default for Affine {
    fn default() -> Self {
        Self::IDENTITY
    }
}
impl Affine {
    pub const IDENTITY: Self = Self {
        a: 1.,
        b: 0.,
        c: 0.,
        d: 1.,
        tx: 0.,
        ty: 0.,
    };
    pub fn translate(tx: f32, ty: f32) -> Self {
        Self {
            tx,
            ty,
            ..Self::IDENTITY
        }
    }
    pub fn scale(x: f32, y: f32) -> Self {
        Self {
            a: x,
            d: y,
            ..Self::IDENTITY
        }
    }
    pub fn rotate(rad: f32) -> Self {
        let (s, c) = rad.sin_cos();
        Self {
            a: c,
            b: s,
            c: -s,
            d: c,
            ..Self::IDENTITY
        }
    }
    pub fn point(self, p: Point) -> Point {
        Point::new(
            self.a * p.x + self.c * p.y + self.tx,
            self.b * p.x + self.d * p.y + self.ty,
        )
    }
    pub fn bounds(self, r: Rect) -> Rect {
        let p = self.point(r.origin());
        let x = self.a * r.width;
        let y = self.b * r.width;
        let z = self.c * r.height;
        let w = self.d * r.height;
        Rect::new(
            p.x + x.min(0.) + z.min(0.),
            p.y + y.min(0.) + w.min(0.),
            x.abs() + z.abs(),
            y.abs() + w.abs(),
        )
    }
    pub fn inverse(self) -> Option<Self> {
        let det = self.a * self.d - self.b * self.c;
        if det == 0. || !det.is_finite() {
            return None;
        }
        Some(Self {
            a: self.d / det,
            b: -self.b / det,
            c: -self.c / det,
            d: self.a / det,
            tx: (self.c * self.ty - self.d * self.tx) / det,
            ty: (self.b * self.tx - self.a * self.ty) / det,
        })
    }
}
impl std::ops::Mul for Affine {
    type Output = Self;
    fn mul(self, o: Self) -> Self {
        let p = self.point(Point::new(o.tx, o.ty));
        Self {
            a: self.a * o.a + self.c * o.b,
            b: self.b * o.a + self.d * o.b,
            c: self.a * o.c + self.c * o.d,
            d: self.b * o.c + self.d * o.d,
            tx: p.x,
            ty: p.y,
        }
    }
}
/// A four-byte OpenType feature and its numeric parameter.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[repr(C)]
pub struct FontFeature {
    pub tag: [u8; 4],
    pub value: u32,
}

impl FontFeature {
    /// Select digits of equal width when the face provides them.
    pub const TABULAR_NUMBERS: Self = Self::new(*b"tnum", 1);
    pub const fn new(tag: [u8; 4], value: u32) -> Self {
        Self { tag, value }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub struct Font {
    pub family: Arc<str>,
    pub size: f32,
    pub weight: u16,
    pub italic: bool,
    /// Preferred families to try before the system fallback.
    pub fallbacks: Arc<[Arc<str>]>,
    pub features: Arc<[FontFeature]>,
}
impl Font {
    pub fn with_fallbacks(
        mut self,
        families: impl IntoIterator<Item = impl Into<Arc<str>>>,
    ) -> Self {
        self.fallbacks = families.into_iter().map(Into::into).collect();
        self
    }
    pub fn with_features(mut self, features: impl Into<Arc<[FontFeature]>>) -> Self {
        self.features = features.into();
        self
    }
}
impl Default for Font {
    fn default() -> Self {
        Self {
            family: "".into(),
            size: 14.,
            weight: 400,
            italic: false,
            fallbacks: Arc::default(),
            features: Arc::default(),
        }
    }
}
#[derive(Debug, Clone, PartialEq)]
pub struct Image {
    pub width: u32,
    pub height: u32,
    pub pixels: Arc<[u8]>,
}
impl Image {
    pub fn rgba(width: u32, height: u32, pixels: impl Into<Arc<[u8]>>) -> Result<Self, String> {
        let image = Self {
            width,
            height,
            pixels: pixels.into(),
        };
        if !image.is_valid() {
            return Err("Invalid RGBA dimensions or buffer length".into());
        }
        Ok(image)
    }
    pub fn is_valid(&self) -> bool {
        self.width > 0
            && self.height > 0
            && (self.width as usize)
                .checked_mul(self.height as usize)
                .and_then(|p| p.checked_mul(4))
                == Some(self.pixels.len())
    }
    #[cfg(feature = "svg")]
    pub fn svg(bytes: &[u8], scale: f32) -> Result<Self, String> {
        let tree =
            resvg::usvg::Tree::from_data(bytes, &Default::default()).map_err(|e| e.to_string())?;
        let (w, h) = (
            (tree.size().width() * scale).ceil() as u32,
            (tree.size().height() * scale).ceil() as u32,
        );
        if u64::from(w) * u64::from(h) > 67108864 {
            return Err("SVG too large".into());
        }
        let mut pixmap = resvg::tiny_skia::Pixmap::new(w, h).ok_or("Invalid SVG size")?;
        resvg::render(
            &tree,
            resvg::tiny_skia::Transform::from_scale(scale, scale),
            &mut pixmap.as_mut(),
        );
        let bytes: Vec<_> = pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let c = p.demultiply();
                [c.red(), c.green(), c.blue(), c.alpha()]
            })
            .collect();
        Self::rgba(w, h, bytes)
    }
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Verb {
    Move(Point),
    Line(Point),
    Quad(Point, Point),
    Cubic(Point, Point, Point),
    Close,
}
#[derive(Debug, Default, Clone, PartialEq)]
pub struct Path {
    pub verbs: Vec<Verb>,
}
#[derive(Debug, Clone, PartialEq)]
pub enum Paint {
    Vector(Arc<Vector>),
    Panel {
        rect: Rect,
        color: Color,
        corners: Corners,
        borders: Edges,
        border_color: Color,
    },
    BoxShadow {
        rect: Rect,
        corners: Corners,
        shadow: BoxShadow,
    },
    ImageRegion {
        rect: Rect,
        source: Rect,
        image: Image,
        corners: Corners,
        tint: Color,
        nearest: bool,
    },
    Quad {
        rect: Rect,
        color: Color,
        radius: f32,
        border: f32,
        border_color: Color,
    },
    Shadow {
        rect: Rect,
        radius: f32,
        blur: f32,
        color: Color,
    },
    Text {
        origin: Point,
        text: Arc<str>,
        font: Font,
        color: Color,
        width: f32,
    },
    Image {
        rect: Rect,
        image: Image,
        radius: f32,
    },
    Path {
        path: Path,
        color: Color,
        stroke: f32,
    },
}
#[derive(Debug, Clone, PartialEq)]
pub struct Draw {
    pub node: NodeId,
    pub origin: Point,
    pub transform: Affine,
    pub clip: Rect,
    /// Additional transformed or rounded clips, from outermost to innermost.
    pub clips: Arc<[ClipShape]>,
    pub opacity: f32,
    pub paint: Paint,
}

pub trait PaintTarget {
    fn begin(&mut self, clear: Color);
    fn draw(&mut self, item: &Draw);
    fn end(&mut self);
    /// A native client draws above this node's background and below its children.
    #[cfg(all(feature = "composition", not(target_os = "android")))]
    fn native_layer(&mut self, _id: NodeId) {}
    fn places_fields(&self) -> bool {
        false
    }
    /// A focused input can have an empty clip. Keep it attached so the
    /// platform can finish any ongoing composition while it is offscreen.
    fn field(&mut self, _id: NodeId, _field: &Field) {}
}

#[derive(Debug, Default)]
pub struct Scene {
    pub items: Vec<Draw>,
    pub clear: Color,
}
impl Scene {
    /// Clip a snapshot in window coordinates and translate its drawing into
    /// the local coordinates of the region. Use the region size to render it.
    pub fn crop(mut self, area: Rect) -> Self {
        let offset = Point::ZERO - area.origin();
        let shift = Affine::translate(offset.x, offset.y);
        self.items.retain_mut(|item| {
            let clip = item.clip.intersection(area);
            if clip.is_empty() {
                return false;
            }
            item.clip = clip.offset(offset);
            if offset != Point::ZERO {
                item.origin += offset;
                item.transform = shift * item.transform;
                for shape in Arc::make_mut(&mut item.clips) {
                    shape.transform = shift * shape.transform;
                }
            }
            true
        });
        self
    }
}
impl PaintTarget for Scene {
    fn begin(&mut self, clear: Color) {
        self.clear = clear;
        self.items.clear()
    }
    fn draw(&mut self, item: &Draw) {
        self.items.push(item.clone())
    }
    fn end(&mut self) {}
}

fn path_surface(
    path: &tiny_skia::Path,
    reach: f32,
    scale: f32,
) -> Option<(Rect, tiny_skia::Pixmap, tiny_skia::Transform)> {
    use tiny_skia::{Pixmap, Transform};
    if !scale.is_finite() || scale <= 0. || !reach.is_finite() {
        return None;
    }
    let a = path.bounds();
    let pad = reach + 1. / scale;
    let x = a.x() - pad;
    let y = a.y() - pad;
    let w = ((a.width() + 2. * pad) * scale).ceil() as u32;
    let h = ((a.height() + 2. * pad) * scale).ceil() as u32;
    if (w as u64) * (h as u64) > 16_777_216 {
        return None;
    }
    let pix = Pixmap::new(w, h)?;
    let tr = Transform::from_row(scale, 0., 0., scale, -x * scale, -y * scale);
    Some((Rect::new(x, y, w as f32 / scale, h as f32 / scale), pix, tr))
}

pub fn rasterize_path(path: &Path, stroke: f32, scale: f32) -> Option<(Rect, Image)> {
    use tiny_skia::{FillRule, Stroke};
    let path = path.outline()?;
    let (bounds, mut pix, tr) = path_surface(&path, stroke.max(0.) * 2., scale)?;
    let (w, h) = (pix.width(), pix.height());
    let mut brush = tiny_skia::Paint::default();
    brush.set_color_rgba8(255, 255, 255, 255);
    if stroke > 0. {
        pix.stroke_path(
            &path,
            &brush,
            &Stroke {
                width: stroke,
                ..Default::default()
            },
            tr,
            None,
        )
    } else {
        pix.fill_path(&path, &brush, FillRule::Winding, tr, None)
    }
    let mut pixels = pix.take();
    for p in pixels.as_chunks_mut::<4>().0 {
        p[..3].fill(255);
    }
    Some((bounds, Image::rgba(w, h, pixels).ok()?))
}
