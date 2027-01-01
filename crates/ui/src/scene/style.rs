use fuju::{
    BoxShadow, Color, Corners, Cursor, Edges, Font, FontFeature, Point, PointerEvents,
    Presentation, TextAlign, TextOptions, TextSpan, TextStyle,
    taffy::{
        self, AlignItems, Dimension, FlexDirection, JustifyContent, LengthPercentage,
        LengthPercentageAuto, Overflow,
        prelude::{length, percent},
    },
};
use smol_str::SmolStr;
use std::sync::Arc;

#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Length {
    Auto,
    Points(f32),
    Fraction(f32),
}

pub fn fraction(value: f32) -> Length {
    Length::Fraction(value)
}
pub fn em(value: f32) -> f32 {
    value * 16.
}
impl From<f32> for Length {
    fn from(value: f32) -> Self {
        Self::Points(value)
    }
}

impl Length {
    pub(crate) fn size(self) -> Dimension {
        match self {
            Self::Auto => taffy::prelude::auto(),
            Self::Points(v) => length(v),
            Self::Fraction(v) => percent(v),
        }
    }
    pub(crate) fn offset(self) -> LengthPercentageAuto {
        match self {
            Self::Auto => taffy::prelude::auto(),
            Self::Points(v) => length(v),
            Self::Fraction(v) => percent(v),
        }
    }
    pub(crate) fn space(self) -> LengthPercentage {
        match self {
            Self::Auto => length(0.),
            Self::Points(v) => length(v),
            Self::Fraction(v) => percent(v),
        }
    }
    pub(crate) fn resolve(self, basis: f32) -> f32 {
        match self {
            Self::Auto => 0.,
            Self::Points(v) => v,
            Self::Fraction(v) => v * basis,
        }
    }
}

#[derive(Clone)]
pub struct Skin {
    pub props: Presentation,
    pub(crate) glyph: bool,
    pub text: Text,
}

impl Default for Skin {
    fn default() -> Self {
        let mut props = Presentation::default();
        props.layout.flex_shrink = 1.;
        Self {
            props,
            glyph: false,
            text: Text::default(),
        }
    }
}

#[derive(Default, Clone)]
pub struct Text {
    pub family: Option<Arc<str>>,
    pub size: Option<f32>,
    pub weight: Option<u16>,
    pub italic: Option<bool>,
    pub line_height: Option<Length>,
    pub features: Option<Arc<[FontFeature]>>,
    pub fallbacks: Option<Arc<[Arc<str>]>>,
    pub wrap: Option<bool>,
    pub align: Option<TextAlign>,
    pub lines: Option<usize>,
    pub ellipsis: Option<bool>,
    pub underline: Option<bool>,
    pub strike: Option<bool>,
}

#[derive(Clone, PartialEq)]
pub(crate) struct Typography {
    pub font: Font,
    pub color: Color,
    pub options: TextOptions,
    underline: bool,
    strike: bool,
}

impl Default for Typography {
    fn default() -> Self {
        Self {
            font: Font::default(),
            color: Color::BLACK,
            options: TextOptions {
                wrap: true,
                ..Default::default()
            },
            underline: false,
            strike: false,
        }
    }
}

impl Typography {
    pub(crate) fn label(&self, text: Arc<str>) -> Presentation {
        let mut props = Presentation {
            role: fuju::Role::Text,
            font: Some(self.font.clone()),
            text_options: self.options,
            ..Default::default()
        };
        if self.underline || self.strike {
            props.spans.push(TextSpan {
                range: 0..text.len(),
                style: TextStyle {
                    underline: Some(self.underline),
                    strikethrough: Some(self.strike),
                    ..Default::default()
                },
            });
        }
        props.text = Some(text);
        props.layout.flex_shrink = 1.;
        props.layout.min_size.width = length(0.);
        props.clip = self.options.ellipsis;
        props
    }
}

impl Skin {
    pub(super) fn apply(mut self, parent: &Typography) -> (Presentation, Typography) {
        if self.props.layout.position == taffy::Position::Static {
            self.props.layout.position = taffy::Position::Relative;
        }
        let mut typography = parent.clone();
        let t = self.text;
        typography.color = self.props.color.unwrap_or(parent.color);
        let font = &mut typography.font;
        if let Some(family) = t.family {
            font.family = family;
        }
        if let Some(features) = t.features {
            font.features = features;
        }
        if let Some(fallbacks) = t.fallbacks {
            font.fallbacks = fallbacks;
        }
        font.size = t.size.unwrap_or(font.size);
        font.weight = t.weight.unwrap_or(font.weight);
        font.italic = t.italic.unwrap_or(font.italic);
        if font != &parent.font {
            self.props.font = Some(font.clone());
        }
        let options = &mut typography.options;
        options.wrap = t.wrap.unwrap_or(options.wrap);
        options.align = t.align.unwrap_or(options.align);
        options.max_lines = t.lines.unwrap_or(options.max_lines);
        options.ellipsis = t.ellipsis.unwrap_or(options.ellipsis);
        if let Some(height) = t.line_height {
            options.line_height = Some(height.resolve(font.size));
        }
        typography.underline = t.underline.unwrap_or(typography.underline);
        typography.strike = t.strike.unwrap_or(typography.strike);
        if self.props.editor.is_some() {
            self.props.text_options = *options;
        }
        if self.glyph {
            self.props.image_options.tint = typography.color;
            let size = &mut self.props.layout.size;
            if size.width.is_auto() {
                size.width = length(font.size);
            }
            if size.height.is_auto() {
                size.height = length(font.size);
            }
            let w = size.width.into_option().unwrap_or(font.size) * 0.5;
            let h = size.height.into_option().unwrap_or(font.size) * 0.5;
            self.props.transform = fuju::Affine::translate(w, h)
                * self.props.transform
                * fuju::Affine::translate(-w, -h);
        }
        (self.props, typography)
    }
}

macro_rules! set {
    ($($name:ident($ty:ty) => $($path:ident).+),* $(,)?) => {$(
        fn $name(mut self, value: $ty) -> Self {
            self.style().$($path).+ = value;
            self
        }
    )*}
}

macro_rules! set_length {
    ($($name:ident => $unit:ident $($path:ident).+),* $(,)?) => {$(
        fn $name(mut self, value: impl Into<Length>) -> Self {
            self.style().props.layout.$($path).+ = value.into().$unit();
            self
        }
    )*}
}

macro_rules! flags {
    ($($name:ident => $($path:ident).+ = $value:expr),* $(,)?) => {$(
        fn $name(mut self) -> Self {
            self.style().$($path).+ = $value;
            self
        }
    )*}
}

macro_rules! border_side {
    ($($name:ident => $side:ident),*) => {$(
        fn $name(mut self, value:f32) -> Self {
            let props = &mut self.style().props;
            props.border.$side = value;
            props.layout.border.$side = length(value);
            self
        }
    )*}
}

pub trait Decorate: Sized {
    fn style(&mut self) -> &mut Skin;

    fn refine_style(mut self, custom: &Skin) -> Self {
        let defaults = Skin::default();
        let base = self.style();
        macro_rules! apply {
            ($($($field:ident).+),*)=>{$(
                if custom.$($field).+ !=defaults.$($field).+ {
                    base.$($field).+ =custom.$($field).+.clone();
                }
            )*}
        }
        apply!(
            props.layout.display,
            props.layout.position,
            props.layout.flex_direction,
            props.layout.flex_wrap,
            props.layout.flex_grow,
            props.layout.flex_shrink,
            props.layout.flex_basis,
            props.layout.align_items,
            props.layout.justify_content,
            props.layout.align_self,
            props.layout.overflow,
            props.layout.gap.width,
            props.layout.gap.height,
            props.layout.size.width,
            props.layout.size.height,
            props.layout.min_size.width,
            props.layout.min_size.height,
            props.layout.max_size.width,
            props.layout.max_size.height,
            props.layout.aspect_ratio,
            props.layout.inset.left,
            props.layout.inset.right,
            props.layout.inset.top,
            props.layout.inset.bottom,
            props.layout.margin.left,
            props.layout.margin.right,
            props.layout.margin.top,
            props.layout.margin.bottom,
            props.layout.padding.left,
            props.layout.padding.right,
            props.layout.padding.top,
            props.layout.padding.bottom,
            props.layout.border.left,
            props.layout.border.right,
            props.layout.border.top,
            props.layout.border.bottom,
            props.border,
            props.border_color,
            props.shadows,
            props.corners,
            props.opacity,
            props.transform,
            props.background,
            props.gradient,
            props.clip,
            props.hidden,
            props.cursor,
            props.color,
            props.hover,
            props.pressed,
            props.test_id,
            text.family,
            text.size,
            text.weight,
            text.italic,
            text.line_height,
            text.features,
            text.fallbacks,
            text.wrap,
            text.align,
            text.lines,
            text.ellipsis,
            text.underline,
            text.strike
        );
        self
    }

    fn grid(self) -> Self {
        self.layout(|layout| layout.display = taffy::Display::Grid)
    }
    fn grid_cols(self, count: u16) -> Self {
        self.layout(|layout| {
            layout.grid_template_columns = vec![taffy::style_helpers::repeat(
                count,
                vec![taffy::style_helpers::flex(1.)],
            )]
        })
    }

    fn popup(mut self, options: fuju::PopupOptions) -> Self {
        self.style().props.popup = Some(options);
        self
    }

    fn layout(mut self, f: impl FnOnce(&mut taffy::Style)) -> Self {
        f(&mut self.style().props.layout);
        self
    }

    set_length! {
        width => size size.width,
        height => size size.height,
        min_width => offset min_size.width,
        min_height => offset min_size.height,
        max_width => offset max_size.width,
        max_height => offset max_size.height,
        basis => size flex_basis,
        left => offset inset.left,
        right => offset inset.right,
        top => offset inset.top,
        bottom => offset inset.bottom,
        margin_left => offset margin.left,
        margin_top => offset margin.top,
        margin_bottom => offset margin.bottom,
        margin_right => offset margin.right,
        pad_left => space padding.left,
        pad_right => space padding.right,
        pad_top => space padding.top,
        pad_bottom => space padding.bottom,
        gap_x => space gap.width,
        gap_y => space gap.height,
    }

    set! {
        flex_grow(f32) => props.layout.flex_grow,
        flex_shrink(f32) => props.layout.flex_shrink,
        background(Color) => props.background,
        border_color(Color) => props.border_color,
        opacity(f32) => props.opacity,
        corners(Corners) => props.corners,
        transform(fuju::Affine) => props.transform,
        pointer_events(PointerEvents) => props.pointer_events,
    }

    flags! {
        absolute => props.layout.position = taffy::Position::Absolute,
        horizontal => props.layout.flex_direction = FlexDirection::Row,
        vertical => props.layout.flex_direction = FlexDirection::Column,
        flex_wrap => props.layout.flex_wrap = taffy::FlexWrap::Wrap,
        border_dashed => props.dashed = true,
        items_baseline => props.layout.align_items = AlignItems::BASELINE,
        self_stretch => props.layout.align_self = Some(AlignItems::STRETCH),
        self_center => props.layout.align_self = Some(AlignItems::CENTER),
        self_start => props.layout.align_self = Some(AlignItems::FLEX_START),
        self_end => props.layout.align_self = Some(AlignItems::FLEX_END),
        items_center => props.layout.align_items = AlignItems::CENTER,
        items_start => props.layout.align_items = AlignItems::FLEX_START,
        items_end => props.layout.align_items = AlignItems::FLEX_END,
        items_stretch => props.layout.align_items = AlignItems::STRETCH,
        justify_center => props.layout.justify_content = JustifyContent::CENTER,
        justify_start => props.layout.justify_content = JustifyContent::FLEX_START,
        justify_end => props.layout.justify_content = JustifyContent::FLEX_END,
        justify_between => props.layout.justify_content = JustifyContent::SPACE_BETWEEN,
        justify_around => props.layout.justify_content = JustifyContent::SPACE_AROUND,
        single_line => text.wrap = Some(false),
        whitespace_normal => text.wrap = Some(true),
        underline => text.underline = Some(true),
        line_through => text.strike = Some(true),
        italic => text.italic = Some(true),
        font_medium => text.weight = Some(500),
        font_semibold => text.weight = Some(600),
        font_bold => text.weight = Some(700),
        font_normal => text.weight = Some(400),
        text_center => text.align = Some(TextAlign::Center),
        text_right => text.align = Some(TextAlign::Right),
        text_left => text.align = Some(TextAlign::Left),
        pointer => props.cursor = Some(Cursor::Pointer),
        cursor_text => props.cursor = Some(Cursor::Text),
        cursor_default => props.cursor = Some(Cursor::Default),
        cursor_not_allowed => props.cursor = Some(Cursor::NotAllowed),
        hidden => props.hidden = true,
        invisible => props.opacity = 0.,
    }

    fn clip(mut self) -> Self {
        let props = &mut self.style().props;
        props.clip = true;
        if props.layout.overflow.x == Overflow::Visible {
            props.layout.overflow.x = Overflow::Hidden;
        }
        if props.layout.overflow.y == Overflow::Visible {
            props.layout.overflow.y = Overflow::Hidden;
        }
        self
    }

    fn overflow_y_scroll(mut self) -> Self {
        let props = &mut self.style().props;
        props.clip = true;
        props.middle_scroll = true;
        props.layout.overflow.y = Overflow::Scroll;
        props.layout.min_size.height = length(0.);
        self
    }
    fn overflow_x_scroll(mut self) -> Self {
        let props = &mut self.style().props;
        props.clip = true;
        props.middle_scroll = true;
        props.layout.overflow.x = Overflow::Scroll;
        props.layout.min_size.width = length(0.);
        self
    }
    fn size(self, value: impl Into<Length>) -> Self {
        let v = value.into();
        self.width(v).height(v)
    }
    fn fill(self) -> Self {
        self.size(fraction(1.))
    }
    fn fill_width(self) -> Self {
        self.width(fraction(1.))
    }
    fn fill_height(self) -> Self {
        self.height(fraction(1.))
    }
    fn grow(self) -> Self {
        self.flex_grow(1.).flex_shrink(1.).basis(0.)
    }
    fn fixed(self) -> Self {
        self.layout(|s| {
            s.flex_grow = 0.;
            s.flex_shrink = 0.;
            s.flex_basis = Dimension::auto();
        })
    }
    fn gap(self, value: impl Into<Length>) -> Self {
        let v = value.into();
        self.gap_x(v).gap_y(v)
    }
    fn inset(self, value: impl Into<Length>) -> Self {
        let v = value.into();
        self.left(v).right(v).top(v).bottom(v)
    }
    fn pad_x(self, value: impl Into<Length>) -> Self {
        let v = value.into();
        self.pad_left(v).pad_right(v)
    }
    fn pad_y(self, value: impl Into<Length>) -> Self {
        let v = value.into();
        self.pad_top(v).pad_bottom(v)
    }
    fn pad(self, value: impl Into<Length>) -> Self {
        let v = value.into();
        self.pad_x(v).pad_y(v)
    }
    fn margin(self, value: impl Into<Length>) -> Self {
        let v = value.into();
        self.margin_x(v).margin_y(v)
    }
    fn margin_x(self, value: impl Into<Length>) -> Self {
        let v = value.into();
        self.margin_left(v).margin_right(v)
    }
    fn margin_y(self, value: impl Into<Length>) -> Self {
        let v = value.into();
        self.margin_top(v).margin_bottom(v)
    }
    fn border(mut self, width: f32) -> Self {
        let props = &mut self.style().props;
        props.border = Edges::all(width);
        props.layout.border = length(width);
        self
    }
    border_side! { border_left => left, border_top => top, border_right => right, border_bottom => bottom }
    fn gradient(mut self, direction: f32, from: Color, to: Color) -> Self {
        self.style().props.gradient = Some(fuju::LinearGradient::new(direction, from, to));
        self
    }

    fn round_top(mut self, radius: f32) -> Self {
        let corners = &mut self.style().props.corners;
        corners.top_left = radius;
        corners.top_right = radius;
        self
    }
    fn round_bottom(mut self, radius: f32) -> Self {
        let corners = &mut self.style().props.corners;
        corners.bottom_left = radius;
        corners.bottom_right = radius;
        self
    }
    fn shadow_small(self) -> Self {
        self.shadow([BoxShadow {
            offset: Point::new(0., 1.),
            blur: 2.,
            color: Color::BLACK.alpha(0.08),
            ..Default::default()
        }])
    }
    fn shadow_medium(self) -> Self {
        self.shadow([
            BoxShadow {
                offset: Point::new(0., 4.),
                blur: 6.,
                spread: -1.,
                color: Color::BLACK.alpha(0.1),
                ..Default::default()
            },
            BoxShadow {
                offset: Point::new(0., 2.),
                blur: 4.,
                spread: -2.,
                color: Color::BLACK.alpha(0.1),
                ..Default::default()
            },
        ])
    }
    fn shadow_none(mut self) -> Self {
        self.style().props.shadows.clear();
        self
    }
    fn shadow_large(self) -> Self {
        self.shadow([
            BoxShadow {
                offset: Point::new(0., 20.),
                blur: 25.,
                spread: -5.,
                color: Color::BLACK.alpha(0.14),
                ..Default::default()
            },
            BoxShadow {
                offset: Point::new(0., 8.),
                blur: 10.,
                spread: -6.,
                color: Color::BLACK.alpha(0.12),
                ..Default::default()
            },
        ])
    }
    fn round(self, radius: f32) -> Self {
        self.corners(Corners::all(radius))
    }
    fn pill(self) -> Self {
        self.round(9999.)
    }
    fn shadow(mut self, shadows: impl IntoIterator<Item = BoxShadow>) -> Self {
        self.style().props.shadows.extend(shadows);
        self
    }
    fn shadow_lg(self) -> Self {
        self.shadow([
            BoxShadow {
                offset: Point::new(0., 4.),
                blur: 6.,
                color: Color::BLACK.alpha(0.07),
                ..Default::default()
            },
            BoxShadow {
                offset: Point::new(0., 10.),
                blur: 18.,
                color: Color::BLACK.alpha(0.12),
                ..Default::default()
            },
        ])
    }
    fn cursor(mut self, cursor: Cursor) -> Self {
        self.style().props.cursor = Some(cursor);
        self
    }
    fn ink(mut self, value: Color) -> Self {
        self.style().props.color = Some(value);
        self
    }
    fn font_family(mut self, family: impl Into<SmolStr>) -> Self {
        self.style().text.family = Some(family.into().as_str().into());
        self
    }
    fn font_weight(mut self, weight: u16) -> Self {
        self.style().text.weight = Some(weight);
        self
    }
    fn font_features(mut self, features: impl Into<Arc<[FontFeature]>>) -> Self {
        self.style().text.features = Some(features.into());
        self
    }
    fn text_size(mut self, size: f32) -> Self {
        self.style().text.size = Some(size);
        self
    }
    fn line_height(mut self, height: impl Into<Length>) -> Self {
        self.style().text.line_height = Some(height.into());
        self
    }
    fn line_clamp(mut self, lines: usize) -> Self {
        self.style().text.lines = Some(lines);
        self.style().text.ellipsis = Some(true);
        self.clip()
    }
    fn truncate(self) -> Self {
        self.single_line().line_clamp(1)
    }
}

impl Decorate for Skin {
    fn style(&mut self) -> &mut Self {
        self
    }
}
