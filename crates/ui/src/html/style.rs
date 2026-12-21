use crate::ui_prelude::*;
use std::ops::Range;
use std::rc::Rc;

use gpui::{
    AbsoluteLength, AlignContent, AlignItems, AlignSelf, Background, BorderStyle, BoxShadow,
    CornersRefinement, DefiniteLength, Display, EdgesRefinement, Fill, FlexDirection, FlexWrap,
    FontStyle, FontWeight, GridLocation, GridPlacement, GridTemplate, GridTemplateMinSize, Hsla,
    JustifyContent, Length, Overflow, Position, StrikethroughStyle, StyleRefinement, TextAlign,
    UnderlineStyle, Visibility, WhiteSpace, linear_color_stop, linear_gradient, point, relative,
    rems,
};

use super::color::{hsla_to_css, parse_color_for_mode, split_top_level_commas};
use super::css::{
    ActiveRules, Budget, Declaration, PseudoElement, Vars, number, parse_declarations,
    resolve_vars, split_whitespace_preserving_parens,
};
use super::dom::{Document, ElementData, NodeId};
use crate::theme::Theme;

pub(crate) const BASE_FONT_PX: f32 = 14.0;

const MAX_PX: f32 = 100_000.0;
const MAX_FRACTION: f32 = 100.0;
const MAX_FACTOR: f32 = 10_000.0;
pub(crate) const MAX_GRID_TRACKS: u16 = 256;
const MAX_GRADIENT_STOPS: usize = 16;
const MAX_SHADOWS: usize = 8;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum DisplayKind {
    #[default]
    Block,
    Inline,
    InlineBlock,
    Flex,
    InlineFlex,
    Grid,
    InlineGrid,
    Table,
    TableRowGroup,
    TableRow,
    TableCell,
    ListItem,
    None,
}

impl DisplayKind {
    pub(crate) fn is_inline_like(self) -> bool {
        matches!(
            self,
            Self::Inline | Self::InlineBlock | Self::InlineFlex | Self::InlineGrid
        )
    }

    pub(crate) fn is_pure_inline(self) -> bool {
        matches!(self, Self::Inline)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum TextTransform {
    #[default]
    None,
    Uppercase,
    Lowercase,
    Capitalize,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum WhiteSpaceMode {
    #[default]
    Normal,
    NoWrap,
    Pre,
    PreWrap,
    PreLine,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GridTrack {
    Fr(f32),
    Px(f32),
    Percent(f32),
    Auto,
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) enum GridColumns {
    Equal(u16),
    AutoFit { min_px: f32 },
    AutoFill { min_px: f32 },
    Tracks(Vec<GridTrack>),
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) enum ListStyleType {
    #[default]
    Default,
    None,
    Disc,
    Circle,
    Square,
    Decimal,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) enum VerticalAlign {
    #[default]
    Baseline,
    Top,
    Middle,
    Bottom,
    Raised(f32),
}

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct StopGradient {
    pub(crate) horizontal: bool,
    pub(crate) tile: f32,
    pub(crate) stops: Vec<(Hsla, GradientPosition)>,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct GradientPosition {
    pub(crate) fraction: f32,
    pub(crate) pixels: f32,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct BorderPlan {
    pub(crate) color: Option<Hsla>,
    pub(crate) padded: [f32; 4],
    pub(crate) strips: Vec<(usize, f32, Hsla)>,
}

const TOP: usize = 0;
const RIGHT: usize = 1;
const BOTTOM: usize = 2;
const LEFT: usize = 3;

#[derive(Clone, Debug, Default)]
pub(crate) struct ComputedStyle {
    pub(crate) color: Hsla,
    pub(crate) font_size: f32,
    pub(crate) font_weight: FontWeight,
    pub(crate) font_style: FontStyle,
    pub(crate) font_family: SharedString,
    pub(crate) line_height: Option<DefiniteLength>,
    pub(crate) text_align: Option<TextAlign>,
    pub(crate) text_transform: TextTransform,
    pub(crate) white_space: WhiteSpaceMode,
    pub(crate) list_style: ListStyleType,
    pub(crate) vars: Rc<Vars>,
    pub(crate) underline: bool,
    pub(crate) line_through: bool,
    pub(crate) text_ellipsis: bool,
    pub(crate) display: DisplayKind,
    pub(crate) visibility: Visibility,
    pub(crate) opacity: Option<f32>,
    pub(crate) position: Position,
    pub(crate) inset: [Option<Length>; 4],
    pub(crate) width: Option<Length>,
    pub(crate) height: Option<Length>,
    pub(crate) min_width: Option<Length>,
    pub(crate) min_height: Option<Length>,
    pub(crate) max_width: Option<Length>,
    pub(crate) max_height: Option<Length>,
    pub(crate) aspect_ratio: Option<f32>,
    pub(crate) margin: [Option<Length>; 4],
    pub(crate) margin_auto_x: bool,
    pub(crate) padding: [Option<DefiniteLength>; 4],
    pub(crate) border_w: [Option<AbsoluteLength>; 4],
    pub(crate) border_color: Option<Hsla>,
    pub(crate) border_side_color: [Option<Hsla>; 4],
    pub(crate) border_style: BorderStyle,
    pub(crate) border_collapse: bool,
    pub(crate) radius: [Option<AbsoluteLength>; 4],
    pub(crate) flex_direction: Option<FlexDirection>,
    pub(crate) flex_wrap: Option<FlexWrap>,
    pub(crate) flex_grow: Option<f32>,
    pub(crate) flex_shrink: Option<f32>,
    pub(crate) flex_basis: Option<Length>,
    pub(crate) justify_content: Option<JustifyContent>,
    pub(crate) align_items: Option<AlignItems>,
    pub(crate) align_self: Option<AlignSelf>,
    pub(crate) align_content: Option<AlignContent>,
    pub(crate) row_gap: Option<DefiniteLength>,
    pub(crate) col_gap: Option<DefiniteLength>,
    pub(crate) grid_columns: Option<GridColumns>,
    pub(crate) grid_rows: Option<u16>,
    pub(crate) grid_location: Option<GridLocation>,
    pub(crate) background: Option<Fill>,
    pub(crate) background_hsla: Option<Hsla>,
    pub(crate) box_shadows: Vec<BoxShadow>,
    pub(crate) overflow_x: Option<Overflow>,
    pub(crate) overflow_y: Option<Overflow>,
    pub(crate) content: Option<String>,
    pub(crate) border_box: bool,
    pub(crate) justify_items: Option<AlignItems>,
    pub(crate) justify_self: Option<AlignItems>,
    pub(super) container_width: Option<f32>,
    is_container: bool,
    pub(crate) line_clamp: Option<usize>,
    pub(crate) translate: Translation,
    pub(crate) vertical_align: VerticalAlign,
    pub(crate) gradient: Option<Rc<StopGradient>>,
    pub(crate) svg_paint: Option<Rc<str>>,
    pub(crate) table_fixed: bool,
}

macro_rules! set_opt {
    ($($dst:expr => $src:expr),* $(,)?) => {
        $(if let Some(v) = $src { $dst = Some(v); })*
    };
}

impl ComputedStyle {
    fn defaults(color: Hsla, font_family: SharedString, vars: Rc<Vars>) -> Self {
        Self {
            color,
            font_size: BASE_FONT_PX,
            font_weight: FontWeight::NORMAL,
            font_style: FontStyle::Normal,
            font_family,
            line_height: Some(DefiniteLength::Fraction(1.5)),
            vars,
            display: DisplayKind::Block,
            visibility: Visibility::Visible,
            position: Position::Relative,
            border_style: BorderStyle::Solid,
            ..Default::default()
        }
    }

    fn root(theme: &Palette, vars: Rc<Vars>) -> Self {
        Self::defaults(theme.foreground, theme.font_sans.clone(), vars)
    }

    fn inherit_from(parent: &Self) -> Self {
        Self {
            font_size: parent.font_size,
            font_weight: parent.font_weight,
            font_style: parent.font_style,
            line_height: parent.line_height,
            text_align: parent.text_align,
            text_transform: parent.text_transform,
            white_space: parent.white_space,
            list_style: parent.list_style,
            underline: parent.underline,
            line_through: parent.line_through,
            visibility: parent.visibility,
            border_collapse: parent.border_collapse,
            container_width: parent.container_width,
            ..Self::defaults(
                parent.color,
                parent.font_family.clone(),
                parent.vars.clone(),
            )
        }
    }

    pub(super) fn collapse_with_previous(&mut self, bottom: &mut Pixels) {
        if self.position == Position::Absolute || self.display == DisplayKind::None {
            return;
        }
        if self.display.is_inline_like() {
            *bottom = px(0.);
            return;
        }
        let margin = |edge| match self.margin[edge] {
            Some(Length::Definite(DefiniteLength::Absolute(value))) => {
                value.to_pixels(px(BASE_FONT_PX))
            }
            _ => px(0.),
        };
        let top = margin(TOP);
        let below = margin(BOTTOM);
        if top > px(0.) && *bottom > px(0.) {
            self.margin[TOP] = Some((top - *bottom).max(px(0.)).into());
        }
        *bottom = below;
    }

    pub(crate) fn has_inline_box(&self) -> bool {
        let wide = |padding: Option<DefiniteLength>| {
            padding.is_some_and(|padding| padding != DefiniteLength::from(px(0.0)))
        };
        let drawn = |border: Option<AbsoluteLength>| {
            border.is_some_and(|border| border != AbsoluteLength::from(px(0.0)))
        };
        self.position == Position::Absolute
            || self.translate != Translation::default()
            || wide(self.padding[RIGHT])
            || wide(self.padding[LEFT])
            || self.border_w.into_iter().any(drawn)
            || self.width.is_some()
            || self.height.is_some()
            || !self.box_shadows.is_empty()
            || self.margin[LEFT].is_some()
            || self.margin[RIGHT].is_some()
            || (self.background.is_some() && self.background_hsla.is_none())
    }

    pub(crate) fn width_px(&self) -> Option<f32> {
        definite_to_px(self.width.and_then(definite), self.font_size)
    }

    pub(crate) fn height_px(&self) -> Option<f32> {
        definite_to_px(self.height.and_then(definite), self.font_size)
    }

    pub(crate) fn content_width(&self, available: f32) -> f32 {
        let chrome = [LEFT, RIGHT]
            .into_iter()
            .map(|side| {
                resolve_length(self.padding[side].map(Length::Definite), available)
                    .unwrap_or_default()
                    + self.border_w[side]
                        .map_or(0., |width| f32::from(width.to_pixels(px(BASE_FONT_PX))))
            })
            .sum::<f32>();
        let content = |length| {
            resolve_length(length, available).map(|width| {
                if self.border_box {
                    width - chrome
                } else {
                    width
                }
            })
        };
        content(self.width)
            .unwrap_or(available - chrome)
            .min(content(self.max_width).unwrap_or(f32::INFINITY))
            .max(content(self.min_width).unwrap_or_default())
            .max(0.)
    }

    pub(crate) fn chrome_below(&self) -> f32 {
        let padding = match self.padding[BOTTOM] {
            Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(pixels))) => f32::from(pixels),
            _ => 0.0,
        };
        let border = match self.border_w[BOTTOM] {
            Some(AbsoluteLength::Pixels(pixels)) => f32::from(pixels),
            _ => 0.0,
        };
        padding + border
    }

    pub(crate) fn apply_to(&self, style: &mut StyleRefinement, viewport_width: f32) {
        self.apply_flow_to(style, viewport_width);
        self.apply_box_to(style);
    }

    pub(crate) fn apply_flow_to(&self, style: &mut StyleRefinement, viewport_width: f32) {
        match self.display {
            DisplayKind::None => style.display = Some(Display::None),
            DisplayKind::Flex | DisplayKind::InlineFlex => {
                style.display = Some(Display::Flex);
                style.flex_direction = Some(self.flex_direction.unwrap_or(FlexDirection::Row));
            }
            DisplayKind::Grid | DisplayKind::InlineGrid => {
                let tpl = |repeat: u16| GridTemplate {
                    repeat: repeat.max(1),
                    min_size: GridTemplateMinSize::Zero,
                };
                match &self.grid_columns {
                    Some(GridColumns::Tracks(_)) => {
                        style.display = Some(Display::Flex);
                        style.flex_direction = Some(FlexDirection::Column);
                    }
                    other => {
                        let repeat = match other {
                            Some(GridColumns::Equal(n)) => *n,
                            Some(
                                GridColumns::AutoFit { min_px } | GridColumns::AutoFill { min_px },
                            ) => {
                                let gap_px =
                                    definite_to_px(self.col_gap, self.font_size).unwrap_or(12.0);
                                ((viewport_width + gap_px) / (min_px.max(40.0) + gap_px)).floor()
                                    as u16
                            }
                            _ => 1,
                        };
                        style.display = Some(Display::Grid);
                        style.grid_cols = Some(tpl(repeat));
                    }
                }
                if let Some(rows) = self.grid_rows {
                    style.grid_rows = Some(tpl(rows));
                }
            }
            DisplayKind::Block
            | DisplayKind::InlineBlock
            | DisplayKind::ListItem
            | DisplayKind::Table
            | DisplayKind::TableRowGroup
            | DisplayKind::TableRow
            | DisplayKind::TableCell
            | DisplayKind::Inline => {
                style.display = Some(Display::Flex);
                style.flex_direction = Some(FlexDirection::Column);
            }
        }

        set_opt!(
            style.flex_wrap => self.flex_wrap,
            style.justify_content => self.justify_content,
            style.align_items => self.align_items,
            style.align_content => self.align_content,
            style.gap.width => self.col_gap,
            style.gap.height => self.row_gap,
        );
    }

    pub(crate) fn apply_radii(
        &self,
        corners: &mut CornersRefinement<AbsoluteLength>,
        fallback: Option<AbsoluteLength>,
    ) {
        let slots = [
            &mut corners.top_left,
            &mut corners.top_right,
            &mut corners.bottom_right,
            &mut corners.bottom_left,
        ];
        for (slot, radius) in slots.into_iter().zip(self.radius) {
            if let Some(radius) = radius.or(fallback) {
                *slot = Some(radius);
            }
        }
    }

    fn apply_box_to(&self, style: &mut StyleRefinement) {
        if self.visibility == Visibility::Hidden {
            style.visibility = Some(Visibility::Hidden);
        }
        if self.position == Position::Absolute {
            style.position = Some(Position::Absolute);
        }
        apply_edges(&mut style.inset, self.inset);

        let (chrome_x, chrome_y) = if self.border_box {
            (0.0, 0.0)
        } else {
            self.chrome()
        };
        let sized = |length: Option<Length>, chrome: f32| match length {
            Some(Length::Definite(DefiniteLength::Absolute(AbsoluteLength::Pixels(pixels)))) => {
                Some(Length::from(px(f32::from(pixels) + chrome)))
            }
            other => other,
        };
        for (dst, src, chrome) in [
            (&mut style.size.width, self.width, chrome_x),
            (&mut style.size.height, self.height, chrome_y),
            (&mut style.min_size.width, self.min_width, chrome_x),
            (&mut style.min_size.height, self.min_height, chrome_y),
            (&mut style.max_size.width, self.max_width, chrome_x),
            (&mut style.max_size.height, self.max_height, chrome_y),
        ] {
            if src.is_some() {
                *dst = sized(src, chrome);
            }
        }
        apply_edges(&mut style.margin, self.margin);
        if self.margin_auto_x {
            style.margin.left = Some(Length::Auto);
            style.margin.right = Some(Length::Auto);
        }
        apply_edges(&mut style.padding, self.padding);

        let plan = self.border_plan();
        for (((border, padding), width), padded) in [
            (&mut style.border_widths.top, &mut style.padding.top),
            (&mut style.border_widths.right, &mut style.padding.right),
            (&mut style.border_widths.bottom, &mut style.padding.bottom),
            (&mut style.border_widths.left, &mut style.padding.left),
        ]
        .into_iter()
        .zip(self.border_w)
        .zip(plan.padded)
        {
            if padded > 0.0 {
                *border = Some(px(0.0).into());
                let inner = match *padding {
                    Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(pixels))) => {
                        f32::from(pixels)
                    }
                    _ => 0.0,
                };
                *padding = Some(px(inner + padded).into());
            } else if width.is_some() {
                *border = width;
            }
        }
        if self.border_style != BorderStyle::Solid {
            style.border_style = Some(self.border_style);
        }
        self.apply_radii(&mut style.corner_radii, None);

        set_opt!(
            style.opacity => self.opacity,
            style.aspect_ratio => self.aspect_ratio,
            style.border_color => plan.color,
            style.flex_grow => self.flex_grow,
            style.flex_shrink => self.flex_shrink,
            style.flex_basis => self.flex_basis,
            style.align_self => self.align_self,
            style.grid_location => self.grid_location.clone(),
            style.background => self.background.as_ref().filter(|_| self.gradient.is_none()).cloned(),
        );
        if !self.box_shadows.is_empty() {
            style.box_shadow = Some(self.box_shadows.clone());
        }
        let clip = |overflow| match overflow {
            Overflow::Scroll => Overflow::Hidden,
            other => other,
        };
        set_opt!(
            style.overflow.x => self.overflow_x.map(clip),
            style.overflow.y => self.overflow_y.map(clip),
        );

        self.apply_text_to(style);
        if matches!(
            self.white_space,
            WhiteSpaceMode::NoWrap | WhiteSpaceMode::Pre
        ) {
            style.text.white_space = Some(WhiteSpace::Nowrap);
        }
        if (self.text_ellipsis
            && matches!(self.white_space, WhiteSpaceMode::NoWrap)
            && matches!(self.overflow_x, Some(Overflow::Hidden)))
            || (self.line_clamp.is_some() && matches!(self.overflow_y, Some(Overflow::Hidden)))
        {
            if let Some(lines) = self
                .line_clamp
                .filter(|_| matches!(self.overflow_y, Some(Overflow::Hidden)))
            {
                style.text.line_clamp = Some(lines);
            }
            style.text.text_overflow = Some(gpui::TextOverflow::Truncate(SharedString::from("…")));
        }
    }

    pub(crate) fn apply_text_to(&self, style: &mut StyleRefinement) {
        style.text.color = Some(self.color);
        style.text.font_size = Some(AbsoluteLength::Pixels(px(self.font_size)));
        style.text.font_weight = Some(self.font_weight);
        style.text.font_style = Some(self.font_style);
        style.text.font_family = Some(self.font_family.clone());
        if let Some(lh) = self.line_height {
            style.text.line_height = Some(lh);
        }
        if let Some(ta) = self.text_align {
            style.text.text_align = Some(ta);
        }
        if self.underline {
            style.text.underline = Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(self.color),
                wavy: false,
            });
        }
        if self.line_through {
            style.text.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.0),
                color: Some(self.color),
            });
        }
    }

    pub(crate) fn chrome(&self) -> (f32, f32) {
        let padding = |length: Option<DefiniteLength>| match length {
            Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(pixels))) => f32::from(pixels),
            _ => 0.0,
        };
        let border = |length: Option<AbsoluteLength>| match length {
            Some(AbsoluteLength::Pixels(pixels)) => f32::from(pixels),
            _ => 0.0,
        };
        (
            padding(self.padding[LEFT])
                + padding(self.padding[RIGHT])
                + border(self.border_w[LEFT])
                + border(self.border_w[RIGHT]),
            padding(self.padding[TOP])
                + padding(self.padding[BOTTOM])
                + border(self.border_w[TOP])
                + border(self.border_w[BOTTOM]),
        )
    }

    pub(crate) fn border_plan(&self) -> BorderPlan {
        let width = |length: Option<AbsoluteLength>| match length {
            Some(AbsoluteLength::Pixels(pixels)) => f32::from(pixels),
            Some(AbsoluteLength::Rems(rems)) => rems.0 * BASE_FONT_PX,
            None => 0.0,
        };
        let sides = [0, 1, 2, 3].map(|side| {
            (
                width(self.border_w[side]),
                self.border_side_color[side]
                    .or(self.border_color)
                    .unwrap_or(self.color),
            )
        });
        let drawn = |(width, color): &(f32, Hsla)| *width > 0.0 && color.a > 0.0;
        let mut plan = BorderPlan::default();
        if !sides.iter().any(|(width, _)| *width > 0.0) {
            return plan;
        }
        let votes = |color: Hsla| {
            sides
                .iter()
                .filter(|side| drawn(side) && side.1 == color)
                .count()
        };
        plan.color = sides
            .iter()
            .filter(|side| drawn(side))
            .map(|side| side.1)
            .reduce(|best, color| {
                if votes(color) > votes(best) {
                    color
                } else {
                    best
                }
            });
        let Some(main) = plan.color else {
            plan.color = Some(Hsla::transparent_black());
            return plan;
        };
        let square = self.radius[0].is_none();
        for (index, (width, color)) in sides.into_iter().enumerate() {
            if width <= 0.0 || color == main {
                continue;
            }
            if color.a <= 0.0 {
                plan.padded[index] = width;
            } else if square {
                plan.padded[index] = width;
                plan.strips.push((index, width, color));
            }
        }
        plan
    }
}

#[derive(Clone, PartialEq)]
pub(crate) struct Palette {
    pub(crate) dark: bool,
    foreground: Hsla,
    muted_foreground: Hsla,
    muted: Hsla,
    border: Hsla,
    link: Hsla,
    warning_subtle: Hsla,
    font_sans: SharedString,
    font_mono: SharedString,
    radius: Pixels,
    colors: [(&'static str, Hsla); 18],
}

impl Palette {
    pub(crate) fn of(theme: &Theme) -> Self {
        let series =
            |light: u32, dark: u32| theme.by_mode(gpui::rgb(light).into(), gpui::rgb(dark).into());
        Self {
            dark: theme.mode.is_dark(),
            foreground: theme.foreground,
            muted_foreground: theme.muted_foreground,
            muted: theme.muted,
            border: theme.border,
            link: theme.link,
            warning_subtle: theme.warning_subtle,
            font_sans: theme.font_family.clone(),
            font_mono: theme.mono_font_family.clone(),
            radius: theme.tokens.radius.md,
            colors: [
                ("--background", theme.background),
                ("--foreground", theme.foreground),
                ("--card", theme.muted),
                ("--muted", theme.muted),
                ("--muted-foreground", theme.muted_foreground),
                ("--border", theme.border),
                ("--primary", theme.primary),
                ("--accent", theme.accent),
                ("--destructive", theme.danger),
                ("--success", theme.success),
                ("--warning", theme.warning),
                ("--info", theme.info),
                ("--chart-1", series(0x2563eb, 0x60a5fa)),
                ("--chart-2", series(0x0d9488, 0x2dd4bf)),
                ("--chart-3", series(0xd97706, 0xfbbf24)),
                ("--chart-4", series(0x7c3aed, 0xa78bfa)),
                ("--chart-5", series(0xdb2777, 0xf472b6)),
                ("--chart-6", series(0x16a34a, 0x4ade80)),
            ],
        }
    }

    pub(crate) fn svg_page<'a>(&'a self, style: &'a ComputedStyle) -> super::svg::SvgPage<'a> {
        super::svg::SvgPage {
            color: style.color,
            vars: &style.vars,
            dark: self.dark,
            font_sans: &self.font_sans,
            font_mono: &self.font_mono,
        }
    }

    fn variables(&self) -> Rc<Vars> {
        let mut values: Vec<(&str, String)> = self
            .colors
            .iter()
            .map(|(name, color)| (*name, hsla_to_css(*color)))
            .collect();
        values.push(("--font-sans", self.font_sans.to_string()));
        values.push(("--font-mono", self.font_mono.to_string()));
        values.push(("--radius", format!("{}px", f32::from(self.radius))));
        let declared: Vec<(&str, &str)> = values
            .iter()
            .map(|(name, value)| (*name, value.as_str()))
            .collect();
        Vars::declare(&Rc::default(), &declared)
    }
}

pub(crate) struct Cascade<'a> {
    pub(crate) doc: &'a Document,
    pub(crate) viewport_width: f32,
    pub(crate) rules: ActiveRules<'a>,
    pub(crate) theme: &'a Palette,
    pub(crate) budget: Budget,
    pub(crate) clamped: bool,
}

impl Cascade<'_> {
    pub(crate) fn root(&mut self) -> ComputedStyle {
        let declared = self.rules.root_properties();
        let vars = self.declare(&self.theme.variables(), &declared);
        ComputedStyle::root(self.theme, vars)
    }

    fn declare(&mut self, inherited: &Rc<Vars>, declared: &[(&str, &str)]) -> Rc<Vars> {
        let cost = declared.iter().map(|(_, value)| cost(value)).sum();
        if declared.is_empty() || !self.budget.spend(cost) {
            return inherited.clone();
        }
        Vars::declare(inherited, declared)
    }

    pub(crate) fn element(
        &mut self,
        node_id: NodeId,
        el: &ElementData,
        parent: &ComputedStyle,
    ) -> ComputedStyle {
        let mut style = ComputedStyle::inherit_from(parent);
        apply_ua_defaults(&mut style, el, self.theme);

        let matched = self.rules.matching_declarations(
            self.doc,
            node_id,
            None,
            parent.container_width,
            &mut self.budget,
        );
        let inline = el
            .inline_style
            .as_deref()
            .map(parse_declarations)
            .unwrap_or_default();
        let ordered: Vec<&Declaration> = (matched.iter().copied().filter(|d| !d.important))
            .chain(inline.iter().filter(|d| !d.important))
            .chain(matched.iter().copied().filter(|d| d.important))
            .chain(inline.iter().filter(|d| d.important))
            .collect();
        self.apply(&mut style, &ordered, parent.font_size);

        apply_html_presentational_attrs(&mut style, el);
        if style.is_container {
            let width = parent.container_width.unwrap_or(self.viewport_width);
            style.container_width = Some(style.content_width(width));
        }

        style
    }

    pub(crate) fn pseudo(
        &mut self,
        node_id: NodeId,
        parent: &ComputedStyle,
        pseudo: PseudoElement,
    ) -> Option<ComputedStyle> {
        let matched = self.rules.matching_declarations(
            self.doc,
            node_id,
            Some(pseudo),
            parent.container_width,
            &mut self.budget,
        );
        if matched.is_empty() {
            return None;
        }
        let mut style = ComputedStyle::inherit_from(parent);
        style.display = DisplayKind::Inline;
        self.apply(&mut style, &matched, parent.font_size);
        style.content.as_ref()?;
        Some(style)
    }

    fn apply(&mut self, style: &mut ComputedStyle, ordered: &[&Declaration], parent_em: f32) {
        let declared: Vec<(&str, &str)> = ordered
            .iter()
            .filter(|decl| decl.name.starts_with("--"))
            .map(|decl| (decl.name.as_str(), decl.value.as_str()))
            .collect();
        style.vars = self.declare(&style.vars, &declared);
        let first = |decl: &&&Declaration| matches!(decl.name.as_str(), "color" | "font-size");
        let rest = ordered
            .iter()
            .filter(|decl| !decl.name.starts_with("--") && !first(decl));
        for decl in ordered.iter().filter(first).chain(rest) {
            if !self.budget.spend(cost(&decl.value)) {
                return;
            }
            apply_declaration(
                style,
                decl,
                parent_em,
                self.theme,
                self.viewport_width,
                &mut self.clamped,
            );
        }
    }
}

fn cost(value: &str) -> usize {
    1 + value.len() / 16
}

fn set_bg(style: &mut ComputedStyle, bg: Hsla) {
    style.background_hsla = Some(bg);
    style.background = Some(Fill::Color(bg.into()));
}

fn apply_ua_defaults(style: &mut ComputedStyle, el: &ElementData, theme: &Palette) {
    let edges_vh = |v: f32, h: f32| {
        let (v, h) = (px(v).into(), px(h).into());
        [Some(v), Some(h), Some(v), Some(h)]
    };
    style.display = match el.tag.as_str() {
        "span" | "a" | "strong" | "b" | "em" | "i" | "u" | "s" | "del" | "strike" | "small"
        | "sub" | "sup" | "code" | "kbd" | "samp" | "mark" | "abbr" | "cite" | "time" | "q"
        | "label" | "var" | "wbr" | "ins" | "dfn" | "bdi" | "bdo" | "big" | "tt" | "font"
        | "data" => DisplayKind::Inline,
        "button" | "badge" | "progress" | "meter" | "input" | "select" | "img" | "svg" => {
            DisplayKind::InlineBlock
        }
        "table" => {
            style.width = Some(relative(1.0).into());
            style.border_collapse = true;
            DisplayKind::Table
        }
        "thead" | "tbody" | "tfoot" => DisplayKind::TableRowGroup,
        "tr" => DisplayKind::TableRow,
        "td" | "th" => {
            style.padding = edges_vh(6.0, 10.0);
            if el.tag == "th" {
                style.font_weight = FontWeight::SEMIBOLD;
                style.text_align = Some(TextAlign::Left);
            }
            DisplayKind::TableCell
        }
        "li" => DisplayKind::ListItem,
        _ => DisplayKind::Block,
    };

    match el.tag.as_str() {
        "h1" | "h2" | "h3" | "h4" | "h5" | "h6" => {
            let (scale, weight, mt, mb, lh) = match el.tag.as_str() {
                "h1" => (1.5, FontWeight::BOLD, 4.0, 8.0, Some(1.25)),
                "h2" => (1.25, FontWeight::SEMIBOLD, 6.0, 6.0, Some(1.3)),
                "h3" => (
                    1.17,
                    FontWeight::BOLD,
                    style.font_size * 1.17,
                    style.font_size * 1.17,
                    None,
                ),
                _ => (1.0, FontWeight::SEMIBOLD, 0.0, 4.0, None),
            };
            style.font_size *= scale;
            style.font_weight = weight;
            if mt > 0.0 {
                style.margin[TOP] = Some(px(mt).into());
            }
            style.margin[BOTTOM] = Some(px(mb).into());
            if let Some(lh) = lh {
                style.line_height = Some(DefiniteLength::Fraction(lh));
            }
        }
        "p" => style.margin[BOTTOM] = Some(px(8.0).into()),
        "ul" | "ol" => {
            style.padding[LEFT] = Some(px(18.0).into());
            style.margin[BOTTOM] = Some(px(8.0).into());
        }
        "strong" | "b" => style.font_weight = FontWeight::SEMIBOLD,
        "em" | "i" | "cite" => style.font_style = FontStyle::Italic,
        "u" | "ins" => style.underline = true,
        "s" | "del" | "strike" => style.line_through = true,
        "small" | "sub" | "sup" => style.font_size = (style.font_size * 0.85).max(10.0),
        "a" => {
            style.color = theme.link;
            style.underline = true;
        }
        "code" | "kbd" | "samp" => {
            style.font_family = theme.font_mono.clone();
            style.font_size = (style.font_size * 0.92).max(11.0);
        }
        "pre" => {
            style.font_family = theme.font_mono.clone();
            style.font_size = (BASE_FONT_PX * 0.9).max(11.5);
            style.white_space = WhiteSpaceMode::Pre;
            style.overflow_x = Some(Overflow::Scroll);
            style.margin[BOTTOM] = Some(px(8.0).into());
        }
        "mark" => set_bg(style, theme.warning_subtle),
        "blockquote" => {
            style.border_w[LEFT] = Some(px(3.0).into());
            style.border_color = Some(theme.border);
            style.padding[LEFT] = Some(px(12.0).into());
            style.margin[BOTTOM] = Some(px(8.0).into());
            style.color = theme.muted_foreground;
        }
        "hr" => {
            style.height = Some(px(1.0).into());
            style.width = Some(relative(1.0).into());
            style.margin[TOP] = Some(px(10.0).into());
            style.margin[BOTTOM] = Some(px(10.0).into());
            set_bg(style, theme.border);
        }
        "dd" => style.margin[LEFT] = Some(px(40.0).into()),
        _ => {}
    }
}

fn apply_html_presentational_attrs(style: &mut ComputedStyle, el: &ElementData) {
    if el.tag == "svg" || el.tag == "img" {
        if style.width.is_none()
            && let Some(w) = el
                .attr("width")
                .and_then(|s| parse_attr_length(s, style.font_size))
        {
            style.width = Some(w);
        }
        if style.height.is_none()
            && let Some(h) = el
                .attr("height")
                .and_then(|s| parse_attr_length(s, style.font_size))
        {
            style.height = Some(h);
        }
    }
    if style.text_align.is_none()
        && let Some(align) = el.attr("align")
    {
        style.text_align = parse_text_align(align);
    }
}

fn parse_attr_length(raw: &str, em: f32) -> Option<Length> {
    let s = raw.trim();
    if let Some(n) = number(s) {
        return unsigned(Some(Length::from(px(bounded_px(n)))));
    }
    unsigned(parse_length(s, em))
}

fn apply_declaration(
    style: &mut ComputedStyle,
    decl: &Declaration,
    parent_em: f32,
    theme: &Palette,
    viewport_width: f32,
    clamped: &mut bool,
) {
    let Some(raw) = resolve_vars(&decl.value, &style.vars) else {
        return;
    };
    let val = raw.trim();
    if val.is_empty() {
        return;
    }
    let em = style.font_size;
    let resolved;
    let val = if let Some(length) = responsive_length(
        val,
        if decl.name == "font-size" {
            parent_em
        } else {
            em
        },
        viewport_width,
        style.container_width,
    ) {
        resolved = format!("{length}px");
        &resolved
    } else {
        val
    };
    let dark = theme.dark;

    match decl.name.as_str() {
        "display" => style.display = parse_display(val).unwrap_or(style.display),
        "container-type" => style.is_container = matches!(val, "inline-size" | "size"),
        "visibility" => {
            if val.eq_ignore_ascii_case("hidden") || val.eq_ignore_ascii_case("collapse") {
                style.visibility = Visibility::Hidden;
            } else if val.eq_ignore_ascii_case("visible") {
                style.visibility = Visibility::Visible;
            }
        }
        "opacity" => {
            let n = val
                .strip_suffix('%')
                .and_then(number)
                .map(|p| p / 100.0)
                .or_else(|| number(val));
            if let Some(n) = n {
                style.opacity = Some(n.clamp(0.0, 1.0));
            }
        }
        "position" => match val.to_ascii_lowercase().as_str() {
            "absolute" | "fixed" => style.position = Position::Absolute,
            "relative" | "static" | "sticky" => style.position = Position::Relative,
            _ => {}
        },
        "top" | "right" | "bottom" | "left" => {
            style.inset[side_index(decl.name.as_str())] = parse_length(val, em);
        }
        "inset" => {
            if let Some(parts) = parse_four(val, em, parse_length) {
                style.inset = parts.map(Some);
            }
        }
        "width" | "height" | "min-width" | "min-height" | "max-width" | "max-height" => {
            let v = if decl.name.starts_with("max-") && val.eq_ignore_ascii_case("none") {
                None
            } else {
                unsigned(parse_length(val, em))
            };
            *match decl.name.as_str() {
                "width" => &mut style.width,
                "height" => &mut style.height,
                "min-width" => &mut style.min_width,
                "min-height" => &mut style.min_height,
                "max-width" => &mut style.max_width,
                _ => &mut style.max_height,
            } = v;
        }
        "aspect-ratio" => style.aspect_ratio = parse_aspect_ratio(val),
        "margin" => {
            let tokens: Vec<&str> = val.split_whitespace().collect();
            if tokens
                .last()
                .is_some_and(|t| t.eq_ignore_ascii_case("auto"))
                && tokens.len() <= 2
            {
                if tokens.len() == 2
                    && let Some(v) = parse_length(tokens[0], em)
                {
                    apply_two_edges(&mut style.margin, false, [v, v]);
                }
                style.margin_auto_x = true;
            } else if let Some(parts) = parse_four(val, em, parse_length) {
                style.margin = parts.map(Some);
                style.margin_auto_x = parts[RIGHT] == Length::Auto && parts[LEFT] == Length::Auto;
            }
        }
        "margin-top" | "margin-right" | "margin-bottom" | "margin-left" => {
            style.margin[side_index(decl.name.strip_prefix("margin-").unwrap())] =
                parse_length(val, em);
        }
        "margin-inline" | "margin-block" => {
            if let Some(pair) = parse_two(val, em, parse_length) {
                let inline = decl.name == "margin-inline";
                apply_two_edges(&mut style.margin, inline, pair);
                if inline {
                    style.margin_auto_x = pair[0] == Length::Auto && pair[1] == Length::Auto;
                }
            }
        }
        "padding" => {
            if let Some(parts) = all_unsigned(parse_four(val, em, parse_definite)) {
                style.padding = parts.map(Some);
            }
        }
        "padding-top" | "padding-right" | "padding-bottom" | "padding-left" => {
            style.padding[side_index(decl.name.strip_prefix("padding-").unwrap())] =
                unsigned(parse_definite(val, em));
        }
        "padding-inline" | "padding-block" => {
            if let Some(pair) = all_unsigned(parse_two(val, em, parse_definite)) {
                apply_two_edges(&mut style.padding, decl.name == "padding-inline", pair);
            }
        }
        "border" => {
            let (w, bs, color) = parse_border_shorthand(val, em, style.color, dark);
            if let Some(w) = w {
                style.border_w = [Some(w); 4];
            }
            if let Some(bs) = bs {
                style.border_style = bs;
            }
            if let Some(c) = color {
                style.border_color = Some(c);
                style.border_side_color = [None; 4];
            }
        }
        "border-top" | "border-right" | "border-bottom" | "border-left" => {
            apply_side_border(
                val,
                em,
                style,
                side_index(decl.name.strip_prefix("border-").unwrap()),
                dark,
            );
        }
        "border-width" => {
            if let Some(parts) = all_unsigned(parse_four(val, em, parse_border_width)) {
                style.border_w = parts.map(Some);
            }
        }
        "border-top-width" | "border-right-width" | "border-bottom-width" | "border-left-width" => {
            let side = decl
                .name
                .strip_prefix("border-")
                .unwrap()
                .strip_suffix("-width")
                .unwrap();
            style.border_w[side_index(side)] = parse_border_width(val, em);
        }
        "border-color" => {
            if let Some(c) = parse_color_for_mode(val, dark, style.color) {
                style.border_color = Some(c);
                style.border_side_color = [None; 4];
            }
        }
        "border-top-color" | "border-right-color" | "border-bottom-color" | "border-left-color" => {
            if let Some(c) = parse_color_for_mode(val, dark, style.color) {
                let side = decl
                    .name
                    .strip_prefix("border-")
                    .unwrap()
                    .strip_suffix("-color")
                    .unwrap();
                style.border_side_color[side_index(side)] = Some(c);
            }
        }
        "border-style" => {
            if let Some(bs) = parse_border_style(val) {
                style.border_style = bs;
            } else if val.eq_ignore_ascii_case("none") {
                style.border_w = [Some(px(0.0).into()); 4];
            }
        }
        "border-collapse" => style.border_collapse = val.eq_ignore_ascii_case("collapse"),
        "border-radius" => {
            let main = val.split('/').next().unwrap_or(val).trim();
            if let Some(parts) = all_unsigned(parse_four(main, em, parse_radius_value)) {
                style.radius = parts.map(Some);
            }
        }
        "border-top-left-radius"
        | "border-top-right-radius"
        | "border-bottom-right-radius"
        | "border-bottom-left-radius" => {
            let corner = match decl.name.as_str() {
                "border-top-left-radius" => 0,
                "border-top-right-radius" => 1,
                "border-bottom-right-radius" => 2,
                _ => 3,
            };
            style.radius[corner] = parse_radius_value(val, em);
        }
        "flex-direction" => set_some(&mut style.flex_direction, parse_flex_direction(val)),
        "flex-wrap" => set_some(&mut style.flex_wrap, parse_flex_wrap(val)),
        "flex-flow" => {
            for tok in val.split_whitespace() {
                set_some(&mut style.flex_direction, parse_flex_direction(tok));
                set_some(&mut style.flex_wrap, parse_flex_wrap(tok));
            }
        }
        "flex-grow" => set_some(&mut style.flex_grow, factor(val)),
        "flex-shrink" => set_some(&mut style.flex_shrink, factor(val)),
        "flex-basis" => style.flex_basis = unsigned(parse_length(val, em)),
        "flex" => apply_flex_shorthand(style, val, em),

        "justify-content" => style.justify_content = parse_justify_content(val),
        "align-items" => style.align_items = parse_align_items(val),
        "align-self" => style.align_self = parse_align_self(val),
        "align-content" => style.align_content = parse_align_content(val),
        "place-items" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if let Some(first) = parts.first() {
                style.align_items = parse_align_items(first);
                style.justify_items = parse_align_items(parts.get(1).unwrap_or(first));
            }
        }
        "justify-items" => style.justify_items = parse_align_items(val),
        "justify-self" => style.justify_self = parse_align_items(val),
        "table-layout" => style.table_fixed = val.eq_ignore_ascii_case("fixed"),
        "box-sizing" => style.border_box = val.eq_ignore_ascii_case("border-box"),
        "line-clamp" | "-webkit-line-clamp" => {
            style.line_clamp = number(val)
                .filter(|lines| *lines >= 1.0)
                .map(|lines| lines.min(1000.0) as usize);
        }
        "transform" => style.translate = parse_translate(val, em),
        "vertical-align" => {
            if let Some(va) = parse_vertical_align_kw(val).or_else(|| {
                parse_px_f32(val, em).map(|raised| VerticalAlign::Raised(bounded_px(raised)))
            }) {
                style.vertical_align = va;
            }
        }
        "fill" | "stroke" | "stroke-width" | "stroke-linecap" | "stroke-linejoin" => {
            if !val.contains(['"', '<', '>', '&', ';', '{', '}']) {
                let value = match parse_color_for_mode(val, dark, style.color) {
                    Some(color) => hsla_to_css(color),
                    None => val.to_owned(),
                };
                let paint = format!(
                    "{}{}:{value};",
                    style.svg_paint.as_deref().unwrap_or_default(),
                    decl.name
                );
                style.svg_paint = Some(paint.into());
            }
        }
        "place-content" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if let Some(first) = parts.first() {
                style.align_content = parse_align_content(first);
                style.justify_content = parse_justify_content(parts.get(1).unwrap_or(first));
            }
        }
        "gap" => {
            if let Some([r, c]) = all_unsigned(parse_two(val, em, parse_definite)) {
                style.row_gap = Some(r);
                style.col_gap = Some(c);
            }
        }
        "row-gap" => style.row_gap = unsigned(parse_definite(val, em)),
        "column-gap" => style.col_gap = unsigned(parse_definite(val, em)),

        "grid-template-columns" => {
            style.grid_columns = parse_grid_columns(val, em, clamped);
        }
        "grid-template-rows" => {
            style.grid_rows = parse_grid_row_count(val, clamped);
        }
        "grid-column" => {
            if let Some(range) = parse_grid_line_range(val, clamped) {
                let loc = style.grid_location.get_or_insert_default();
                loc.column = range;
            }
        }
        "grid-row" => {
            if let Some(range) = parse_grid_line_range(val, clamped) {
                let loc = style.grid_location.get_or_insert_default();
                loc.row = range;
            }
        }

        "background-color" => {
            if let Some(c) = parse_color_for_mode(val, dark, style.color) {
                set_bg(style, c);
            }
        }
        "background" | "background-image" => {
            style.gradient = None;
            if val.eq_ignore_ascii_case("none") {
                style.background = None;
                style.background_hsla = None;
            } else if let Some((grad, stops)) = parse_linear_gradient(val, style.color, dark, em) {
                style.background = Some(Fill::Color(grad));
                style.background_hsla = None;
                style.gradient = stops.map(Rc::new);
            } else if let Some(c) = parse_color_for_mode(val, dark, style.color).or_else(|| {
                val.split_whitespace()
                    .find_map(|t| parse_color_for_mode(t, dark, style.color))
            }) {
                set_bg(style, c);
            }
        }
        "box-shadow" => {
            if val.eq_ignore_ascii_case("none") {
                style.box_shadows.clear();
            } else {
                style.box_shadows = parse_box_shadows(val, em, style.color, dark);
                if style.box_shadows.len() > MAX_SHADOWS {
                    style.box_shadows.truncate(MAX_SHADOWS);
                    *clamped = true;
                }
            }
        }

        "overflow" => {
            let parts: Vec<&str> = val.split_whitespace().collect();
            if let Some(first) = parts.first().and_then(|s| parse_overflow(s)) {
                style.overflow_x = Some(first);
                style.overflow_y = Some(
                    parts
                        .get(1)
                        .and_then(|s| parse_overflow(s))
                        .unwrap_or(first),
                );
            }
        }
        "overflow-x" => style.overflow_x = parse_overflow(val),
        "overflow-y" => style.overflow_y = parse_overflow(val),

        "color" => {
            if let Some(c) = parse_color_for_mode(val, dark, style.color) {
                style.color = c;
            }
        }
        "font-size" => {
            if let Some(sz) = parse_font_size(val, parent_em) {
                style.font_size = sz.clamp(8.0, 96.0);
            }
        }
        "font-weight" => {
            if let Some(w) = parse_font_weight(val) {
                style.font_weight = w;
            }
        }
        "font-style" => style.font_style = parse_font_style(val).unwrap_or(style.font_style),
        "font-family" => {
            let lower = val.to_ascii_lowercase();
            let is_mono = lower.contains(&theme.font_mono.to_ascii_lowercase())
                || [
                    "mono",
                    "menlo",
                    "consolas",
                    "courier",
                    "fira code",
                    "jetbrains",
                ]
                .iter()
                .any(|pat| lower.contains(pat));
            style.font_family = if is_mono {
                &theme.font_mono
            } else {
                &theme.font_sans
            }
            .clone();
        }
        "line-height" => {
            if val.eq_ignore_ascii_case("normal") {
                style.line_height = Some(DefiniteLength::Fraction(1.2));
            } else if let Some(mult) = number(val) {
                style.line_height = Some(DefiniteLength::Fraction(mult.clamp(0.8, 4.0)));
            } else if let Some(n) = val.strip_suffix('%').and_then(number) {
                style.line_height = Some(DefiniteLength::Fraction((n / 100.0).clamp(0.8, 4.0)));
            } else if let Some(height) = parse_px_f32(val, em) {
                style.line_height = Some(px(height.clamp(0.8 * em, 4.0 * em)).into());
            }
        }
        "text-align" => set_some(&mut style.text_align, parse_text_align(val)),
        "text-decoration" | "text-decoration-line" => {
            let lower = val.to_ascii_lowercase();
            if lower.contains("none") {
                style.underline = false;
                style.line_through = false;
            } else {
                style.underline |= lower.contains("underline");
                style.line_through |= lower.contains("line-through");
            }
        }
        "text-transform" => {
            style.text_transform = parse_text_transform(val).unwrap_or(style.text_transform);
        }
        "white-space" => style.white_space = parse_white_space(val).unwrap_or(style.white_space),
        "text-overflow" => style.text_ellipsis = val.eq_ignore_ascii_case("ellipsis"),
        "list-style" | "list-style-type" => {
            let lower = val.to_ascii_lowercase();
            if let Some((_, ls)) = [
                ("none", ListStyleType::None),
                ("decimal", ListStyleType::Decimal),
                ("square", ListStyleType::Square),
                ("circle", ListStyleType::Circle),
                ("disc", ListStyleType::Disc),
            ]
            .into_iter()
            .find(|(kw, _)| lower.contains(kw))
            {
                style.list_style = ls;
            }
        }
        "content" => style.content = parse_css_string(val),
        _ => {}
    }
}

fn set_some<T>(dst: &mut Option<T>, src: Option<T>) {
    if src.is_some() {
        *dst = src;
    }
}

fn apply_two_edges<T: Copy>(edges: &mut [Option<T>; 4], inline: bool, [a, b]: [T; 2]) {
    let (i, j) = if inline { (LEFT, RIGHT) } else { (TOP, BOTTOM) };
    edges[i] = Some(a);
    edges[j] = Some(b);
}

fn side_index(side: &str) -> usize {
    match side {
        "top" => TOP,
        "right" => RIGHT,
        "bottom" => BOTTOM,
        _ => LEFT,
    }
}

fn apply_edges<T: Clone + Default + std::fmt::Debug + PartialEq>(
    dst: &mut EdgesRefinement<T>,
    src: [Option<T>; 4],
) {
    for (slot, val) in [&mut dst.top, &mut dst.right, &mut dst.bottom, &mut dst.left]
        .into_iter()
        .zip(src)
    {
        if val.is_some() {
            *slot = val;
        }
    }
}

macro_rules! kw_parser {
    ($name:ident -> $ty:ty { $($($pat:literal)|+ => $val:expr),* $(,)? }) => {
        fn $name(val: &str) -> Option<$ty> {
            Some(match val.to_ascii_lowercase().as_str() {
                $($($pat)|+ => $val,)*
                _ => return None,
            })
        }
    };
}

kw_parser!(parse_display -> DisplayKind {
    "none" => DisplayKind::None,
    "block" | "flow-root" => DisplayKind::Block,
    "inline" => DisplayKind::Inline,
    "inline-block" => DisplayKind::InlineBlock,
    "flex" => DisplayKind::Flex,
    "inline-flex" => DisplayKind::InlineFlex,
    "grid" => DisplayKind::Grid,
    "inline-grid" => DisplayKind::InlineGrid,
    "table" => DisplayKind::Table,
    "table-header-group" | "table-row-group" | "table-footer-group" => DisplayKind::TableRowGroup,
    "table-row" => DisplayKind::TableRow,
    "table-cell" => DisplayKind::TableCell,
    "list-item" => DisplayKind::ListItem,
});
kw_parser!(parse_text_transform -> TextTransform {
    "uppercase" => TextTransform::Uppercase,
    "lowercase" => TextTransform::Lowercase,
    "capitalize" => TextTransform::Capitalize,
    "none" => TextTransform::None,
});
kw_parser!(parse_white_space -> WhiteSpaceMode {
    "nowrap" => WhiteSpaceMode::NoWrap,
    "pre" => WhiteSpaceMode::Pre,
    "pre-wrap" | "break-spaces" => WhiteSpaceMode::PreWrap,
    "pre-line" => WhiteSpaceMode::PreLine,
    "normal" => WhiteSpaceMode::Normal,
});
kw_parser!(parse_font_style -> FontStyle {
    "italic" => FontStyle::Italic,
    "oblique" => FontStyle::Oblique,
    "normal" => FontStyle::Normal,
});
kw_parser!(parse_vertical_align_kw -> VerticalAlign {
    "top" | "text-top" => VerticalAlign::Top,
    "middle" => VerticalAlign::Middle,
    "bottom" | "text-bottom" => VerticalAlign::Bottom,
    "baseline" => VerticalAlign::Baseline,
});
kw_parser!(parse_flex_direction -> FlexDirection {
    "row" => FlexDirection::Row,
    "row-reverse" => FlexDirection::RowReverse,
    "column" => FlexDirection::Column,
    "column-reverse" => FlexDirection::ColumnReverse,
});
kw_parser!(parse_flex_wrap -> FlexWrap {
    "wrap" => FlexWrap::Wrap,
    "wrap-reverse" => FlexWrap::WrapReverse,
    "nowrap" => FlexWrap::NoWrap,
});

fn apply_side_border(val: &str, em: f32, style: &mut ComputedStyle, side: usize, dark: bool) {
    let (w, bs, color) = parse_border_shorthand(val, em, style.color, dark);
    if let Some(w) = w {
        style.border_w[side] = Some(w);
    }
    if let Some(bs) = bs {
        style.border_style = bs;
    }
    if let Some(c) = color {
        style.border_side_color[side] = Some(c);
    }
}

fn parse_border_shorthand(
    val: &str,
    em: f32,
    current: Hsla,
    dark: bool,
) -> (Option<AbsoluteLength>, Option<BorderStyle>, Option<Hsla>) {
    if val.eq_ignore_ascii_case("none") || val.eq_ignore_ascii_case("0") {
        return (Some(px(0.0).into()), None, None);
    }
    let mut width = None;
    let mut style = None;
    let mut color = None;
    for tok in split_whitespace_preserving_parens(val) {
        if tok.eq_ignore_ascii_case("none") || tok.eq_ignore_ascii_case("hidden") {
            return (Some(px(0.0).into()), None, None);
        }
        if style.is_none()
            && let Some(bs) = parse_border_style(tok)
        {
            style = Some(bs);
            continue;
        }
        if width.is_none()
            && let Some(w) = parse_border_width(tok, em)
        {
            width = Some(w);
            continue;
        }
        if color.is_none()
            && let Some(c) = parse_color_for_mode(tok, dark, current)
        {
            color = Some(c);
        }
    }
    if style.is_some() && width.is_none() {
        width = Some(px(1.0).into());
    }
    (width, style, color)
}

fn parse_border_style(s: &str) -> Option<BorderStyle> {
    match s.to_ascii_lowercase().as_str() {
        "solid" | "double" | "groove" | "ridge" | "inset" | "outset" => Some(BorderStyle::Solid),
        "dashed" | "dotted" => Some(BorderStyle::Dashed),
        _ => None,
    }
}

fn parse_border_width(s: &str, em: f32) -> Option<AbsoluteLength> {
    match s.to_ascii_lowercase().as_str() {
        "thin" => Some(px(1.0).into()),
        "medium" => Some(px(2.0).into()),
        "thick" => Some(px(3.0).into()),
        _ => unsigned(parse_absolute(s, em)),
    }
}

fn factor(raw: &str) -> Option<f32> {
    number(raw).map(|n| n.clamp(0.0, MAX_FACTOR))
}

trait Signed {
    fn is_negative(&self) -> bool;
}

impl Signed for AbsoluteLength {
    fn is_negative(&self) -> bool {
        match self {
            Self::Pixels(pixels) => *pixels < px(0.0),
            Self::Rems(rems) => rems.0 < 0.0,
        }
    }
}

impl Signed for DefiniteLength {
    fn is_negative(&self) -> bool {
        match self {
            Self::Absolute(length) => length.is_negative(),
            Self::Fraction(fraction) => *fraction < 0.0,
        }
    }
}

impl Signed for Length {
    fn is_negative(&self) -> bool {
        match self {
            Self::Definite(length) => length.is_negative(),
            Self::Auto => false,
        }
    }
}

fn unsigned<T: Signed>(length: Option<T>) -> Option<T> {
    length.filter(|length| !length.is_negative())
}

fn all_unsigned<T: Signed, const N: usize>(lengths: Option<[T; N]>) -> Option<[T; N]> {
    lengths.filter(|lengths| lengths.iter().all(|length| !length.is_negative()))
}

fn bounded_px(value: f32) -> f32 {
    if value.is_nan() {
        0.0
    } else {
        value.clamp(-MAX_PX, MAX_PX)
    }
}

fn bounded_fraction(percent: f32) -> f32 {
    (percent / 100.0).clamp(-MAX_FRACTION, MAX_FRACTION)
}

fn apply_flex_shorthand(style: &mut ComputedStyle, val: &str, em: f32) {
    let lower = val.to_ascii_lowercase();
    match lower.as_str() {
        "none" => {
            style.flex_grow = Some(0.0);
            style.flex_shrink = Some(0.0);
            style.flex_basis = Some(Length::Auto);
            return;
        }
        "auto" => {
            style.flex_grow = Some(1.0);
            style.flex_shrink = Some(1.0);
            style.flex_basis = Some(Length::Auto);
            return;
        }
        "initial" => {
            style.flex_grow = Some(0.0);
            style.flex_shrink = Some(1.0);
            style.flex_basis = Some(Length::Auto);
            return;
        }
        _ => {}
    }
    let parts: Vec<&str> = val.split_whitespace().collect();
    match parts.as_slice() {
        [one] => {
            if let Some(grow) = factor(one) {
                style.flex_grow = Some(grow);
                style.flex_shrink = Some(1.0);
                style.flex_basis = Some(px(0.0).into());
            } else if let Some(basis) = unsigned(parse_length(one, em)) {
                style.flex_grow = Some(1.0);
                style.flex_shrink = Some(1.0);
                style.flex_basis = Some(basis);
            }
        }
        [a, b] => {
            if let Some(grow) = factor(a) {
                style.flex_grow = Some(grow);
                if let Some(shrink) = factor(b) {
                    style.flex_shrink = Some(shrink);
                    style.flex_basis = Some(px(0.0).into());
                } else if let Some(basis) = unsigned(parse_length(b, em)) {
                    style.flex_shrink = Some(1.0);
                    style.flex_basis = Some(basis);
                }
            }
        }
        [a, b, c, ..] => {
            if let Some(grow) = factor(a) {
                style.flex_grow = Some(grow);
            }
            if let Some(shrink) = factor(b) {
                style.flex_shrink = Some(shrink);
            }
            if let Some(basis) = unsigned(parse_length(c, em)) {
                style.flex_basis = Some(basis);
            }
        }
        [] => {}
    }
}

kw_parser!(parse_justify_content -> JustifyContent {
    "flex-start" | "start" | "left" => JustifyContent::Start,
    "flex-end" | "end" | "right" => JustifyContent::End,
    "center" => JustifyContent::Center,
    "space-between" => JustifyContent::SpaceBetween,
    "space-around" => JustifyContent::SpaceAround,
    "space-evenly" => JustifyContent::SpaceEvenly,
    "stretch" => JustifyContent::Stretch,
});
kw_parser!(parse_align_items -> AlignItems {
    "flex-start" | "start" => AlignItems::FlexStart,
    "flex-end" | "end" => AlignItems::FlexEnd,
    "center" => AlignItems::Center,
    "baseline" => AlignItems::Baseline,
    "stretch" => AlignItems::Stretch,
});
kw_parser!(parse_align_self -> AlignSelf {
    "flex-start" | "start" => AlignSelf::FlexStart,
    "flex-end" | "end" => AlignSelf::FlexEnd,
    "center" => AlignSelf::Center,
    "baseline" => AlignSelf::Baseline,
    "stretch" => AlignSelf::Stretch,
});
kw_parser!(parse_align_content -> AlignContent {
    "flex-start" | "start" => AlignContent::FlexStart,
    "flex-end" | "end" => AlignContent::FlexEnd,
    "center" => AlignContent::Center,
    "space-between" => AlignContent::SpaceBetween,
    "space-around" => AlignContent::SpaceAround,
    "space-evenly" => AlignContent::SpaceEvenly,
    "stretch" => AlignContent::Stretch,
});
kw_parser!(parse_overflow -> Overflow {
    "visible" => Overflow::Visible,
    "hidden" | "clip" => Overflow::Hidden,
    "scroll" | "auto" => Overflow::Scroll,
});
kw_parser!(parse_text_align -> TextAlign {
    "left" | "start" => TextAlign::Left,
    "center" => TextAlign::Center,
    "right" | "end" => TextAlign::Right,
});

fn parse_font_weight(val: &str) -> Option<FontWeight> {
    match val.to_ascii_lowercase().as_str() {
        "thin" | "100" => Some(FontWeight::THIN),
        "extralight" | "200" => Some(FontWeight::EXTRA_LIGHT),
        "light" | "300" => Some(FontWeight::LIGHT),
        "normal" | "regular" | "400" => Some(FontWeight::NORMAL),
        "medium" | "500" => Some(FontWeight::MEDIUM),
        "semibold" | "600" => Some(FontWeight::SEMIBOLD),
        "bold" | "bolder" | "700" => Some(FontWeight::BOLD),
        "extrabold" | "800" => Some(FontWeight::EXTRA_BOLD),
        "black" | "900" => Some(FontWeight::BLACK),
        "lighter" => Some(FontWeight::LIGHT),
        other => number(other).map(|weight| FontWeight(weight.clamp(1.0, 1000.0))),
    }
}

fn parse_font_size(val: &str, parent_em: f32) -> Option<f32> {
    match val.to_ascii_lowercase().as_str() {
        "xx-small" => return Some(10.0),
        "x-small" => return Some(11.0),
        "small" => return Some(12.0),
        "medium" => return Some(BASE_FONT_PX),
        "large" => return Some(16.0),
        "x-large" => return Some(20.0),
        "xx-large" => return Some(24.0),
        "smaller" => return Some((parent_em * 0.85).max(10.0)),
        "larger" => return Some(parent_em * 1.2),
        _ => {}
    }
    if let Some(pct) = val.strip_suffix('%') {
        return number(pct).map(|n| bounded_px(parent_em * n / 100.0));
    }
    parse_px_f32(val, parent_em)
}

fn parse_aspect_ratio(val: &str) -> Option<f32> {
    let ratio = match val.split_once('/') {
        Some((w, h)) => number(w)? / number(h)?,
        None => number(val)?,
    };
    (ratio > 0.0).then(|| ratio.clamp(0.01, 100.0))
}

pub(crate) fn parse_length(raw: &str, em: f32) -> Option<Length> {
    let s = raw.trim();
    if s.eq_ignore_ascii_case("auto") || s.eq_ignore_ascii_case("fit-content") {
        return Some(Length::Auto);
    }
    parse_definite(s, em).map(Length::Definite)
}

pub(crate) fn parse_definite(raw: &str, em: f32) -> Option<DefiniteLength> {
    let s = raw.trim();
    match strip_calc(s) {
        Some(inner) => eval_calc(inner, em),
        None => parse_term(s, em),
    }
}

fn parse_term(s: &str, em: f32) -> Option<DefiniteLength> {
    if let Some(pct) = s.strip_suffix('%') {
        return number(pct).map(|n| DefiniteLength::Fraction(bounded_fraction(n)));
    }
    if let Some(vw) = s.strip_suffix("vw") {
        return number(vw).map(|n| DefiniteLength::Fraction((n / 100.0).clamp(0.0, 1.0)));
    }
    parse_absolute(s, em).map(DefiniteLength::Absolute)
}

pub(crate) fn parse_absolute(raw: &str, em: f32) -> Option<AbsoluteLength> {
    let s = raw.trim();
    if let Some(r) = s.strip_suffix("rem") {
        return number(r).map(|n| rems(bounded_px(n * BASE_FONT_PX) / BASE_FONT_PX).into());
    }
    parse_px_f32(s, em).map(|v| AbsoluteLength::Pixels(px(v)))
}

pub(crate) fn parse_px_f32(raw: &str, em: f32) -> Option<f32> {
    let s = raw.trim();
    if s == "0" {
        return Some(bounded_px(0.0));
    }
    [
        ("px", 1.0),
        ("rem", BASE_FONT_PX),
        ("em", em),
        ("ch", em * 0.6),
        ("pt", 1.3333),
        ("vh", 6.0),
    ]
    .into_iter()
    .find_map(|(sfx, unit)| {
        s.strip_suffix(sfx)
            .and_then(|v| Some(bounded_px(number(v)? * unit)))
    })
}

pub(super) fn resolve_length(length: Option<Length>, base: f32) -> Option<f32> {
    match length.and_then(definite)? {
        DefiniteLength::Absolute(length) => Some(f32::from(length.to_pixels(px(BASE_FONT_PX)))),
        DefiniteLength::Fraction(share) => Some(base * share),
    }
}

fn responsive_length(raw: &str, em: f32, viewport: f32, container: Option<f32>) -> Option<f32> {
    let relative = |s: &str| {
        let (n, width) = if let Some(n) = s.strip_suffix("vw") {
            (n, viewport)
        } else {
            (
                s.strip_suffix("cqw").or_else(|| s.strip_suffix("cqi"))?,
                container.unwrap_or(viewport),
            )
        };
        Some(bounded_px(number(n)? * width / 100.0))
    };
    let Some(inner) = raw
        .strip_prefix("clamp(")
        .and_then(|rest| rest.strip_suffix(')'))
    else {
        return relative(raw);
    };
    let parts = split_top_level_commas(inner);
    let [min, value, max] = parts.as_slice() else {
        return None;
    };
    let length = |s: &str| relative(s.trim()).or_else(|| parse_px_f32(s, em));
    Some(length(min)?.max(length(value)?.min(length(max)?)))
}

fn definite(length: Length) -> Option<DefiniteLength> {
    match length {
        Length::Definite(length) => Some(length),
        Length::Auto => None,
    }
}

fn definite_to_px(len: Option<DefiniteLength>, em: f32) -> Option<f32> {
    match len? {
        DefiniteLength::Absolute(AbsoluteLength::Pixels(p)) => Some(f32::from(p)),
        DefiniteLength::Absolute(AbsoluteLength::Rems(r)) => Some(r.0 * em),
        DefiniteLength::Fraction(_) => None,
    }
}

fn strip_calc(s: &str) -> Option<&str> {
    let lower_prefix = s.get(..5)?;
    if lower_prefix.eq_ignore_ascii_case("calc(") && s.ends_with(')') {
        Some(s[5..s.len() - 1].trim())
    } else {
        None
    }
}

fn eval_calc(expr: &str, em: f32) -> Option<DefiniteLength> {
    let tokens: Vec<&str> = expr.split_whitespace().collect();
    if tokens.len() == 1 {
        return parse_term(tokens[0], em);
    }
    if tokens.len() == 3 {
        let op = tokens[1];
        if let (Some(a), Some(b)) = (parse_px_f32(tokens[0], em), parse_px_f32(tokens[2], em)) {
            let res = match op {
                "+" => a + b,
                "-" => a - b,
                "*" => a * b,
                "/" if b.abs() > 1e-6 => a / b,
                _ => return None,
            };
            return Some(DefiniteLength::Absolute(AbsoluteLength::Pixels(px(
                bounded_px(res),
            ))));
        }
        if let (Some(a), Some(b)) = (
            tokens[0].strip_suffix('%').and_then(number),
            tokens[2].strip_suffix('%').and_then(number),
        ) {
            let res = match op {
                "+" => a + b,
                "-" => a - b,
                _ => return None,
            };
            return Some(DefiniteLength::Fraction(bounded_fraction(res)));
        }
        if let Some(a) = tokens[0].strip_suffix('%').and_then(number) {
            return Some(DefiniteLength::Fraction(bounded_fraction(a)));
        }
    }
    None
}

fn parse_radius_value(raw: &str, em: f32) -> Option<AbsoluteLength> {
    let s = raw.trim();
    if let Some(pct) = s.strip_suffix('%') {
        let n = number(pct)?;
        return if n >= 49.0 {
            Some(px(9999.0).into())
        } else {
            unsigned(Some(px(n * 0.5).into()))
        };
    }
    unsigned(parse_absolute(s, em))
}

fn expand_four<T: Copy>(vals: &[T]) -> Option<[T; 4]> {
    match vals {
        [a] => Some([*a, *a, *a, *a]),
        [v, h] => Some([*v, *h, *v, *h]),
        [t, h, b] => Some([*t, *h, *b, *h]),
        [t, r, b, l, ..] => Some([*t, *r, *b, *l]),
        [] => None,
    }
}

fn parse_tokens<T: Copy>(val: &str, em: f32, parse: fn(&str, f32) -> Option<T>) -> Vec<T> {
    split_whitespace_preserving_parens(val)
        .into_iter()
        .filter_map(|t| parse(t, em))
        .collect()
}

fn parse_four<T: Copy>(val: &str, em: f32, parse: fn(&str, f32) -> Option<T>) -> Option<[T; 4]> {
    expand_four(&parse_tokens(val, em, parse))
}

fn parse_two<T: Copy>(val: &str, em: f32, parse: fn(&str, f32) -> Option<T>) -> Option<[T; 2]> {
    match parse_tokens(val, em, parse).as_slice() {
        [a] => Some([*a, *a]),
        [a, b, ..] => Some([*a, *b]),
        [] => None,
    }
}

fn track_count(raw: &str, clamped: &mut bool) -> Option<u16> {
    let count = raw.trim().parse::<u64>().ok().filter(|n| *n > 0)?;
    *clamped |= count > u64::from(MAX_GRID_TRACKS);
    Some(count.min(u64::from(MAX_GRID_TRACKS)) as u16)
}

fn parse_grid_columns(val: &str, em: f32, clamped: &mut bool) -> Option<GridColumns> {
    let s = val.trim();
    if s.eq_ignore_ascii_case("none") {
        return None;
    }
    let lower = s.to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("repeat(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts = split_top_level_commas(inner);
        if parts.len() == 2 {
            let count = parts[0].trim();
            let track = parts[1].trim();
            if count == "auto-fit" || count == "auto-fill" {
                let min_px = extract_minmax_min(track, em).unwrap_or(180.0);
                return Some(if count == "auto-fit" {
                    GridColumns::AutoFit { min_px }
                } else {
                    GridColumns::AutoFill { min_px }
                });
            }
            if let Some(n) = track_count(count, clamped) {
                return Some(GridColumns::Equal(n));
            }
        }
    }
    let tokens = split_whitespace_preserving_parens(s);
    if tokens.is_empty() {
        return None;
    }
    let most = usize::from(MAX_GRID_TRACKS);
    let mut tracks = Vec::new();
    for tok in tokens {
        if tracks.len() >= most {
            *clamped = true;
            break;
        }
        let tl = tok.to_ascii_lowercase();
        if let Some(inner) = tl.strip_prefix("repeat(").and_then(|r| r.strip_suffix(')')) {
            let parts = split_top_level_commas(inner);
            if parts.len() == 2
                && let Some(n) = track_count(parts[0], clamped)
            {
                let room = most - tracks.len();
                *clamped |= usize::from(n) > room;
                let tr = parse_single_track(parts[1].trim(), em);
                tracks.extend(std::iter::repeat_n(tr, usize::from(n).min(room)));
                continue;
            }
        }
        tracks.push(parse_single_track(tok, em));
    }
    let all_equal_fr = tracks
        .first()
        .and_then(|t| match t {
            GridTrack::Fr(v) => Some(*v),
            _ => None,
        })
        .is_some_and(|first| {
            tracks
                .iter()
                .all(|t| matches!(t, GridTrack::Fr(v) if (v - first).abs() < 1e-3))
        });
    if all_equal_fr {
        Some(GridColumns::Equal(tracks.len() as u16))
    } else {
        Some(GridColumns::Tracks(tracks))
    }
}

fn extract_minmax_min(track: &str, em: f32) -> Option<f32> {
    if let Some(inner) = track
        .strip_prefix("minmax(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts = split_top_level_commas(inner);
        if let Some(first) = parts.first() {
            return parse_px_f32(first.trim(), em);
        }
    }
    parse_px_f32(track, em)
}

fn parse_single_track(tok: &str, em: f32) -> GridTrack {
    let t = tok.trim();
    if let Some(inner) = t
        .to_ascii_lowercase()
        .strip_prefix("minmax(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts = split_top_level_commas(inner);
        if let Some(max_part) = parts.get(1) {
            return parse_track_size(max_part, em);
        }
    }
    parse_track_size(t, em)
}

fn parse_track_size(tok: &str, em: f32) -> GridTrack {
    let t = tok.trim();
    if let Some(fr) = t.strip_suffix("fr").and_then(number) {
        return GridTrack::Fr(fr.clamp(0.1, MAX_FACTOR));
    }
    if let Some(pct) = t.strip_suffix('%').and_then(number) {
        return GridTrack::Percent(pct / 100.0);
    }
    if let Some(p) = parse_px_f32(t, em) {
        return GridTrack::Px(p.max(0.0));
    }
    GridTrack::Auto
}

fn parse_grid_row_count(val: &str, clamped: &mut bool) -> Option<u16> {
    let lower = val.trim().to_ascii_lowercase();
    if let Some(inner) = lower
        .strip_prefix("repeat(")
        .and_then(|r| r.strip_suffix(')'))
    {
        let parts = split_top_level_commas(inner);
        if let Some(n) = parts.first().and_then(|s| track_count(s, clamped)) {
            return Some(n);
        }
    }
    let count = split_whitespace_preserving_parens(val).len();
    track_count(&count.to_string(), clamped)
}

fn parse_grid_line_range(val: &str, clamped: &mut bool) -> Option<Range<GridPlacement>> {
    let mut parse_one = |s: &str| -> GridPlacement {
        let t = s.trim().to_ascii_lowercase();
        if let Some(rest) = t.strip_prefix("span")
            && let Some(n) = track_count(rest, clamped)
        {
            return GridPlacement::Span(n);
        }
        if let Ok(line) = t.parse::<i64>() {
            let last = i64::from(MAX_GRID_TRACKS) + 1;
            *clamped |= line.unsigned_abs() > last as u64;
            return GridPlacement::Line(line.clamp(-last, last) as i16);
        }
        GridPlacement::Auto
    };
    if let Some((start, end)) = val.split_once('/') {
        let s = parse_one(start);
        let e = parse_one(end);
        Some(s..e)
    } else {
        let p = parse_one(val);
        match p {
            GridPlacement::Span(n) => Some(GridPlacement::Auto..GridPlacement::Span(n)),
            GridPlacement::Line(l) => Some(GridPlacement::Line(l)..GridPlacement::Auto),
            GridPlacement::Auto => None,
        }
    }
}

fn parse_linear_gradient(
    val: &str,
    current: Hsla,
    dark: bool,
    em: f32,
) -> Option<(Background, Option<StopGradient>)> {
    let lower = val.to_ascii_lowercase();
    let open = lower.find("linear-gradient(")?;
    let rest = &val[open + "linear-gradient(".len()..];
    let mut depth = 1u32;
    let mut close = None;
    for (i, ch) in rest.char_indices() {
        match ch {
            '(' => depth += 1,
            ')' => {
                depth -= 1;
                if depth == 0 {
                    close = Some(i);
                    break;
                }
            }
            _ => {}
        }
    }
    let inner = &rest[..close?];
    let parts = split_top_level_commas(inner);
    if parts.len() < 2 {
        return None;
    }

    let mut angle = 180.0f32; // CSS default: `to bottom`
    let mut start_idx = 0usize;
    if let Some(dir) = parse_gradient_direction(parts[0]) {
        angle = dir;
        start_idx = 1;
    }

    let mut stops: Vec<_> = parts[start_idx..]
        .iter()
        .take(MAX_GRADIENT_STOPS)
        .filter_map(|part| parse_gradient_stop(part, current, dark, em))
        .collect();
    if stops.len() < 2 {
        return None;
    }
    for index in 0..stops.len() {
        if stops[index].0.a <= 0.0 {
            let beside = [index.checked_sub(1), Some(index + 1)]
                .into_iter()
                .flatten()
                .filter_map(|other| stops.get(other))
                .find(|other| other.0.a > 0.0)
                .map(|other| other.0);
            if let Some(beside) = beside {
                stops[index].0 = beside.alpha(0.0);
            }
        }
    }
    let count = stops.len();
    let start = GradientPosition::default();
    let end = GradientPosition {
        fraction: 1.0,
        pixels: 0.0,
    };
    stops[0].1.get_or_insert(start);
    stops[count - 1].1.get_or_insert(end);
    let background = linear_gradient(
        angle,
        linear_color_stop(stops[0].0, stops[0].1.unwrap_or(start).fraction),
        linear_color_stop(
            stops[count - 1].0,
            stops[count - 1].1.unwrap_or(end).fraction,
        ),
    );
    let quarter = (angle / 90.0).round();
    if (angle - quarter * 90.0).abs() > 0.5 {
        return Some((background, None));
    }
    let quarter = quarter.rem_euclid(4.0) as u8;
    let horizontal = matches!(quarter, 1 | 3);
    let tail = &rest[close? + 1..];
    let tile = tail
        .split_once('/')
        .and_then(|(_, size)| {
            let repeat = if horizontal { "repeat-x" } else { "repeat-y" };
            if !size
                .split_whitespace()
                .any(|w| w == repeat || w == "repeat")
            {
                return None;
            }
            let extent = size.split_whitespace().nth(usize::from(!horizontal))?;
            number(extent.strip_suffix('%')?).map(|pct| (pct / 100.0).clamp(1.0 / 256.0, 1.0))
        })
        .unwrap_or(1.0);
    if count == 2
        && tile == 1.0
        && stops
            .iter()
            .all(|(_, at)| at.is_none_or(|at| at.pixels == 0.))
    {
        return Some((background, None));
    }
    let mut placed = Vec::with_capacity(count);
    let mut previous = 0;
    let mut before = stops[0].1.unwrap_or(start);
    placed.push((stops[0].0, before));
    for (index, &(color, position)) in stops.iter().enumerate().skip(1) {
        let Some(at) = position else { continue };
        for (step, &(middle, _)) in stops[previous + 1..index].iter().enumerate() {
            let t = (step + 1) as f32 / (index - previous) as f32;
            placed.push((
                middle,
                GradientPosition {
                    fraction: before.fraction + (at.fraction - before.fraction) * t,
                    pixels: before.pixels + (at.pixels - before.pixels) * t,
                },
            ));
        }
        placed.push((color, at));
        previous = index;
        before = at;
    }
    if matches!(quarter, 0 | 3) {
        placed.reverse();
        for (_, at) in &mut placed {
            at.fraction = 1.0 - at.fraction;
            at.pixels = -at.pixels;
        }
    }
    Some((
        background,
        Some(StopGradient {
            horizontal,
            tile,
            stops: placed,
        }),
    ))
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct Translation {
    pixels: gpui::Point<Pixels>,
    fraction: gpui::Point<f32>,
}

impl Translation {
    pub(super) fn apply(self, child: AnyElement) -> AnyElement {
        if self == Self::default() {
            return child;
        }
        crate::motion::wrap_prepaint(None, child, move |_, bounds, child, window, cx| {
            let offset = self.pixels
                + point(
                    bounds.size.width * self.fraction.x,
                    bounds.size.height * self.fraction.y,
                );
            window.with_element_offset(offset, |window| {
                child.as_mut().unwrap().prepaint(window, cx)
            });
        })
    }
}

fn parse_translate(val: &str, em: f32) -> Translation {
    let lower = val.to_ascii_lowercase();
    let mut moved = Translation::default();
    let mut rest = lower.as_str();
    while let Some(open) = rest.find('(') {
        let name = rest[..open].trim();
        let Some(close) = rest[open..].find(')') else {
            break;
        };
        let mut args = rest[open + 1..open + close].split(',');
        let mut shift = |pixels: &mut Pixels, fraction: &mut f32| match args
            .next()
            .and_then(|arg| parse_definite(arg, em))
        {
            Some(DefiniteLength::Fraction(share)) => *fraction += share,
            Some(DefiniteLength::Absolute(length)) => *pixels += length.to_pixels(px(BASE_FONT_PX)),
            None => {}
        };
        if matches!(name, "translate" | "translatex") {
            shift(&mut moved.pixels.x, &mut moved.fraction.x);
        }
        if matches!(name, "translate" | "translatey") {
            shift(&mut moved.pixels.y, &mut moved.fraction.y);
        }
        rest = &rest[open + close + 1..];
    }
    moved
}

fn parse_gradient_direction(raw: &str) -> Option<f32> {
    let s = raw.trim().to_ascii_lowercase();
    if let Some(deg) = s.strip_suffix("deg") {
        return number(deg).map(|d| d.rem_euclid(360.0));
    }
    if let Some(turn) = s.strip_suffix("turn") {
        return number(turn).map(|t| (t * 360.0).rem_euclid(360.0));
    }
    if let Some(dir) = s.strip_prefix("to ") {
        let (mut x, mut y) = (0i8, 0i8);
        for word in dir.split_whitespace() {
            match word {
                "top" => y = -1,
                "bottom" => y = 1,
                "left" => x = -1,
                "right" => x = 1,
                _ => return None,
            }
        }
        return [
            ((0, -1), 0.0),
            ((1, -1), 45.0),
            ((1, 0), 90.0),
            ((1, 1), 135.0),
            ((0, 1), 180.0),
            ((-1, 1), 225.0),
            ((-1, 0), 270.0),
            ((-1, -1), 315.0),
        ]
        .into_iter()
        .find_map(|(k, deg)| (k == (x, y)).then_some(deg));
    }
    None
}

fn parse_gradient_stop(
    raw: &str,
    current: Hsla,
    dark: bool,
    em: f32,
) -> Option<(Hsla, Option<GradientPosition>)> {
    let tokens = split_whitespace_preserving_parens(raw.trim());
    let color = parse_color_for_mode(tokens.first()?, dark, current)?;
    let position = tokens.get(1).and_then(|token| {
        let mut terms = strip_calc(token).unwrap_or(token).split_whitespace();
        let first = terms.next()?;
        if let Some(percent) = first.strip_suffix('%').and_then(number) {
            let pixels = match terms.next() {
                Some("+") => parse_px_f32(terms.next()?, em)?,
                Some("-") => -parse_px_f32(terms.next()?, em)?,
                _ => 0.0,
            };
            Some(GradientPosition {
                fraction: (percent / 100.0).clamp(0.0, 1.0),
                pixels,
            })
        } else {
            Some(GradientPosition {
                fraction: 0.0,
                pixels: parse_px_f32(first, em)?,
            })
        }
    });
    Some((color, position))
}

fn parse_box_shadows(val: &str, em: f32, current: Hsla, dark: bool) -> Vec<BoxShadow> {
    split_top_level_commas(val)
        .into_iter()
        .filter_map(|part| {
            let mut inset = false;
            let mut nums = Vec::new();
            let mut color = None;
            for tok in split_whitespace_preserving_parens(part) {
                if tok.eq_ignore_ascii_case("inset") {
                    inset = true;
                } else if let Some(p) = parse_px_f32(tok, em) {
                    nums.push(p);
                } else if let Some(c) = parse_color_for_mode(tok, dark, current) {
                    color = Some(c);
                }
            }
            if nums.len() < 2 {
                return None;
            }
            Some(BoxShadow {
                color: color.unwrap_or_else(|| Hsla::black().opacity(0.15)),
                offset: point(px(nums[0]), px(nums[1])),
                blur_radius: px(nums.get(2).copied().unwrap_or(0.0).max(0.0)),
                spread_radius: px(nums.get(3).copied().unwrap_or(0.0)),
                inset,
            })
        })
        .collect()
}

fn parse_css_string(val: &str) -> Option<String> {
    let s = val.trim();
    if s.eq_ignore_ascii_case("none") || s.eq_ignore_ascii_case("normal") {
        return None;
    }
    if ((s.starts_with('"') && s.ends_with('"')) || (s.starts_with('\'') && s.ends_with('\'')))
        && s.len() >= 2
    {
        return Some(unescape_css_string(&s[1..s.len() - 1]));
    }
    None
}

fn unescape_css_string(s: &str) -> String {
    if !s.contains('\\') {
        return s.to_string();
    }
    let mut out = String::with_capacity(s.len());
    let mut chars = s.chars().peekable();
    while let Some(ch) = chars.next() {
        if ch == '\\' {
            let mut hex = String::new();
            while hex.len() < 6 && chars.peek().is_some_and(|c| c.is_ascii_hexdigit()) {
                hex.push(chars.next().unwrap());
            }
            if !hex.is_empty() {
                if let Ok(code) = u32::from_str_radix(&hex, 16)
                    && let Some(c) = char::from_u32(code)
                {
                    out.push(c);
                }
                if chars.peek().is_some_and(|c| c.is_ascii_whitespace()) {
                    chars.next();
                }
            } else if let Some(next) = chars.next() {
                out.push(next);
            }
        } else {
            out.push(ch);
        }
    }
    out
}
