use super::*;

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Corners {
    pub top_left: f32,
    pub top_right: f32,
    pub bottom_right: f32,
    pub bottom_left: f32,
}
impl Corners {
    pub const ZERO: Self = Self::all(0.);
    pub const fn new(top_left: f32, top_right: f32, bottom_right: f32, bottom_left: f32) -> Self {
        Self {
            top_left,
            top_right,
            bottom_right,
            bottom_left,
        }
    }
    pub const fn all(radius: f32) -> Self {
        Self::new(radius, radius, radius, radius)
    }
    pub(crate) fn values(self) -> [f32; 4] {
        [
            self.top_left,
            self.top_right,
            self.bottom_right,
            self.bottom_left,
        ]
    }
    pub(crate) fn uniform(self) -> bool {
        self.values() == [self.top_left; 4]
    }
    pub fn fit(self, bounds: Rect) -> Self {
        let half = (bounds.width.min(bounds.height) / 2.).max(0.);
        let [a, b, c, d] = self.values().map(|r| r.max(0.).min(half));
        Self::new(a, b, c, d)
    }
    pub fn contains(self, bounds: Rect, p: Point) -> bool {
        if !bounds.contains(p) {
            return false;
        }
        let r = self.fit(bounds);
        let x = p.x - bounds.x;
        let y = p.y - bounds.y;
        let left = x < bounds.width / 2.;
        let top = y < bounds.height / 2.;
        let radius = match (top, left) {
            (true, true) => r.top_left,
            (true, false) => r.top_right,
            (false, true) => r.bottom_left,
            (false, false) => r.bottom_right,
        };
        let x = if left { x } else { bounds.width - x };
        let y = if top { y } else { bounds.height - y };
        x >= radius || y >= radius || (radius - x).hypot(radius - y) <= radius
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct Edges {
    pub left: f32,
    pub top: f32,
    pub right: f32,
    pub bottom: f32,
}
impl Edges {
    pub const ZERO: Self = Self::all(0.);
    pub const fn all(width: f32) -> Self {
        Self::new(width, width, width, width)
    }
    pub const fn new(left: f32, top: f32, right: f32, bottom: f32) -> Self {
        Self {
            left,
            top,
            right,
            bottom,
        }
    }
    pub(crate) fn values(self) -> [f32; 4] {
        [self.left, self.top, self.right, self.bottom].map(|n| n.max(0.))
    }
    pub(crate) fn uniform(self) -> bool {
        self.values() == [self.left; 4]
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct BoxShadow {
    pub offset: Point,
    pub blur: f32,
    pub spread: f32,
    pub color: Color,
    pub inset: bool,
}

/// Bounds and radii are local. The transform maps them to window coordinates.
#[derive(Debug, Clone, Copy, Default, PartialEq)]
pub struct ClipShape {
    pub bounds: Rect,
    /// Horizontal fade in local pixels. Positive fades to the right edge,
    /// negative to the left. Zero keeps full opacity throughout the shape.
    pub fade: f32,
    pub corners: Corners,
    pub transform: Affine,
}
impl ClipShape {
    pub fn contains(self, p: Point) -> bool {
        self.transform
            .inverse()
            .is_some_and(|inverse| self.corners.contains(self.bounds, inverse.point(p)))
    }
    pub fn enclosure(self) -> Rect {
        self.transform.bounds(self.bounds)
    }
    pub(crate) fn simple(self) -> bool {
        self.fade == 0.
            && self.corners == Corners::ZERO
            && self.transform.b == 0.
            && self.transform.c == 0.
    }
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum ImageFit {
    /// Stretch the source to fill the destination.
    #[default]
    Fill,
    /// Show all pixels without changing the aspect ratio.
    Contain,
    /// Fill the box without changing the aspect ratio. Crop any excess.
    Cover,
    /// One image pixel per logical pixel, cropping to the available space.
    Original,
    /// Contain the image without upscaling.
    ScaleDown,
}
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct ImageOptions {
    pub fit: ImageFit,
    /// Fractions of unused space. The default is centered.
    pub align: Point,
    /// Crop in source pixels, before fitting into the destination box.
    pub source: Option<Rect>,
    pub tint: Color,
    pub nearest: bool,
}
impl Default for ImageOptions {
    fn default() -> Self {
        Self {
            fit: ImageFit::Fill,
            align: Point::new(0.5, 0.5),
            source: None,
            tint: Color::WHITE,
            nearest: false,
        }
    }
}
impl ImageOptions {
    /// Result is (source in pixels, destination in logical coordinates).
    pub fn placement(self, image: &Image, rect: Rect) -> Option<(Rect, Rect)> {
        let full = Rect::new(0., 0., image.width as f32, image.height as f32);
        let source = self.source.map_or(full, |r| full.intersection(r));
        if source.is_empty() || rect.is_empty() {
            return None;
        }
        let sx = rect.width / source.width;
        let sy = rect.height / source.height;
        let scale = match self.fit {
            ImageFit::Fill => return Some((source, rect)),
            ImageFit::Contain => sx.min(sy),
            ImageFit::Cover => sx.max(sy),
            ImageFit::Original => 1.,
            ImageFit::ScaleDown => sx.min(sy).min(1.),
        };
        if scale <= 0. || !scale.is_finite() {
            return None;
        }
        let axis = |start: f32, length: f32, dest: f32, space: f32, align: f32| {
            let align = align.clamp(0., 1.);
            let width = length * scale;
            if width > space {
                let visible = space / scale;
                (start + (length - visible) * align, visible, dest, space)
            } else {
                (start, length, dest + (space - width) * align, width)
            }
        };
        let (u, w, x, dw) = axis(source.x, source.width, rect.x, rect.width, self.align.x);
        let (v, h, y, dh) = axis(source.y, source.height, rect.y, rect.height, self.align.y);
        Some((Rect::new(u, v, w, h), Rect::new(x, y, dw, dh)))
    }
}
