use crate::dsl::DbgExt as _;
use crate::sizing::Sizable as _;
use crate::theme::ActiveTheme as _;
use crate::typography::TextRole as _;
use crate::widgets::Popover;
use crate::widgets::button::{Button, ButtonVariants as _};
use gpui::{
    App, BoxShadow, Div, ElementId, Hsla, InteractiveElement, IntoElement, ParentElement as _,
    Pixels, Rgba, Role, SharedString, Stateful, StatefulInteractiveElement as _, Styled, div,
    linear_color_stop, linear_gradient, prelude::FluentBuilder as _, px,
};
use gpui_base::{StyledExt as _, Toolbar, h_flex, v_flex};

pub(crate) mod event_card;

pub(crate) const CHAT_ACTION_ROW_HEIGHT: f32 = 24.;
pub(crate) const CHAT_CONTENT_MAX_WIDTH: f32 = 680.;
pub(crate) const CHAT_CONTENT_MIN_PADDING: f32 = 24.;
pub(crate) const PANEL_CONTENT_MIN_WIDTH: f32 = 320.;
pub(crate) const CHAT_RAIL_NARROWEST: f32 = 220.;
pub(crate) const CHAT_RAIL_WIDEST: f32 = 300.;
pub(crate) const CHAT_RAIL_GAP: f32 = 16.;
pub(crate) const CHAT_RAIL_EDGE: f32 = 16.;
pub(crate) const CHAT_SIDE_GRIP: f32 = 12.;
pub(crate) const COMPACT_PAGE_INSET: f32 = 16.;
pub(crate) const LIST_ROW_MIN_HEIGHT: f32 = 56.;
pub(crate) const CARD_INSET: f32 = 12.;
pub(crate) const TOUCH_TARGET: f32 = 44.;
pub(crate) const TOUCH_ROW_ACTION_WIDTH: f32 = 30.;
pub(crate) const HOVER: std::time::Duration = std::time::Duration::from_millis(200);
pub(crate) const NUMBER_INPUT_WIDTH: f32 = 96.;

pub(crate) fn input_height(compact: bool) -> f32 {
    if compact { TOUCH_TARGET } else { 32. }
}

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Hsla {
    Rgba {
        r: r as f32 / 255.,
        g: g as f32 / 255.,
        b: b as f32 / 255.,
        a: a as f32 / 255.,
    }
    .into()
}

pub fn canvas(cx: &App) -> Hsla {
    if !crate::device::DevicePreferences::glass_effect(cx) {
        return opaque_canvas(cx);
    }
    #[cfg(target_os = "macos")]
    if crate::macos_backdrop::installed(cx) {
        return gpui::transparent_black();
    }
    cx.theme().background
}

pub fn opaque_canvas(cx: &App) -> Hsla {
    Hsla {
        a: 1.,
        ..cx.theme().background
    }
}

pub fn content_surface(cx: &App) -> Hsla {
    paper(cx.theme())
}

fn paper(theme: &crate::theme::Theme) -> Hsla {
    theme.by_mode(rgba(0xFD, 0xFD, 0xFB, 0xF2), rgba(0x1B, 0x1E, 0x24, 0xF0))
}

pub fn radius_overlay(cx: &App) -> Pixels {
    cx.theme().tokens.radius.lg
}
pub fn radius_card(cx: &App) -> Pixels {
    cx.theme().tokens.radius.md
}
pub fn radius_input(cx: &App) -> Pixels {
    cx.theme().tokens.radius.md
}
pub fn radius_button(cx: &App) -> Pixels {
    cx.theme().tokens.radius.md
}
pub fn radius_chip(cx: &App) -> Pixels {
    cx.theme().tokens.radius.sm
}
pub fn radius_composer(compact: bool) -> Pixels {
    px(if compact { 22. } else { 20. })
}
pub fn radius_user_bubble() -> Pixels {
    px(18.)
}
pub(crate) fn user_bubble_padding(compact: bool) -> (Pixels, Pixels) {
    if compact {
        (px(9.), px(14.))
    } else {
        (px(10.), px(16.))
    }
}
pub(crate) fn user_bubble_fill(cx: &App) -> Hsla {
    cx.theme().foreground.opacity(0.06)
}
pub fn radius_overlay_sheet(cx: &App) -> Pixels {
    cx.theme().tokens.radius.xl
}

pub fn overlay_popover(id: impl Into<ElementId>, cx: &App) -> Popover {
    Popover::new(id)
        .rounded(radius_overlay(cx))
        .shadow(overlay_shadow(cx))
}

fn shadow_ink(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.by_mode(theme.foreground, gpui::black())
}

fn overlay_shadow(cx: &App) -> Vec<BoxShadow> {
    let ink = shadow_ink(cx);
    vec![
        BoxShadow::new(px(0.), px(1.), ink.opacity(0.06)).blur_radius(px(2.)),
        BoxShadow::new(px(0.), px(16.), ink.opacity(0.22))
            .blur_radius(px(40.))
            .spread_radius(px(-12.)),
    ]
}

pub(crate) fn composer_shadow(focus: f32, cx: &App) -> Vec<BoxShadow> {
    let theme = cx.theme();
    let lift = theme.by_mode(theme.foreground.opacity(0.24), gpui::black().opacity(0.5));
    vec![
        BoxShadow::new(
            px(0.),
            px(1.),
            theme.by_mode(theme.foreground.opacity(0.05), gpui::black().opacity(0.25)),
        )
        .blur_radius(px(2.)),
        BoxShadow::new(px(0.), px(12.), lift.opacity(focus))
            .blur_radius(px(30.))
            .spread_radius(px(-12.)),
    ]
}

pub(crate) fn field_lift(focus: f32, cx: &App) -> BoxShadow {
    let theme = cx.theme();
    let lift = theme.by_mode(theme.foreground.opacity(0.18), gpui::black().opacity(0.375));
    BoxShadow::new(px(0.), px(6.), lift.opacity(focus))
        .blur_radius(px(16.))
        .spread_radius(px(-8.))
}

pub(crate) fn field_border(focused: bool, cx: &App) -> Hsla {
    let theme = cx.theme();
    if focused {
        theme.foreground.opacity(0.22)
    } else {
        theme.input
    }
}

pub fn faded_hairline(cx: &App) -> impl IntoElement {
    let color = cx.theme().border;
    let clear = color.opacity(0.);
    crate::kids!(
        div().w_full().h(px(1.)).flex(),
        div().flex_1().h_full().bg(linear_gradient(
            90.,
            linear_color_stop(color, 1.),
            linear_color_stop(clear, 0.),
        )),
        div().flex_1().h_full().bg(linear_gradient(
            90.,
            linear_color_stop(clear, 1.),
            linear_color_stop(color, 0.),
        ))
    )
}

pub fn overlay_contour<E: Styled>(el: E, cx: &App) -> Raised<E> {
    raised(
        el.bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow(overlay_shadow(cx)),
    )
}

pub const SHEET_GRABBER_HEIGHT: f32 = 16.;
pub const SHEET_TITLE_HEIGHT: f32 = 48.;

pub fn sheet_contour<E: Styled>(el: E, cx: &App) -> Raised<E> {
    raised(sheet_chrome(el, cx))
}

pub(crate) fn sheet_chrome<E: Styled>(el: E, cx: &App) -> E {
    el.rounded_t(radius_overlay_sheet(cx))
        .bg(cx.theme().popover)
        .border_t_1()
        .border_color(cx.theme().border)
        .shadow_xl()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

pub fn floating_panel<E: Styled>(el: E, side: Side, cx: &App) -> Raised<E> {
    let el = raised(el).bg(cx.theme().popover).shadow_lg();
    match side {
        Side::Left => el.border_r_1(),
        Side::Right => el.border_l_1(),
    }
    .border_color(cx.theme().border)
}

pub fn lifting_panel<E: Styled>(el: E, side: Side, lift: f32, cx: &App) -> Raised<E> {
    let mut el = floating_panel(el, side, cx);
    let style = el.style();
    style.box_shadow = style
        .box_shadow
        .take()
        .filter(|_| lift > 0.)
        .map(|shadows| {
            shadows
                .into_iter()
                .map(|mut shadow| {
                    shadow.color.a *= lift;
                    shadow
                })
                .collect()
        });
    let docked = opaque_canvas(cx).blend(content_surface(cx));
    el.bg(docked.blend(cx.theme().popover.opacity(lift)))
}

pub fn card(cx: &App) -> Div {
    let spacing = &cx.theme().tokens.spacing;
    v_flex()
        .rounded(radius_card(cx))
        .px(px(CARD_INSET))
        .py(spacing.sm)
        .gap(spacing.sm)
        .bg(cx.theme().muted)
}

pub fn card_secondary(cx: &App) -> Div {
    card(cx).bg(cx.theme().secondary)
}

pub fn card_raised(cx: &App) -> Raised<Div> {
    raised(
        card(cx)
            .bg(cx.theme().popover)
            .border_1()
            .border_color(cx.theme().border)
            .shadow_sm(),
    )
}

/// `surface`, raised off what it lies on by its drop shadows: while it is
/// drawn faint, by its own opacity or a fade it is painted under
/// ([`crate::motion::faded`]), its shadows are drawn only around it, as a
/// box shadow is drawn outside its border box; at rest, as GPUI draws them.
///
/// Gap: GPUI draws an element's drop shadow under it as well as around it,
/// and fades an element by fading each thing it paints rather than the
/// element as one. A raised surface fading in or out would show its own
/// shadow through its fill, darker than both what it lies on and the
/// surface. A rounded corner leaves part of its square uncovered, where the
/// shadow shows around the surface too, so the shadow is still drawn under
/// those squares. Remove this once GPUI draws a drop shadow only outside its
/// element, or fades an element as one.
pub fn raised<E: Styled>(surface: E) -> Raised<E> {
    Raised {
        inner: Some(surface),
        see_through: false,
    }
}

pub struct Raised<E> {
    inner: Option<E>,
    see_through: bool,
}

impl<E> Raised<E> {
    pub(crate) fn see_through(mut self) -> Self {
        self.see_through = true;
        self
    }

    fn inner(&mut self) -> &mut E {
        self.inner
            .as_mut()
            .expect("a raised surface is laid out once")
    }
}

pub struct RaisedLayout {
    surface: gpui::AnyElement,
    shadows: Vec<BoxShadow>,
    corners: gpui::CornersRefinement<gpui::AbsoluteLength>,
    opacity: f32,
}

fn around(
    bounds: gpui::Bounds<Pixels>,
    radii: gpui::Corners<Pixels>,
    shadow: &BoxShadow,
    scale: f32,
) -> Option<Vec<gpui::Bounds<Pixels>>> {
    let snap = |value: Pixels, up: bool| {
        let device = f32::from(value) * scale;
        px(if up { device.ceil() } else { device.floor() } / scale)
    };
    let (left, top) = (snap(bounds.left(), true), snap(bounds.top(), true));
    let (right, bottom) = (snap(bounds.right(), false), snap(bounds.bottom(), false));
    if right <= left || bottom <= top {
        return None;
    }
    let pixel = px(1. / scale);
    let inward = |inset: Pixels| {
        if inset < px(0.) {
            px(0.)
        } else {
            snap(inset, true) + pixel
        }
    };
    let (offset, spread) = (shadow.offset, shadow.spread_radius);
    let most = ((right - left) / 2.).min((bottom - top) / 2.);
    let band_top = inward(offset.y - spread).min(most);
    let band_bottom = inward(-offset.y - spread).min(most);
    let band_left = inward(offset.x - spread).min(most);
    let band_right = inward(-offset.x - spread).min(most);
    let reach =
        shadow.blur_radius * 3. + spread.max(px(0.)) + offset.x.abs() + offset.y.abs() + px(1.);
    let (outer_left, outer_top) = (left - reach, top - reach);
    let (outer_right, outer_bottom) = (right + reach, bottom + reach);
    let (inner_top, inner_bottom) = (top + band_top, bottom - band_bottom);
    let (inner_left, inner_right) = (left + band_left, right - band_right);
    let corner = |radius: Pixels| snap(radius.min(most), true);
    let rect = |left: Pixels, top: Pixels, right: Pixels, bottom: Pixels| {
        (right > left && bottom > top)
            .then(|| gpui::Bounds::from_corners(gpui::point(left, top), gpui::point(right, bottom)))
    };
    let (top_left, top_right) = (corner(radii.top_left), corner(radii.top_right));
    let (bottom_left, bottom_right) = (corner(radii.bottom_left), corner(radii.bottom_right));
    Some(
        [
            rect(outer_left, outer_top, outer_right, inner_top),
            rect(outer_left, inner_bottom, outer_right, outer_bottom),
            rect(outer_left, inner_top, inner_left, inner_bottom),
            rect(inner_right, inner_top, outer_right, inner_bottom),
            rect(inner_left, inner_top, left + top_left, top + top_left),
            rect(right - top_right, inner_top, inner_right, top + top_right),
            rect(
                inner_left,
                bottom - bottom_left,
                left + bottom_left,
                inner_bottom,
            ),
            rect(
                right - bottom_right,
                bottom - bottom_right,
                inner_right,
                inner_bottom,
            ),
        ]
        .into_iter()
        .flatten()
        .collect(),
    )
}

impl<E: IntoElement + Styled + 'static> gpui::Element for Raised<E> {
    crate::element_head!(RaisedLayout, ());

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, RaisedLayout) {
        let mut inner = self
            .inner
            .take()
            .expect("a raised surface is laid out once");
        let style = inner.style();
        let shadows = style.box_shadow.take().unwrap_or_default();
        let corners = style.corner_radii.clone();
        let opacity = style.opacity.unwrap_or(1.);
        let mut surface = inner.into_any_element();
        let layout = surface.request_layout(window, cx);
        (
            layout,
            RaisedLayout {
                surface,
                shadows,
                corners,
                opacity,
            },
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<Pixels>,
        layout: &mut RaisedLayout,
        window: &mut gpui::Window,
        cx: &mut App,
    ) {
        layout.surface.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        layout: &mut RaisedLayout,
        _: &mut (),
        window: &mut gpui::Window,
        cx: &mut App,
    ) {
        if !layout.shadows.is_empty() {
            let rem = window.rem_size();
            let most = bounds.size.width.min(bounds.size.height) / 2.;
            let radius = |corner: Option<gpui::AbsoluteLength>| {
                corner
                    .map_or(px(0.), |corner| corner.to_pixels(rem))
                    .min(most)
            };
            let corners = &layout.corners;
            let radii = gpui::Corners {
                top_left: radius(corners.top_left),
                top_right: radius(corners.top_right),
                bottom_right: radius(corners.bottom_right),
                bottom_left: radius(corners.bottom_left),
            };
            let opacity = layout.opacity;
            let shadows: Vec<BoxShadow> = layout
                .shadows
                .iter()
                .cloned()
                .map(|mut shadow| {
                    shadow.color.a *= opacity;
                    shadow
                })
                .collect();
            let faint = self.see_through || opacity * crate::motion::faded::opacity() < 1.;
            let scale = window.scale_factor();
            for shadow in &shadows {
                let shadow = std::slice::from_ref(shadow);
                match around(bounds, radii, &shadow[0], scale).filter(|_| faint) {
                    Some(regions) => {
                        for region in regions {
                            window.with_content_mask(
                                Some(gpui::ContentMask { bounds: region }),
                                |window| window.paint_drop_shadows(bounds, radii, shadow),
                            );
                        }
                    }
                    None => window.paint_drop_shadows(bounds, radii, shadow),
                }
            }
        }
        crate::motion::faded::within(layout.opacity, || layout.surface.paint(window, cx));
    }
}

impl<E: Styled> Styled for Raised<E> {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.inner().style()
    }
}

impl<E: InteractiveElement> InteractiveElement for Raised<E> {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.inner().interactivity()
    }
}

impl<E: gpui::StatefulInteractiveElement> gpui::StatefulInteractiveElement for Raised<E> {}

impl<E: gpui::ParentElement> gpui::ParentElement for Raised<E> {
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
        self.inner().extend(elements);
    }
}

pub fn card_header_row(cx: &App) -> Div {
    h_flex()
        .w_full()
        .h(px(bar_height(Bar::Section, false)))
        .px(px(CARD_INSET))
        .gap(cx.theme().tokens.spacing.sm)
        .items_center()
}

pub fn notice(tone: StatusTone, cx: &App) -> Div {
    h_flex()
        .w_full()
        .rounded(radius_card(cx))
        .px(px(CARD_INSET))
        .py(px(10.))
        .gap(cx.theme().tokens.spacing.sm)
        .bg(tone.subtle(cx))
        .border_1()
        .border_color(tone.border(cx))
}

pub fn empty_row(text: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .w_full()
        .px(px(CARD_INSET))
        .py(cx.theme().tokens.spacing.lg)
        .text_secondary(false, cx)
        .child(text.into())
}

pub fn section_gap(cx: &App) -> Pixels {
    cx.theme().tokens.spacing.xl
}

pub fn section(label: Option<SharedString>, cx: &App) -> Div {
    v_flex()
        .w_full()
        .gap(cx.theme().tokens.spacing.md)
        .when_some(label, |section, label| {
            section.child(crate::typography::caption(
                crate::widgets::fade_text(label),
                cx,
            ))
        })
}

pub fn row_hairline(indent: Pixels, cx: &App) -> Div {
    div()
        .w_full()
        .pl(indent)
        .child(div().w_full().h(px(1.)).bg(cx.theme().border.opacity(0.6)))
}

pub fn group(cx: &App) -> Raised<Div> {
    crate::dsl::StyledUiExt::border_box(
        raised(v_flex()).w_full(),
        radius_card(cx),
        cx.theme().border,
    )
    .bg(cx.theme().popover)
    .shadow_md()
    .overflow_hidden()
}

pub fn grouped(rows: Vec<gpui::AnyElement>, cx: &App) -> Raised<Div> {
    let mut group = group(cx);
    let last = rows.len().saturating_sub(1);
    for (index, row) in rows.into_iter().enumerate() {
        group = group.child(row);
        if index != last {
            group = group.child(row_hairline(px(CARD_INSET), cx));
        }
    }
    group
}

pub fn group_row(cx: &App) -> Div {
    h_flex()
        .w_full()
        .min_h(px(TOUCH_TARGET))
        .px(px(CARD_INSET))
        .py(px(10.))
        .gap(cx.theme().tokens.spacing.md)
        .items_center()
}

pub fn group_row_stacked(cx: &App) -> Div {
    v_flex()
        .w_full()
        .min_h(px(TOUCH_TARGET))
        .px(px(CARD_INSET))
        .py(px(10.))
        .gap(cx.theme().tokens.spacing.sm)
        .items_start()
}

pub fn group_caption(label: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .pl(px(CARD_INSET))
        .pb(cx.theme().tokens.spacing.sm)
        .text_caption(cx)
        .child(crate::widgets::fade_text(label.into()))
}

pub fn list_row(id: impl Into<ElementId>, label: SharedString, cx: &App) -> Clickable<Div> {
    accessible_clickable(gpui_base::h_flex(), id, Role::Button, label, cx)
        .w_full()
        .min_h(px(LIST_ROW_MIN_HEIGHT))
        .px(px(COMPACT_PAGE_INSET))
        .py(px(8.))
        .gap_3()
        .items_center()
        .cursor_pointer()
        .relative()
        .child(row_hover(px(0.), cx))
        .active(|style| style.bg(cx.theme().list_active))
}

pub fn panel_row(
    id: impl Into<ElementId>,
    label: SharedString,
    compact: bool,
    cx: &App,
) -> Clickable<Div> {
    if compact {
        return list_row(id, label, cx);
    }
    let spacing = &cx.theme().tokens.spacing;
    accessible_clickable(h_flex(), id, Role::Button, label, cx)
        .w_full()
        .min_h(px(52.))
        .px(px(CARD_INSET))
        .py(spacing.sm)
        .gap(spacing.sm)
        .items_center()
        .rounded(radius_card(cx))
        .relative()
        .child(row_hover(radius_card(cx), cx))
}

#[derive(Clone, Copy, PartialEq)]
pub enum ItemFill {
    Inert,
    Hover,
    Highlight(Hsla),
}

impl ItemFill {
    pub fn highlight(on: bool, fill: Hsla) -> Self {
        if on {
            Self::Highlight(fill)
        } else {
            Self::Hover
        }
    }
}

pub(crate) fn row_hover(radius: Pixels, cx: &App) -> crate::motion::Sampled {
    let hover = cx.theme().list_hover;
    crate::motion::hover_layer(None, hover.opacity(0.), hover, radius, HOVER.into())
}

pub fn menu_item_frame(touch: bool, fill: ItemFill, cx: &App) -> Div {
    let spacing = &cx.theme().tokens.spacing;
    let radius = px(8.);
    let hover = cx.theme().muted;
    h_flex()
        .relative()
        .gap(spacing.sm)
        .px(spacing.sm)
        .py(spacing.xs)
        .when(touch, |item| item.min_h(px(TOUCH_TARGET)))
        .rounded(radius)
        .map(|item| match fill {
            ItemFill::Inert => item,
            ItemFill::Hover => item.child(crate::motion::hover_layer(
                None,
                hover.opacity(0.),
                hover,
                radius,
                HOVER.into(),
            )),
            ItemFill::Highlight(rest) => item.child(crate::motion::hover_layer(
                None,
                rest,
                hover,
                radius,
                HOVER.into(),
            )),
        })
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Bar {
    Strip,
    Toolbar,
    Section,
}

pub fn bar_height(kind: Bar, compact: bool) -> f32 {
    match (kind, compact) {
        (Bar::Strip, _) => crate::window_caption::CAPTION_STRIP_HEIGHT,
        (Bar::Toolbar | Bar::Section, true) => TOUCH_TARGET,
        (Bar::Toolbar, false) => 40.,
        (Bar::Section, false) => 28.,
    }
}

pub fn bar(id: impl Into<ElementId>, kind: Bar, compact: bool, cx: &App) -> Toolbar {
    let spacing = &cx.theme().tokens.spacing;
    let inset = if compact {
        px(COMPACT_PAGE_INSET)
    } else {
        spacing.sm
    };
    Toolbar::new(id)
        .h_flex()
        .flex_none()
        .w_full()
        .h(px(bar_height(kind, compact)))
        .px(inset)
        .gap(spacing.xs)
}

pub fn bar_divider_below(bar: Toolbar, cx: &App) -> Toolbar {
    bar.border_b_1().border_color(cx.theme().border)
}

pub fn bar_title(title: impl Into<SharedString>, cx: &App) -> Div {
    div()
        .flex_1()
        .min_w_0()
        .overflow_hidden()
        .text_title(cx)
        .child(crate::widgets::fade_text(title.into()))
}

pub(crate) fn selectable_row_height(compact: bool) -> f32 {
    if compact { TOUCH_TARGET } else { 32. }
}

pub(crate) fn selectable_row<E>(el: E, selected: bool, compact: bool, cx: &App) -> E
where
    E: Styled + InteractiveElement + gpui::ParentElement + gpui::prelude::FluentBuilder,
{
    selectable_surface(el, selectable_row_height(compact), selected, compact, cx)
        .when(selected, |row| row.bg(cx.theme().list_active))
}

pub(crate) fn selectable_row_under_mark<E>(el: E, selected: bool, compact: bool, cx: &App) -> E
where
    E: Styled + InteractiveElement + gpui::ParentElement + gpui::prelude::FluentBuilder,
{
    selectable_surface(el, selectable_row_height(compact), selected, compact, cx)
}

pub(crate) fn selectable_row_gliding<E>(
    el: E,
    motion: &crate::motion::owned::Owned,
    key: impl Into<SharedString>,
    selected: bool,
    compact: bool,
    cx: &App,
) -> E
where
    E: Styled + InteractiveElement + gpui::ParentElement + gpui::prelude::FluentBuilder,
{
    let key = key.into();
    let (active, radius) = (cx.theme().list_active, cx.theme().tokens.radius.md);
    let fill_motion = motion.clone();
    let fill_key = format!("{key}/selected-fill");
    selectable_surface_with(
        el,
        selectable_row_height(compact),
        cx.theme().tokens.radius.md,
        selected,
        compact,
        Some((motion, key)),
        cx,
    )
    .child(crate::motion::Sampled::new(move |window, cx| {
        let fill = fill_motion.transition(
            fill_key,
            if selected { active } else { active.opacity(0.) },
            window,
            cx,
        );
        div()
            .absolute()
            .inset_0()
            .rounded(radius)
            .bg(fill)
            .into_any_element()
    }))
}

pub const fn selectable_row_two_line_height(compact: bool) -> f32 {
    if compact { 56. } else { 48. }
}

pub fn selectable_row_inset(compact: bool) -> Pixels {
    if compact { px(12.) } else { px(10.) }
}

pub fn selectable_row_two_line<E>(el: E, selected: bool, compact: bool, cx: &App) -> E
where
    E: Styled + InteractiveElement + gpui::ParentElement + gpui::prelude::FluentBuilder,
{
    selectable_surface(
        el,
        selectable_row_two_line_height(compact),
        selected,
        compact,
        cx,
    )
    .when(selected, |row| row.bg(cx.theme().list_active))
}

fn selectable_surface<E>(el: E, height: f32, selected: bool, compact: bool, cx: &App) -> E
where
    E: Styled + InteractiveElement + gpui::ParentElement + gpui::prelude::FluentBuilder,
{
    selectable_surface_with(
        el,
        height,
        cx.theme().tokens.radius.md,
        selected,
        compact,
        None,
        cx,
    )
}

pub(crate) fn selectable_row_shaped<E>(
    el: E,
    height: f32,
    radius: Pixels,
    selected: bool,
    cx: &App,
) -> E
where
    E: Styled + InteractiveElement + gpui::ParentElement + gpui::prelude::FluentBuilder,
{
    selectable_surface_with(el, height, radius, selected, false, None, cx)
}

#[allow(clippy::too_many_arguments)]
fn selectable_surface_with<E>(
    el: E,
    height: f32,
    radius: Pixels,
    selected: bool,
    compact: bool,
    owned: Option<(&crate::motion::owned::Owned, SharedString)>,
    cx: &App,
) -> E
where
    E: Styled + InteractiveElement + gpui::ParentElement + gpui::prelude::FluentBuilder,
{
    let theme = cx.theme();
    let hover = theme.list_hover;
    let gap = if compact {
        theme.tokens.spacing.sm
    } else {
        px(6.)
    };
    let inset = selectable_row_inset(compact);
    el.h(px(height))
        .relative()
        .flex()
        .items_center()
        .gap(gap)
        .px(inset)
        .rounded(radius)
        .child({
            let (rest, hover) = (
                hover.opacity(0.),
                if selected { hover.opacity(0.) } else { hover },
            );
            crate::motion::hover_layer(owned, rest, hover, radius, HOVER.into())
        })
}

pub fn list_caption(label: SharedString, compact: bool, cx: &App) -> Div {
    let spacing = &cx.theme().tokens.spacing;
    let caption = div().w_full().text_caption(cx);
    if compact {
        caption
            .px(px(COMPACT_PAGE_INSET))
            .pt(spacing.md)
            .pb(spacing.xs)
    } else {
        caption
            .h(px(bar_height(Bar::Section, false)))
            .px(spacing.md)
            .flex()
            .items_center()
    }
    .child(crate::widgets::fade_text(label))
}

pub fn brand_wordmark(cx: &App) -> impl IntoElement {
    gpui_base::h_flex().items_center().gap_2().child(
        div()
            .text_size(px(14.))
            .font_bold()
            .text_color(cx.theme().sidebar_foreground)
            .child(crate::tr!("app.name")),
    )
}

pub fn scrim(progress: f32, cx: &App) -> Hsla {
    cx.theme().by_mode(
        cx.theme().foreground.opacity(0.32 * progress),
        gpui::black().opacity(0.5 * progress),
    )
}

pub fn sheet_grabber(cx: &App) -> impl IntoElement {
    div()
        .flex_none()
        .w_full()
        .h(px(SHEET_GRABBER_HEIGHT))
        .flex()
        .items_center()
        .justify_center()
        .child(
            div()
                .w(px(36.))
                .h(px(5.))
                .rounded_full()
                .bg(cx.theme().muted_foreground.opacity(0.3)),
        )
}

pub fn empty_state(
    icon: crate::icon::Icon,
    title: impl Into<SharedString>,
    body: impl Into<SharedString>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    let (spacing, typography) = (&theme.tokens.spacing, &theme.tokens.typography);
    crate::kids!(
        v_flex()
            .flex_1()
            .min_h_0()
            .items_center()
            .justify_center()
            .gap(spacing.sm)
            .p(spacing.xl),
        icon.size(px(24.)).text_color(theme.muted_foreground),
        div()
            .max_w(px(280.))
            .text_center()
            .text_token(&typography.lg)
            .font_semibold()
            .child(title.into())
    )
    .map(|state| {
        let body = body.into();
        if body.is_empty() {
            return state;
        }
        state.child(
            div()
                .max_w(px(280.))
                .text_center()
                .text_token(&typography.sm)
                .text_color(theme.muted_foreground)
                .child(body),
        )
    })
}

pub fn toolbar_icon_button(
    id: impl Into<ElementId>,
    icon: impl Into<crate::icon::Icon>,
    tooltip: impl Into<SharedString>,
    compact: bool,
) -> Button {
    let tooltip = tooltip.into();
    let button = Button::new(id).ghost().aria_tooltip(tooltip).icon(icon);
    if compact {
        button.with_size(px(TOUCH_TARGET)).touch(true)
    } else {
        button.small().compact()
    }
}

pub fn rail_detail(content: impl IntoElement, cx: &App) -> Div {
    div().w_full().min_w_0().pl_2().child(
        div()
            .w_full()
            .min_w_0()
            .pl(px(14.))
            .py_0p5()
            .border_l_1()
            .border_color(cx.theme().border)
            .child(content),
    )
}

pub fn status_dot(color: Hsla) -> Div {
    div().flex_none().size(px(8.)).rounded_full().bg(color)
}

pub fn semantic_chip(label: impl Into<SharedString>, bg: Hsla, fg: Hsla, cx: &App) -> Div {
    chip_surface(bg, fg, cx).child(crate::widgets::fade_text(label.into()))
}

pub fn chip_surface(bg: Hsla, fg: Hsla, cx: &App) -> Div {
    let theme = cx.theme();
    gpui_base::h_flex()
        .flex_none()
        .gap(theme.tokens.spacing.xs)
        .px(theme.tokens.spacing.sm)
        .py(px(1.))
        .rounded(radius_chip(cx))
        .bg(bg)
        .text_token(&theme.tokens.typography.xs)
        .font_medium()
        .text_color(fg)
}

pub fn chip(label: impl Into<SharedString>, cx: &App) -> Div {
    semantic_chip(label, cx.theme().secondary, cx.theme().foreground, cx)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StatusTone {
    Danger,
    Warning,
    Success,
    Info,
}

impl StatusTone {
    pub fn solid(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Self::Danger => theme.danger,
            Self::Warning => theme.warning,
            Self::Success => theme.success,
            Self::Info => theme.info,
        }
    }

    pub fn foreground(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Self::Danger => theme.danger_foreground,
            Self::Warning => theme.warning_foreground,
            Self::Success => theme.success_foreground,
            Self::Info => theme.info_foreground,
        }
    }

    pub fn subtle(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Self::Danger => theme.danger_subtle,
            Self::Warning => theme.warning_subtle,
            Self::Success => theme.success_subtle,
            Self::Info => theme.info_subtle,
        }
    }

    /// Small marks (dots, thin strokes) take the text step in light mode,
    /// where the solid step is too faint at that size, and the solid step
    /// in dark mode.
    pub fn mark(self, cx: &App) -> Hsla {
        cx.theme().by_mode(self.foreground(cx), self.solid(cx))
    }

    pub fn border(self, cx: &App) -> Hsla {
        let theme = cx.theme();
        match self {
            Self::Danger => theme.danger_border,
            Self::Warning => theme.warning_border,
            Self::Success => theme.success_border,
            Self::Info => theme.info_border,
        }
    }
}

/// A state reads as a coloured mark before quiet text, as the sidebar's
/// status dots do, never as a filled pill.
pub fn status_chip_surface(cx: &App) -> Div {
    let theme = cx.theme();
    gpui_base::h_flex()
        .flex_none()
        .items_center()
        .gap(px(6.))
        .text_token(&theme.tokens.typography.xs)
        .font_medium()
        .text_color(theme.muted_foreground)
}

pub fn status_chip_dot(color: Hsla) -> Div {
    status_dot(color).size(px(6.))
}

pub fn status_chip(tone: StatusTone, label: impl Into<SharedString>, cx: &App) -> Div {
    marked_status_chip(tone.mark(cx), label, cx)
}

pub fn quiet_status_chip(label: impl Into<SharedString>, cx: &App) -> Div {
    marked_status_chip(cx.theme().muted_foreground.opacity(0.5), label, cx)
}

pub fn marked_status_chip(mark: Hsla, label: impl Into<SharedString>, cx: &App) -> Div {
    status_chip_surface(cx)
        .child(status_chip_dot(mark))
        .child(crate::widgets::fade_text(label.into()))
}

pub fn tag(label: impl Into<SharedString>, cx: &App) -> Div {
    let theme = cx.theme();
    div()
        .flex_none()
        .px(px(4.))
        .rounded(theme.tokens.radius.sm)
        .border_1()
        .border_color(theme.border)
        .text_token(&theme.tokens.typography.xs)
        .font_normal()
        .text_color(theme.muted_foreground)
        .child(label.into())
}

pub fn flat_row<E: Styled>(row: E, compact: bool, cx: &App) -> E {
    row.w_full()
        .min_h(px(if compact { TOUCH_TARGET } else { 36. }))
        .py(px(8.))
        .gap(px(10.))
        .border_t_1()
        .border_color(cx.theme().border)
}

#[derive(Clone)]
pub enum MachineFace {
    Glyph(crate::icon::IconName),
    Text(SharedString),
}

impl MachineFace {
    pub fn named(title: &str, icon: Option<&str>) -> Self {
        use unicode_segmentation::UnicodeSegmentation as _;
        Self::Text(icon.map_or_else(
            || {
                let mut characters = title.trim().graphemes(true);
                let first = characters.next().unwrap_or_default();
                let second = characters.next().filter(|second| {
                    first.is_ascii() && second.chars().all(|c| c.is_ascii_alphanumeric())
                });
                format!("{first}{}", second.unwrap_or_default()).into()
            },
            |icon| icon.to_owned().into(),
        ))
    }
}

pub fn machine_square(face: &MachineFace, size: Pixels, cx: &App) -> Div {
    use unicode_segmentation::UnicodeSegmentation as _;
    let theme = cx.theme();
    let square = gpui_base::h_flex()
        .flex_none()
        .items_center()
        .justify_center()
        .size(size)
        .rounded(theme.tokens.radius.sm)
        .bg(theme.muted)
        .text_token(&theme.tokens.typography.xs)
        .font_semibold()
        .text_color(theme.foreground);
    match face {
        MachineFace::Glyph(icon) => {
            square.child(crate::icon::Icon::new(icon.clone()).size(size * 0.6))
        }
        MachineFace::Text(text) => {
            let share = if text.graphemes(true).nth(1).is_some() {
                0.5
            } else {
                0.65
            };
            square
                .text_size(size * share)
                .line_height(size)
                .child(text.clone())
        }
    }
}

pub fn flat_section(
    caption: impl Into<SharedString>,
    actions: Vec<gpui::AnyElement>,
    rows: Vec<gpui::AnyElement>,
    cx: &App,
) -> Div {
    let theme = cx.theme();
    v_flex()
        .w_full()
        .child(
            h_flex()
                .w_full()
                .pb(theme.tokens.spacing.xs)
                .gap(px(10.))
                .items_center()
                .text_token(&theme.tokens.typography.xs)
                .text_color(theme.muted_foreground)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .child(crate::widgets::fade_text(caption.into())),
                )
                .children(actions),
        )
        .children(rows)
}

pub fn flat_children(children: impl IntoElement, cx: &App) -> Div {
    div().w_full().pl(px(6.)).child(
        div()
            .w_full()
            .pl(px(12.))
            .border_l_1()
            .border_color(cx.theme().border)
            .child(children),
    )
}

pub fn flat_labels(
    title: impl IntoElement,
    line: Option<SharedString>,
    compact: bool,
    cx: &App,
) -> Div {
    v_flex()
        .w_full()
        .flex_1()
        .min_w_0()
        .child(
            div()
                .w_full()
                .min_w_0()
                .text_body(compact, cx)
                .font_medium()
                .child(title),
        )
        .children(line.map(|line| crate::typography::secondary(line, compact, cx)))
}

pub fn flat_note(text: impl Into<SharedString>, compact: bool, cx: &App) -> Div {
    flat_row(h_flex().items_center(), compact, cx)
        .text_secondary(compact, cx)
        .child(text.into())
}

pub fn quiet_action(button: Button, compact: bool, cx: &App) -> Button {
    button.text().compact().text_secondary(compact, cx)
}

pub fn outlined_action(button: Button, compact: bool, cx: &App) -> Button {
    button
        .ghost_outline_compact()
        .text_secondary(compact, cx)
        .text_color(cx.theme().foreground)
}

pub fn group_chip(id: impl Into<SharedString>, name: SharedString, selected: bool) -> Button {
    let chip = Button::new_dbg(id).label(name).compact().chip();
    if selected {
        chip.secondary().font_semibold()
    } else {
        chip.ghost().outline()
    }
}

pub(crate) fn tracked_uppercase(text: &str) -> Div {
    gpui_base::h_flex().gap(px(0.84)).children(
        text.to_uppercase()
            .chars()
            .map(|character| div().child(character.to_string())),
    )
}

pub fn accessible_clickable<E: gpui::Element + gpui::InteractiveElement + Styled>(
    el: E,
    id: impl Into<ElementId>,
    role: Role,
    label: impl Into<SharedString>,
    cx: &App,
) -> Clickable<E> {
    let id = id.into();
    Clickable {
        inner: Some(el.id(id.clone()).role(role).aria_label(label)),
        id,
        focus: None,
        ring: focus_ring(cx),
    }
}

pub struct Clickable<E: gpui::Element + gpui::InteractiveElement> {
    inner: Option<Stateful<E>>,
    id: ElementId,
    focus: Option<gpui::FocusHandle>,
    ring: BoxShadow,
}

impl<E: gpui::Element + gpui::InteractiveElement> Clickable<E> {
    fn inner(&mut self) -> &mut Stateful<E> {
        self.inner.as_mut().expect("a clickable is laid out once")
    }
}

pub struct ClickableLayout {
    surface: gpui::AnyElement,
    focus: gpui::FocusHandle,
    corners: gpui::CornersRefinement<gpui::AbsoluteLength>,
}

impl<E: gpui::Element + gpui::InteractiveElement + Styled + 'static> gpui::Element
    for Clickable<E>
{
    crate::element_head!(ClickableLayout, ());

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut gpui::Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ClickableLayout) {
        let mut inner = self.inner.take().expect("a clickable is laid out once");
        let corners = inner.style().corner_radii.clone();
        let focus = match self.focus.clone() {
            Some(focus) => focus,
            None => crate::motion::focus_ring::handle(&self.id, window, cx),
        };
        let mut surface = inner.track_focus(&focus).into_any_element();
        let layout = surface.request_layout(window, cx);
        (
            layout,
            ClickableLayout {
                surface,
                focus,
                corners,
            },
        )
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: gpui::Bounds<Pixels>,
        layout: &mut ClickableLayout,
        window: &mut gpui::Window,
        cx: &mut App,
    ) {
        layout.surface.prepaint(window, cx);
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        bounds: gpui::Bounds<Pixels>,
        layout: &mut ClickableLayout,
        _: &mut (),
        window: &mut gpui::Window,
        cx: &mut App,
    ) {
        layout.surface.paint(window, cx);
        crate::motion::focus_ring::paint(
            &layout.focus,
            self.ring.clone(),
            bounds,
            &layout.corners,
            window,
            cx,
        );
    }
}

impl<E: gpui::Element + gpui::InteractiveElement + Styled> Styled for Clickable<E> {
    fn style(&mut self) -> &mut gpui::StyleRefinement {
        self.inner().style()
    }
}

impl<E: gpui::Element + gpui::InteractiveElement> InteractiveElement for Clickable<E> {
    fn interactivity(&mut self) -> &mut gpui::Interactivity {
        self.inner().interactivity()
    }

    fn track_focus(mut self, focus_handle: &gpui::FocusHandle) -> Self {
        self.focus = Some(focus_handle.clone());
        self
    }
}

impl<E: gpui::Element + gpui::InteractiveElement> gpui::StatefulInteractiveElement
    for Clickable<E>
{
}

impl<E: gpui::Element + gpui::InteractiveElement + gpui::ParentElement> gpui::ParentElement
    for Clickable<E>
{
    fn extend(&mut self, elements: impl IntoIterator<Item = gpui::AnyElement>) {
        self.inner().extend(elements);
    }
}

impl gpui::StyledImage for Clickable<gpui::Img> {
    fn image_style(&mut self) -> &mut gpui::ImageStyle {
        self.inner().image_style()
    }
}

pub(crate) fn focus_ring(cx: &App) -> BoxShadow {
    let ring = cx.theme().foreground.opacity(0.35);
    BoxShadow::new(px(0.), px(0.), ring)
        .spread_radius(px(2.))
        .inset()
}

pub fn loading_skeleton(cx: &gpui::App) -> gpui::AnyElement {
    v_flex()
        .id_dbg("baseline-loading")
        .flex_1()
        .px(px(COMPACT_PAGE_INSET))
        .pt(px(8.))
        .gap(px(4.))
        .children((0..3).map(|_| {
            crate::kids!(
                v_flex()
                    .h(px(56.))
                    .justify_center()
                    .gap(px(8.))
                    .opacity(0.3),
                div()
                    .w(gpui::relative(0.7))
                    .h(px(14.))
                    .rounded(cx.theme().tokens.radius.sm)
                    .bg(cx.theme().secondary),
                div()
                    .w(gpui::relative(0.35))
                    .h(px(11.))
                    .rounded(cx.theme().tokens.radius.sm)
                    .bg(cx.theme().secondary)
            )
        }))
        .into_any_element()
}

pub fn badge_pill(accent: bool, compact: bool, cx: &App) -> Div {
    let theme = cx.theme();
    let (bg, fg) = if accent {
        (theme.primary.opacity(0.12), theme.primary)
    } else {
        (theme.secondary, theme.foreground)
    };
    gpui_base::h_flex()
        .flex_none()
        .items_center()
        .gap_1p5()
        .h(px(24.))
        .rounded_full()
        .bg(bg)
        .text_color(fg)
        .text_secondary(compact, cx)
        .when(accent, |pill| pill.font_medium())
}

pub(crate) fn removable_pill(
    id: SharedString,
    label: impl Into<SharedString>,
    remove_label: SharedString,
    (accent, compact): (bool, bool),
    remove: impl Fn(&mut App) + 'static,
    window: &mut gpui::Window,
    cx: &mut App,
) -> gpui::AnyElement {
    const OVERHANG: f32 = 5.;
    let theme = cx.theme();
    let remove_id = crate::ss!("{id}-remove");
    let cross = accessible_clickable(
        div()
            .flex()
            .flex_none()
            .items_center()
            .justify_center()
            .size(px(if compact { 18. } else { 15. }))
            .rounded_full()
            .bg(theme.muted_foreground)
            .text_color(theme.background),
        remove_id.clone(),
        Role::Button,
        remove_label,
        cx,
    )
    .dbg(remove_id)
    .cursor_pointer()
    .child(crate::icon::Icon::new(crate::icon::IconName::Close).xsmall())
    .on_click(move |_, _, cx| {
        cx.stop_propagation();
        remove(cx)
    });
    let pill = badge_pill(accent, compact, cx)
        .px(px(10.))
        .child(label.into());
    if compact {
        return pill.pr(px(3.)).child(cross).into_any_element();
    }
    let (hovered, on_hover) = crate::motion::hovered(id.clone(), window, cx);
    let shown = crate::motion::step(
        (id.clone(), "remove-shown"),
        if hovered { 1. } else { 0. },
        window,
        cx,
    );
    crate::kids!(
        div()
            .id(id)
            .relative()
            .flex_none()
            .pt(px(OVERHANG))
            .pr(px(OVERHANG))
            .mt(px(-OVERHANG))
            .mr(px(-OVERHANG))
            .on_hover(on_hover),
        pill,
        div()
            .absolute()
            .top_0()
            .right_0()
            .opacity(shown)
            .child(cross)
    )
    .into_any_element()
}

pub(crate) fn selectable_dialog_row(
    id: ElementId,
    fill_id: ElementId,
    aria: impl Into<SharedString>,
    selected: bool,
    window: &mut gpui::Window,
    cx: &mut App,
) -> Clickable<Div> {
    let active = cx.theme().list_active;
    let fill = crate::motion::step(
        fill_id,
        if selected { active } else { active.opacity(0.) },
        window,
        cx,
    );
    accessible_clickable(
        menu_item_frame(false, ItemFill::Hover, cx),
        id,
        Role::ListBoxOption,
        aria,
        cx,
    )
    .aria_selected(selected)
    .w_full()
    .cursor_pointer()
    .bg(fill)
}

pub(crate) fn shown_error(
    id: impl Into<ElementId>,
    error: Option<String>,
    window: &mut gpui::Window,
    cx: &mut App,
) -> Option<gpui::AnyElement> {
    crate::motion::fold_opt(id, error, window, cx, |error, _, cx| {
        div()
            .text_secondary(false, cx)
            .text_color(cx.theme().danger_foreground)
            .child(error.clone())
    })
}
