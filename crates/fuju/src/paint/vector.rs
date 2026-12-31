//! Path coordinates, widths and gradient endpoints use the same local space.
use super::*;

impl Path {
    pub fn new() -> Self {
        Self::default()
    }
    pub fn move_to(&mut self, p: Point) -> &mut Self {
        self.verbs.push(Verb::Move(p));
        self
    }
    pub fn line_to(&mut self, p: Point) -> &mut Self {
        self.verbs.push(Verb::Line(p));
        self
    }
    pub fn quad_to(&mut self, control: Point, p: Point) -> &mut Self {
        self.verbs.push(Verb::Quad(control, p));
        self
    }
    pub fn cubic_to(&mut self, c1: Point, c2: Point, p: Point) -> &mut Self {
        self.verbs.push(Verb::Cubic(c1, c2, p));
        self
    }
    pub fn close(&mut self) -> &mut Self {
        self.verbs.push(Verb::Close);
        self
    }
    pub fn rect(&mut self, r: Rect) -> &mut Self {
        self.rounded_rect(r, Corners::ZERO)
    }
    /// A clockwise contour, using a cubic for each nonzero quarter circle.
    pub fn rounded_rect(&mut self, r: Rect, corners: Corners) -> &mut Self {
        if r.is_empty() {
            return self;
        }
        let [tl, tr, br, bl] = corners.fit(r).values();
        let (x, y, u, v) = (r.x, r.y, r.right(), r.bottom());
        let k = 0.552_284_8;
        let p = Point::new;
        self.move_to(p(x + tl, y)).line_to(p(u - tr, y));
        if tr > 0. {
            self.cubic_to(p(u - tr + k * tr, y), p(u, y + tr - k * tr), p(u, y + tr));
        }
        self.line_to(p(u, v - br));
        if br > 0. {
            self.cubic_to(p(u, v - br + k * br), p(u - br + k * br, v), p(u - br, v));
        }
        self.line_to(p(x + bl, v));
        if bl > 0. {
            self.cubic_to(p(x + bl - k * bl, v), p(x, v - bl + k * bl), p(x, v - bl));
        }
        self.line_to(p(x, y + tl));
        if tl > 0. {
            self.cubic_to(p(x, y + tl - k * tl), p(x + tl - k * tl, y), p(x + tl, y));
        }
        self.close()
    }
    pub fn circle(&mut self, center: Point, radius: f32) -> &mut Self {
        self.rounded_rect(
            Rect::new(
                center.x - radius,
                center.y - radius,
                radius * 2.,
                radius * 2.,
            ),
            Corners::all(radius),
        )
    }
    /// Start a new arc. Positive angles in radians run clockwise from the right.
    pub fn arc(&mut self, center: Point, radius: f32, start: f32, sweep: f32) -> &mut Self {
        if radius <= 0.
            || !radius.is_finite()
            || !start.is_finite()
            || !sweep.is_finite()
            || sweep == 0.
        {
            return self;
        }
        let sweep = sweep.clamp(-std::f32::consts::TAU, std::f32::consts::TAU);
        let n = (sweep.abs() / std::f32::consts::FRAC_PI_2).ceil().max(1.) as u32;
        let step = sweep / n as f32;
        let k = (step * 0.25).tan() * (4. / 3.) * radius;
        let point = |a: f32| {
            let (s, c) = a.sin_cos();
            (
                center + Point::new(c * radius, s * radius),
                Point::new(-s * k, c * k),
            )
        };
        let (mut p, mut tangent) = point(start);
        self.move_to(p);
        for i in 1..=n {
            let (q, next) = point(start + step * i as f32);
            self.cubic_to(p + tangent, q - next, q);
            (p, tangent) = (q, next);
        }
        self
    }
    pub(super) fn outline(&self) -> Option<tiny_skia::Path> {
        let mut b = tiny_skia::PathBuilder::new();
        for v in &self.verbs {
            match *v {
                Verb::Move(p) => b.move_to(p.x, p.y),
                Verb::Line(p) => b.line_to(p.x, p.y),
                Verb::Quad(p, q) => b.quad_to(p.x, p.y, q.x, q.y),
                Verb::Cubic(p, q, r) => b.cubic_to(p.x, p.y, q.x, q.y, r.x, r.y),
                Verb::Close => b.close(),
            }
        }
        b.finish()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum FillRule {
    #[default]
    NonZero,
    EvenOdd,
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LineCap {
    #[default]
    Butt,
    Round,
    Square,
}
#[derive(Debug, Clone, Copy, PartialEq, Default)]
pub enum LineJoin {
    #[default]
    Miter,
    Round,
    Bevel,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Stroke {
    pub width: f32,
    pub cap: LineCap,
    pub join: LineJoin,
    pub miter_limit: f32,
    /// Alternating lengths of ink and space. An odd list repeats twice.
    pub dash: Vec<f32>,
    pub dash_offset: f32,
}
impl Default for Stroke {
    fn default() -> Self {
        Self {
            width: 1.,
            cap: LineCap::Butt,
            join: LineJoin::Miter,
            miter_limit: 4.,
            dash: Vec::new(),
            dash_offset: 0.,
        }
    }
}
impl Stroke {
    pub fn new(width: f32) -> Self {
        Self {
            width,
            ..Default::default()
        }
    }
    fn normalize(&mut self) {
        self.miter_limit = self.miter_limit.max(1.);
        if self.dash.iter().any(|v| *v < 0. || !v.is_finite())
            || self.dash.iter().all(|v| *v == 0.)
            || !self.dash_offset.is_finite()
        {
            self.dash.clear();
            self.dash_offset = 0.;
        } else if self.dash.len() % 2 == 1 {
            self.dash.extend_from_within(..);
        }
    }
    fn to_skia(&self) -> tiny_skia::Stroke {
        tiny_skia::Stroke {
            width: self.width,
            miter_limit: self.miter_limit,
            dash: tiny_skia::StrokeDash::new(self.dash.clone(), self.dash_offset),
            line_cap: match self.cap {
                LineCap::Butt => tiny_skia::LineCap::Butt,
                LineCap::Round => tiny_skia::LineCap::Round,
                LineCap::Square => tiny_skia::LineCap::Square,
            },
            line_join: match self.join {
                LineJoin::Miter => tiny_skia::LineJoin::Miter,
                LineJoin::Round => tiny_skia::LineJoin::Round,
                LineJoin::Bevel => tiny_skia::LineJoin::Bevel,
            },
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct GradientStop {
    pub offset: f32,
    pub color: Color,
}
impl GradientStop {
    pub const fn new(offset: f32, color: Color) -> Self {
        Self { offset, color }
    }
}

/// The angle follows CSS. Zero points up and 90 degrees points right.
/// Endpoints are resolved when the box size is known.
#[derive(Debug, Clone, PartialEq)]
pub struct LinearGradient {
    pub degrees: f32,
    pub stops: Vec<GradientStop>,
}
impl LinearGradient {
    pub fn new(degrees: f32, start: Color, end: Color) -> Self {
        Self {
            degrees,
            stops: vec![GradientStop::new(0., start), GradientStop::new(1., end)],
        }
    }
    pub fn brush(&self, r: Rect) -> Brush {
        let (sin, cos) = self.degrees.to_radians().sin_cos();
        let mid = Point::new(r.x + r.width / 2., r.y + r.height / 2.);
        let radius = 0.5 * (r.width * sin.abs() + r.height * cos.abs());
        let delta = Point::new(sin * radius, -cos * radius);
        Brush::Linear {
            start: mid - delta,
            end: mid + delta,
            stops: self.stops.clone(),
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub enum Brush {
    Solid(Color),
    Linear {
        start: Point,
        end: Point,
        stops: Vec<GradientStop>,
    },
    Radial {
        center: Point,
        radius: f32,
        stops: Vec<GradientStop>,
    },
}
impl From<Color> for Brush {
    fn from(c: Color) -> Self {
        Self::Solid(c)
    }
}
impl Brush {
    fn normalize(&mut self) {
        let (stops, degenerate) = match self {
            Self::Solid(_) => return,
            Self::Linear { start, end, stops } => (stops, start == end),
            Self::Radial { radius, stops, .. } => (stops, *radius <= 0. || !radius.is_finite()),
        };
        let mut prev = 0.;
        for stop in stops.iter_mut() {
            stop.offset = stop.offset.max(prev).min(1.);
            prev = stop.offset;
        }
        if degenerate || stops.len() < 2 {
            *self = Self::Solid(stops.last().map_or(Color::TRANSPARENT, |s| s.color));
        }
    }
    fn shader(&self) -> Option<tiny_skia::Shader<'static>> {
        use tiny_skia::{Color as C, Point as P, Shader, SpreadMode, Transform};
        let point = |p: Point| P::from_xy(p.x, p.y);
        let color = |c: Color| C::from_rgba8(c.r, c.g, c.b, c.a);
        let convert = |s: &[GradientStop]| {
            s.iter()
                .map(|s| tiny_skia::GradientStop::new(s.offset, color(s.color)))
                .collect()
        };
        let pad = SpreadMode::Pad;
        let t = Transform::identity();
        match self {
            Self::Solid(c) => Some(Shader::SolidColor(color(*c))),
            Self::Linear { start, end, stops } => {
                tiny_skia::LinearGradient::new(point(*start), point(*end), convert(stops), pad, t)
            }
            Self::Radial {
                center,
                radius,
                stops,
            } => tiny_skia::RadialGradient::new(
                point(*center),
                0.,
                point(*center),
                *radius,
                convert(stops),
                pad,
                t,
            ),
        }
    }
}

/// An immutable drawing. Keep an Arc to reuse a complex path across frames.
#[derive(Debug, Clone, PartialEq)]
pub struct Vector {
    pub(crate) path: Path,
    pub(crate) brush: Brush,
    pub(crate) rule: FillRule,
    pub(crate) stroke: Option<Stroke>,
}
impl Vector {
    pub fn fill(path: Path, brush: impl Into<Brush>, rule: FillRule) -> Self {
        let mut brush = brush.into();
        brush.normalize();
        Self {
            path,
            brush,
            rule,
            stroke: None,
        }
    }
    pub fn stroke(path: Path, brush: impl Into<Brush>, mut stroke: Stroke) -> Self {
        let mut v = Self::fill(path, brush, FillRule::NonZero);
        stroke.normalize();
        v.stroke = Some(stroke);
        v
    }
    pub fn path(&self) -> &Path {
        &self.path
    }
    pub fn brush(&self) -> &Brush {
        &self.brush
    }
    pub fn rule(&self) -> FillRule {
        self.rule
    }
    pub fn stroke_style(&self) -> Option<&Stroke> {
        self.stroke.as_ref()
    }
    pub fn is_empty(&self) -> bool {
        self.path.verbs.is_empty()
            || self
                .stroke
                .as_ref()
                .is_some_and(|s| s.width <= 0. || !s.width.is_finite())
    }

    /// Returns straight-alpha pixels and their placement in local coordinates.
    pub fn rasterize(&self, scale: f32) -> Option<(Rect, Image)> {
        let (rect, pixmap) = self.pixmap(scale)?;
        let bytes: Vec<_> = pixmap
            .pixels()
            .iter()
            .flat_map(|p| {
                let p = p.demultiply();
                [p.red(), p.green(), p.blue(), p.alpha()]
            })
            .collect();
        Some((
            rect,
            Image::rgba(pixmap.width(), pixmap.height(), bytes).ok()?,
        ))
    }

    pub(crate) fn pixmap(&self, scale: f32) -> Option<(Rect, tiny_skia::Pixmap)> {
        use tiny_skia::{FillRule as Rule, Paint as Pen};
        if self.is_empty() {
            return None;
        }
        let path = self.path.outline()?;
        let reach = self.stroke.as_ref().map_or(0., |s| {
            let extent = if s.join == LineJoin::Miter {
                s.miter_limit
            } else {
                1.5
            };
            s.width * 0.5 * extent.max(1.5)
        });
        let (bounds, mut pix, tr) = path_surface(&path, reach, scale)?;
        let pen = Pen {
            shader: self.brush.shader()?,
            ..Default::default()
        };
        if let Some(stroke) = &self.stroke {
            pix.stroke_path(&path, &pen, &stroke.to_skia(), tr, None);
        } else {
            let rule = if self.rule == FillRule::EvenOdd {
                Rule::EvenOdd
            } else {
                Rule::Winding
            };
            pix.fill_path(&path, &pen, rule, tr, None)
        }
        Some((bounds, pix))
    }
}
