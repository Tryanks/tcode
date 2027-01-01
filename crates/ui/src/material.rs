use crate::dsl::DbgExt as _;
use crate::scene::{
    Block, Build as _, Container as _, Decorate, Interactive, IntoWidget, ViewKey, block,
};
use crate::session::ClientUi;
use crate::sizing::Sizable as _;
use crate::theme::ActiveTheme as _;
use crate::typography::TextRole as _;
use crate::widgets::Popover;
use crate::widgets::button::{Button, ButtonVariants as _};
use fuju::{BoxShadow, Color, Role};
use smol_str::SmolStr;

use crate::scene::{Decorate as _, hstack, vstack};

pub(crate) mod event_card;
pub(crate) mod flat;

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

fn rgba(r: u8, g: u8, b: u8, a: u8) -> Color {
    Color::rgba(r, g, b, a)
}

pub fn canvas(cx: &ClientUi) -> Color {
    if !crate::device::DevicePreferences::glass_effect(cx) {
        return opaque_canvas(cx);
    }
    #[cfg(target_os = "macos")]
    if crate::macos_backdrop::installed(cx) {
        return fuju::Color::TRANSPARENT;
    }
    cx.theme().background
}

pub fn opaque_canvas(cx: &ClientUi) -> Color {
    Color {
        a: 255,
        ..cx.theme().background
    }
}

pub fn content_surface(cx: &ClientUi) -> Color {
    paper(cx.theme())
}

fn paper(theme: &crate::theme::Theme) -> Color {
    theme.by_mode(rgba(0xFD, 0xFD, 0xFB, 0xF2), rgba(0x1B, 0x1E, 0x24, 0xF0))
}

pub fn radius_overlay(cx: &ClientUi) -> f32 {
    cx.theme().tokens.radius.lg
}
pub fn radius_card(cx: &ClientUi) -> f32 {
    cx.theme().tokens.radius.md
}
pub fn radius_input(cx: &ClientUi) -> f32 {
    cx.theme().tokens.radius.md
}
pub fn radius_button(cx: &ClientUi) -> f32 {
    cx.theme().tokens.radius.md
}
pub fn radius_chip(cx: &ClientUi) -> f32 {
    cx.theme().tokens.radius.sm
}
pub fn radius_composer(compact: bool) -> f32 {
    if compact { 22. } else { 20. }
}
pub fn radius_user_bubble() -> f32 {
    18.
}
pub(crate) fn user_bubble_padding(compact: bool) -> (f32, f32) {
    if compact { (9., 14.) } else { (10., 16.) }
}
pub(crate) fn user_bubble_fill(cx: &ClientUi) -> Color {
    cx.theme().foreground.opacity(0.06)
}
pub fn radius_overlay_sheet(cx: &ClientUi) -> f32 {
    cx.theme().tokens.radius.xl
}

pub fn overlay_popover(id: impl Into<ViewKey>, cx: &ClientUi) -> Popover {
    Popover::new(id)
        .round(radius_overlay(cx))
        .shadow(overlay_shadow(cx))
}

fn shadow_ink(cx: &ClientUi) -> Color {
    let theme = cx.theme();
    theme.by_mode(theme.foreground, fuju::Color::BLACK)
}

fn shadow(y: f32, blur: f32, spread: f32, color: Color) -> BoxShadow {
    BoxShadow {
        offset: fuju::Point::new(0., y),
        blur,
        spread,
        color,
        inset: false,
    }
}

fn overlay_shadow(cx: &ClientUi) -> Vec<BoxShadow> {
    let ink = shadow_ink(cx);
    vec![
        shadow(1., 2., 0., ink.opacity(0.06)),
        shadow(16., 40., -12., ink.opacity(0.22)),
    ]
}

pub(crate) fn composer_shadow(focus: f32, cx: &ClientUi) -> Vec<BoxShadow> {
    let theme = cx.theme();
    let lift = theme.by_mode(theme.foreground.opacity(0.24), Color::BLACK.opacity(0.5));
    let edge = theme.by_mode(theme.foreground.opacity(0.05), Color::BLACK.opacity(0.25));
    vec![
        shadow(1., 2., 0., edge),
        shadow(12., 30., -12., lift.opacity(focus)),
    ]
}

pub(crate) fn field_lift(focus: f32, cx: &ClientUi) -> BoxShadow {
    let theme = cx.theme();
    let lift = theme.by_mode(theme.foreground.opacity(0.18), Color::BLACK.opacity(0.375));
    shadow(6., 16., -8., lift.opacity(focus))
}

pub(crate) fn field_border(focused: bool, cx: &ClientUi) -> Color {
    let theme = cx.theme();
    if focused {
        theme.foreground.opacity(0.22)
    } else {
        theme.input
    }
}

pub fn faded_hairline(cx: &ClientUi) -> impl IntoWidget {
    let color = cx.theme().border;
    let clear = color.opacity(0.);
    crate::kids!(
        block().fill_width().height(1.).horizontal(),
        block().grow().fill_height().gradient(90., clear, color),
        block().grow().fill_height().gradient(90., color, clear)
    )
}

pub fn overlay_contour<E: Decorate>(el: E, cx: &ClientUi) -> E {
    el.background(cx.theme().popover)
        .border(1.)
        .border_color(cx.theme().border)
        .shadow(overlay_shadow(cx))
}

pub const SHEET_GRABBER_HEIGHT: f32 = 16.;
pub const SHEET_TITLE_HEIGHT: f32 = 48.;

pub fn sheet_contour<E: Decorate>(el: E, cx: &ClientUi) -> E {
    sheet_chrome(el, cx)
}

pub(crate) fn sheet_chrome<E: Decorate>(el: E, cx: &ClientUi) -> E {
    el.round_top(radius_overlay_sheet(cx))
        .background(cx.theme().popover)
        .border_top(1.)
        .border_color(cx.theme().border)
        .shadow_large()
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Side {
    Left,
    Right,
}

pub fn floating_panel<E: Decorate>(el: E, side: Side, cx: &ClientUi) -> E {
    let el = el.background(cx.theme().popover).shadow_lg();
    match side {
        Side::Left => el.border_right(1.),
        Side::Right => el.border_left(1.),
    }
    .border_color(cx.theme().border)
}

pub fn lifting_panel<E: Decorate>(el: E, side: Side, lift: f32, cx: &ClientUi) -> E {
    let mut el = floating_panel(el, side, cx);
    let style = el.style();
    if lift <= 0. {
        style.props.shadows.clear();
    } else {
        for shadow in &mut style.props.shadows {
            shadow.color = shadow.color.opacity(lift);
        }
    }
    let docked = opaque_canvas(cx).blend(content_surface(cx));
    el.background(docked.blend(cx.theme().popover.opacity(lift)))
}

pub fn card(cx: &ClientUi) -> Block {
    let spacing = &cx.theme().tokens.spacing;
    vstack()
        .round(radius_card(cx))
        .pad_x(CARD_INSET)
        .pad_y(spacing.sm)
        .gap(spacing.sm)
        .background(cx.theme().muted)
}

pub fn card_secondary(cx: &ClientUi) -> Block {
    card(cx).background(cx.theme().secondary)
}

pub fn card_raised(cx: &ClientUi) -> Block {
    card(cx)
        .background(cx.theme().popover)
        .border(1.)
        .border_color(cx.theme().border)
        .shadow_small()
}

pub fn card_header_row(cx: &ClientUi) -> Block {
    hstack()
        .fill_width()
        .height(bar_height(Bar::Section, false))
        .pad_x(CARD_INSET)
        .gap(cx.theme().tokens.spacing.sm)
        .items_center()
}

pub fn notice(tone: StatusTone, cx: &ClientUi) -> Block {
    hstack()
        .fill_width()
        .round(radius_card(cx))
        .pad_x(CARD_INSET)
        .pad_y(10.)
        .gap(cx.theme().tokens.spacing.sm)
        .background(tone.subtle(cx))
        .border(1.)
        .border_color(tone.border(cx))
}

pub fn empty_row(text: impl Into<SmolStr>, cx: &ClientUi) -> Block {
    block()
        .fill_width()
        .pad_x(CARD_INSET)
        .pad_y(cx.theme().tokens.spacing.lg)
        .text_secondary(false, cx)
        .child(text.into())
}

pub fn section_gap(cx: &ClientUi) -> f32 {
    cx.theme().tokens.spacing.xl
}

pub fn section(label: Option<SmolStr>, cx: &ClientUi) -> Block {
    vstack()
        .fill_width()
        .gap(cx.theme().tokens.spacing.md)
        .when_some(label, |section, label| {
            section.child(crate::typography::caption(
                crate::widgets::fade_text(label),
                cx,
            ))
        })
}

pub fn row_hairline(indent: f32, cx: &ClientUi) -> Block {
    block().fill_width().pad_left(indent).child(
        block()
            .fill_width()
            .height(1.)
            .background(cx.theme().border.opacity(0.6)),
    )
}

pub fn group(cx: &ClientUi) -> Block {
    crate::dsl::StyledUiExt::border_box(vstack().fill_width(), radius_card(cx), cx.theme().border)
        .background(cx.theme().popover)
        .shadow_medium()
        .clip()
}

pub fn grouped(rows: Vec<crate::scene::Widget>, cx: &ClientUi) -> Block {
    let mut group = group(cx);
    let last = rows.len().saturating_sub(1);
    for (index, row) in rows.into_iter().enumerate() {
        group = group.child(row);
        if index != last {
            group = group.child(row_hairline(CARD_INSET, cx));
        }
    }
    group
}

pub fn group_row(cx: &ClientUi) -> Block {
    hstack()
        .fill_width()
        .min_height(TOUCH_TARGET)
        .pad_x(CARD_INSET)
        .pad_y(10.)
        .gap(cx.theme().tokens.spacing.md)
        .items_center()
}

pub fn group_row_stacked(cx: &ClientUi) -> Block {
    vstack()
        .fill_width()
        .min_height(TOUCH_TARGET)
        .pad_x(CARD_INSET)
        .pad_y(10.)
        .gap(cx.theme().tokens.spacing.sm)
        .items_start()
}

pub fn group_caption(label: impl Into<SmolStr>, cx: &ClientUi) -> Block {
    block()
        .pad_left(CARD_INSET)
        .pad_bottom(cx.theme().tokens.spacing.sm)
        .text_caption(cx)
        .child(crate::widgets::fade_text(label.into()))
}

pub fn list_row(id: impl Into<ViewKey>, label: SmolStr, cx: &ClientUi) -> Block {
    accessible_clickable(crate::scene::hstack(), id, Role::Button, label, cx)
        .fill_width()
        .min_height(LIST_ROW_MIN_HEIGHT)
        .pad_x(COMPACT_PAGE_INSET)
        .pad_y(8.)
        .gap(12.0)
        .items_center()
        .pointer()
        .child(row_hover(0., cx))
        .active(|style| style.background(cx.theme().list_active))
}

pub fn panel_row(id: impl Into<ViewKey>, label: SmolStr, compact: bool, cx: &ClientUi) -> Block {
    if compact {
        return list_row(id, label, cx);
    }
    let spacing = &cx.theme().tokens.spacing;
    accessible_clickable(hstack(), id, Role::Button, label, cx)
        .fill_width()
        .min_height(52.)
        .pad_x(CARD_INSET)
        .pad_y(spacing.sm)
        .gap(spacing.sm)
        .items_center()
        .round(radius_card(cx))
        .child(row_hover(radius_card(cx), cx))
}

#[derive(Clone, Copy, PartialEq)]
pub enum ItemFill {
    Inert,
    Hover,
    Highlight(Color),
}

impl ItemFill {
    pub fn highlight(on: bool, fill: Color) -> Self {
        if on {
            Self::Highlight(fill)
        } else {
            Self::Hover
        }
    }
}

pub(crate) fn row_hover(radius: f32, cx: &ClientUi) -> crate::motion::Sampled {
    let hover = cx.theme().list_hover;
    crate::motion::hover_layer(None, hover.opacity(0.), hover, radius, HOVER.into())
}

pub fn menu_item_frame(touch: bool, fill: ItemFill, cx: &ClientUi) -> Block {
    let spacing = &cx.theme().tokens.spacing;
    let radius = 8.;
    let hover = cx.theme().muted;
    hstack()
        .gap(spacing.sm)
        .pad_x(spacing.sm)
        .pad_y(spacing.xs)
        .when(touch, |item| item.min_height(TOUCH_TARGET))
        .round(radius)
        .map_view(|item| match fill {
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

pub fn bar(id: impl Into<ViewKey>, kind: Bar, compact: bool, cx: &ClientUi) -> Block {
    let spacing = &cx.theme().tokens.spacing;
    let inset = if compact {
        COMPACT_PAGE_INSET
    } else {
        spacing.sm
    };
    hstack()
        .id(id)
        .role(Role::Toolbar)
        .fixed()
        .fill_width()
        .height(bar_height(kind, compact))
        .pad_x(inset)
        .gap(spacing.xs)
}

pub fn bar_divider_below(bar: Block, cx: &ClientUi) -> Block {
    bar.border_bottom(1.).border_color(cx.theme().border)
}

pub fn bar_title(title: impl Into<SmolStr>, cx: &ClientUi) -> Block {
    block()
        .grow()
        .min_width(0.0)
        .clip()
        .text_title(cx)
        .child(crate::widgets::fade_text(title.into()))
}

pub(crate) fn selectable_row_height(compact: bool) -> f32 {
    if compact { TOUCH_TARGET } else { 32. }
}

pub(crate) fn selectable_row<E>(el: E, selected: bool, compact: bool, cx: &ClientUi) -> E
where
    E: Decorate + Interactive + crate::scene::Container + crate::scene::Build,
{
    selectable_surface(el, selectable_row_height(compact), selected, compact, cx)
        .when(selected, |row| row.background(cx.theme().list_active))
}

pub(crate) fn selectable_row_under_mark<E>(el: E, selected: bool, compact: bool, cx: &ClientUi) -> E
where
    E: Decorate + Interactive + crate::scene::Container + crate::scene::Build,
{
    selectable_surface(el, selectable_row_height(compact), selected, compact, cx)
}

pub(crate) fn selectable_row_gliding<E>(
    el: E,
    motion: &crate::motion::owned::Owned,
    key: impl Into<SmolStr>,
    selected: bool,
    compact: bool,
    cx: &ClientUi,
) -> E
where
    E: Decorate + Interactive + crate::scene::Container + crate::scene::Build,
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
        block()
            .absolute()
            .inset(0.0)
            .round(radius)
            .background(fill)
            .widget()
    }))
}

pub const fn selectable_row_two_line_height(compact: bool) -> f32 {
    if compact { 56. } else { 48. }
}

pub fn selectable_row_inset(compact: bool) -> f32 {
    if compact { 12. } else { 10. }
}

pub fn selectable_row_two_line<E>(el: E, selected: bool, compact: bool, cx: &ClientUi) -> E
where
    E: Decorate + Interactive + crate::scene::Container + crate::scene::Build,
{
    selectable_surface(
        el,
        selectable_row_two_line_height(compact),
        selected,
        compact,
        cx,
    )
    .when(selected, |row| row.background(cx.theme().list_active))
}

fn selectable_surface<E>(el: E, height: f32, selected: bool, compact: bool, cx: &ClientUi) -> E
where
    E: Decorate + Interactive + crate::scene::Container + crate::scene::Build,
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
    radius: f32,
    selected: bool,
    cx: &ClientUi,
) -> E
where
    E: Decorate + Interactive + crate::scene::Container + crate::scene::Build,
{
    selectable_surface_with(el, height, radius, selected, false, None, cx)
}

#[allow(clippy::too_many_arguments)]
fn selectable_surface_with<E>(
    el: E,
    height: f32,
    radius: f32,
    selected: bool,
    compact: bool,
    owned: Option<(&crate::motion::owned::Owned, SmolStr)>,
    cx: &ClientUi,
) -> E
where
    E: Decorate + Interactive + crate::scene::Container + crate::scene::Build,
{
    let theme = cx.theme();
    let hover = theme.list_hover;
    let gap = if compact { theme.tokens.spacing.sm } else { 6. };
    let inset = selectable_row_inset(compact);
    el.height(height)
        .horizontal()
        .items_center()
        .gap(gap)
        .pad_x(inset)
        .round(radius)
        .child({
            let (rest, hover) = (
                hover.opacity(0.),
                if selected { hover.opacity(0.) } else { hover },
            );
            crate::motion::hover_layer(owned, rest, hover, radius, HOVER.into())
        })
}

pub fn list_caption(label: SmolStr, compact: bool, cx: &ClientUi) -> Block {
    let spacing = &cx.theme().tokens.spacing;
    let caption = block().fill_width().text_caption(cx);
    if compact {
        caption
            .pad_x(COMPACT_PAGE_INSET)
            .pad_top(spacing.md)
            .pad_bottom(spacing.xs)
    } else {
        caption
            .height(bar_height(Bar::Section, false))
            .pad_x(spacing.md)
            .horizontal()
            .items_center()
    }
    .child(crate::widgets::fade_text(label))
}

pub fn brand_wordmark(cx: &ClientUi) -> impl IntoWidget {
    crate::scene::hstack().items_center().gap(8.0).child(
        block()
            .text_size(14.)
            .font_bold()
            .ink(cx.theme().sidebar_foreground)
            .child(crate::tr!("app.name")),
    )
}

pub fn scrim(progress: f32, cx: &ClientUi) -> Color {
    cx.theme().by_mode(
        cx.theme().foreground.opacity(0.32 * progress),
        fuju::Color::BLACK.opacity(0.5 * progress),
    )
}

pub fn sheet_grabber(cx: &ClientUi) -> impl IntoWidget {
    block()
        .fixed()
        .fill_width()
        .height(SHEET_GRABBER_HEIGHT)
        .horizontal()
        .items_center()
        .justify_center()
        .child(
            block()
                .width(36.)
                .height(5.)
                .pill()
                .background(cx.theme().muted_foreground.opacity(0.3)),
        )
}

pub fn empty_state(
    icon: crate::icon::Icon,
    title: impl Into<SmolStr>,
    body: impl Into<SmolStr>,
    cx: &ClientUi,
) -> Block {
    let theme = cx.theme();
    let (spacing, typography) = (&theme.tokens.spacing, &theme.tokens.typography);
    crate::kids!(
        vstack()
            .grow()
            .min_height(0.0)
            .items_center()
            .justify_center()
            .gap(spacing.sm)
            .pad(spacing.xl),
        icon.size(24.).ink(theme.muted_foreground),
        block()
            .max_width(280.)
            .text_center()
            .text_token(&typography.lg)
            .font_semibold()
            .child(title.into())
    )
    .map_view(|state| {
        let body = body.into();
        if body.is_empty() {
            return state;
        }
        state.child(
            block()
                .max_width(280.)
                .text_center()
                .text_token(&typography.sm)
                .ink(theme.muted_foreground)
                .child(body),
        )
    })
}

pub fn toolbar_icon_button(
    id: impl Into<ViewKey>,
    icon: impl Into<crate::icon::Icon>,
    tooltip: impl Into<SmolStr>,
    compact: bool,
) -> Button {
    let tooltip = tooltip.into();
    let button = Button::new(id).ghost().aria_tooltip(tooltip).icon(icon);
    if compact {
        button.with_size(TOUCH_TARGET).touch(true)
    } else {
        button.small().compact()
    }
}

pub fn rail_detail(content: impl IntoWidget, cx: &ClientUi) -> Block {
    block().fill_width().min_width(0.0).pad_left(8.0).child(
        block()
            .fill_width()
            .min_width(0.0)
            .pad_left(14.)
            .pad_y(2.0)
            .border_left(1.)
            .border_color(cx.theme().border)
            .child(content),
    )
}

pub fn status_dot(color: Color) -> Block {
    block().fixed().size(8.).pill().background(color)
}

pub fn semantic_chip(label: impl Into<SmolStr>, bg: Color, fg: Color, cx: &ClientUi) -> Block {
    chip_surface(bg, fg, cx).child(crate::widgets::fade_text(label.into()))
}

pub fn chip_surface(bg: Color, fg: Color, cx: &ClientUi) -> Block {
    let theme = cx.theme();
    crate::scene::hstack()
        .fixed()
        .gap(theme.tokens.spacing.xs)
        .pad_x(theme.tokens.spacing.sm)
        .pad_y(1.)
        .round(radius_chip(cx))
        .background(bg)
        .text_token(&theme.tokens.typography.xs)
        .font_medium()
        .ink(fg)
}

pub fn chip(label: impl Into<SmolStr>, cx: &ClientUi) -> Block {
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
    pub fn solid(self, cx: &ClientUi) -> Color {
        let theme = cx.theme();
        match self {
            Self::Danger => theme.danger,
            Self::Warning => theme.warning,
            Self::Success => theme.success,
            Self::Info => theme.info,
        }
    }

    pub fn foreground(self, cx: &ClientUi) -> Color {
        let theme = cx.theme();
        match self {
            Self::Danger => theme.danger_foreground,
            Self::Warning => theme.warning_foreground,
            Self::Success => theme.success_foreground,
            Self::Info => theme.info_foreground,
        }
    }

    pub fn subtle(self, cx: &ClientUi) -> Color {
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
    pub fn mark(self, cx: &ClientUi) -> Color {
        cx.theme().by_mode(self.foreground(cx), self.solid(cx))
    }

    pub fn border(self, cx: &ClientUi) -> Color {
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
pub fn status_chip_surface(cx: &ClientUi) -> Block {
    let theme = cx.theme();
    crate::scene::hstack()
        .fixed()
        .items_center()
        .gap(6.)
        .text_token(&theme.tokens.typography.xs)
        .font_medium()
        .ink(theme.muted_foreground)
}

pub fn status_chip_dot(color: Color) -> Block {
    status_dot(color).size(6.)
}

pub fn status_chip(tone: StatusTone, label: impl Into<SmolStr>, cx: &ClientUi) -> Block {
    marked_status_chip(tone.mark(cx), label, cx)
}

pub fn quiet_status_chip(label: impl Into<SmolStr>, cx: &ClientUi) -> Block {
    marked_status_chip(cx.theme().muted_foreground.opacity(0.5), label, cx)
}

pub fn marked_status_chip(mark: Color, label: impl Into<SmolStr>, cx: &ClientUi) -> Block {
    status_chip_surface(cx)
        .child(status_chip_dot(mark))
        .child(crate::widgets::fade_text(label.into()))
}

pub fn tag(label: impl Into<SmolStr>, cx: &ClientUi) -> Block {
    let theme = cx.theme();
    block()
        .fixed()
        .pad_x(4.)
        .round(theme.tokens.radius.sm)
        .border(1.)
        .border_color(theme.border)
        .text_token(&theme.tokens.typography.xs)
        .font_normal()
        .ink(theme.muted_foreground)
        .child(label.into())
}

pub fn flat_row<E: Decorate>(row: E, compact: bool, cx: &ClientUi) -> E {
    row.fill_width()
        .min_height(if compact { TOUCH_TARGET } else { 36. })
        .pad_y(8.)
        .gap(10.)
        .border_top(1.)
        .border_color(cx.theme().border)
}

#[derive(Clone)]
pub enum MachineFace {
    Glyph(crate::icon::IconName),
    Text(SmolStr),
}

impl MachineFace {
    pub fn named(title: &str, icon: Option<&str>) -> Self {
        use unicode_segmentation::UnicodeSegmentation as _;
        Self::Text(icon.map_or_else(
            || {
                let title = title.trim();
                let mut characters = title.graphemes(true);
                let first = characters.next().unwrap_or_default();
                let paired = characters.next().filter(|second| {
                    first.is_ascii() && second.chars().all(|c| c.is_ascii_alphanumeric())
                });
                format!("{first}{}", paired.unwrap_or_default()).into()
            },
            |icon| icon.to_owned().into(),
        ))
    }
}

pub fn machine_square(face: &MachineFace, size: f32, cx: &ClientUi) -> Block {
    let theme = cx.theme();
    let square = crate::scene::hstack()
        .fixed()
        .items_center()
        .justify_center()
        .size(size)
        .round(theme.tokens.radius.sm)
        .background(theme.muted)
        .line_height(crate::scene::fraction(1.))
        .font_semibold()
        .ink(theme.foreground);
    match face {
        MachineFace::Glyph(icon) => {
            square.child(crate::icon::Icon::new(icon.clone()).size(size * 0.6))
        }
        MachineFace::Text(text) => {
            use unicode_segmentation::UnicodeSegmentation as _;
            let one = text.graphemes(true).nth(1).is_none();
            square
                .text_size(size * if one { 0.54 } else { 0.46 })
                .child(text.clone())
        }
    }
}

pub fn flat_section(
    caption: impl Into<SmolStr>,
    actions: Vec<crate::scene::Widget>,
    rows: Vec<crate::scene::Widget>,
    cx: &ClientUi,
) -> Block {
    let theme = cx.theme();
    vstack()
        .fill_width()
        .child(
            hstack()
                .fill_width()
                .pad_bottom(theme.tokens.spacing.xs)
                .gap(10.)
                .items_center()
                .text_token(&theme.tokens.typography.xs)
                .ink(theme.muted_foreground)
                .child(
                    block()
                        .grow()
                        .min_width(0.0)
                        .child(crate::widgets::fade_text(caption.into())),
                )
                .children(actions),
        )
        .children(rows)
}

pub fn flat_children(children: impl IntoWidget, cx: &ClientUi) -> Block {
    block().fill_width().pad_left(6.).child(
        block()
            .fill_width()
            .pad_left(12.)
            .border_left(1.)
            .border_color(cx.theme().border)
            .child(children),
    )
}

pub fn flat_labels(
    title: impl IntoWidget,
    line: Option<SmolStr>,
    compact: bool,
    cx: &ClientUi,
) -> Block {
    vstack()
        .fill_width()
        .grow()
        .min_width(0.0)
        .child(
            block()
                .fill_width()
                .min_width(0.0)
                .text_body(compact, cx)
                .font_medium()
                .child(title),
        )
        .children(line.map(|line| crate::typography::secondary(line, compact, cx)))
}

pub fn flat_note(text: impl Into<SmolStr>, compact: bool, cx: &ClientUi) -> Block {
    flat_row(hstack().items_center(), compact, cx)
        .text_secondary(compact, cx)
        .child(text.into())
}

pub fn quiet_action(button: Button, compact: bool, cx: &ClientUi) -> Button {
    button.text().compact().text_secondary(compact, cx)
}

pub fn outlined_action(button: Button, compact: bool, cx: &ClientUi) -> Button {
    button
        .ghost_outline_compact()
        .text_secondary(compact, cx)
        .ink(cx.theme().foreground)
}

pub fn group_chip(id: impl Into<SmolStr>, name: SmolStr, selected: bool) -> Button {
    let chip = Button::new_dbg(id).label(name).compact().chip();
    if selected {
        chip.secondary().font_semibold()
    } else {
        chip.ghost().outline()
    }
}

pub(crate) fn tracked_uppercase(text: &str) -> Block {
    crate::scene::hstack().gap(0.84).children(
        text.to_uppercase()
            .chars()
            .map(|character| block().child(character.to_string())),
    )
}

pub fn accessible_clickable<E: Interactive>(
    el: E,
    id: impl Into<ViewKey>,
    role: Role,
    label: impl Into<SmolStr>,
    cx: &ClientUi,
) -> E {
    let mut element = el.id(id).role(role).aria_label(label.into());
    element.input().ring = Some(focus_ring(cx));
    element
}

pub(crate) fn focus_ring(cx: &ClientUi) -> BoxShadow {
    let ring = cx.theme().foreground.opacity(0.35);
    BoxShadow {
        inset: true,
        spread: 2.,
        color: ring,
        ..Default::default()
    }
}

pub fn loading_skeleton(cx: &crate::session::ClientUi) -> crate::scene::Widget {
    vstack()
        .id_dbg("baseline-loading")
        .grow()
        .pad_x(COMPACT_PAGE_INSET)
        .pad_top(8.)
        .gap(4.)
        .children((0..3).map(|_| {
            crate::kids!(
                vstack().height(56.).justify_center().gap(8.).opacity(0.3),
                block()
                    .width(crate::scene::fraction(0.7))
                    .height(14.)
                    .round(cx.theme().tokens.radius.sm)
                    .background(cx.theme().secondary),
                block()
                    .width(crate::scene::fraction(0.35))
                    .height(11.)
                    .round(cx.theme().tokens.radius.sm)
                    .background(cx.theme().secondary)
            )
        }))
        .widget()
}

pub fn badge_pill(accent: bool, compact: bool, cx: &ClientUi) -> Block {
    let theme = cx.theme();
    let (bg, fg) = if accent {
        (theme.primary.opacity(0.12), theme.primary)
    } else {
        (theme.secondary, theme.foreground)
    };
    crate::scene::hstack()
        .fixed()
        .items_center()
        .gap(6.0)
        .height(24.)
        .pill()
        .background(bg)
        .ink(fg)
        .text_secondary(compact, cx)
        .when(accent, |pill| pill.font_medium())
}

pub(crate) fn removable_pill(
    id: SmolStr,
    label: impl Into<SmolStr>,
    remove_label: SmolStr,
    (accent, compact): (bool, bool),
    remove: impl Fn(&mut ClientUi) + 'static,
    window: &mut crate::session::Surface,
    cx: &mut ClientUi,
) -> crate::scene::Widget {
    const OVERHANG: f32 = 5.;
    let theme = cx.theme();
    let remove_id = crate::ss!("{id}-remove");
    let cross = accessible_clickable(
        block()
            .horizontal()
            .fixed()
            .items_center()
            .justify_center()
            .size(if compact { 18. } else { 15. })
            .pill()
            .background(theme.muted_foreground)
            .ink(theme.background),
        remove_id.clone(),
        Role::Button,
        remove_label,
        cx,
    )
    .dbg(remove_id)
    .pointer()
    .child(crate::icon::Icon::new(crate::icon::IconName::Close).xsmall())
    .on_activate(move |_, _, cx| {
        cx.stop_propagation();
        remove(cx)
    });
    let pill = badge_pill(accent, compact, cx)
        .pad_x(10.)
        .child(label.into());
    if compact {
        return pill.pad_right(3.).child(cross).widget();
    }
    let (hovered, on_hover) = crate::motion::hovered(id.clone(), window, cx);
    let shown = crate::motion::step(
        (id.clone(), "remove-shown"),
        if hovered { 1. } else { 0. },
        window,
        cx,
    );
    crate::kids!(
        block()
            .id(id)
            .fixed()
            .pad_top(OVERHANG)
            .pad_right(OVERHANG)
            .margin_top(-OVERHANG)
            .margin_right(-OVERHANG)
            .on_hover(on_hover),
        pill,
        block()
            .absolute()
            .top(0.0)
            .right(0.0)
            .opacity(shown)
            .child(cross)
    )
    .widget()
}

pub(crate) fn selectable_dialog_row(
    id: ViewKey,
    fill_id: ViewKey,
    aria: impl Into<SmolStr>,
    selected: bool,
    window: &mut crate::session::Surface,
    cx: &mut ClientUi,
) -> Block {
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
        Role::Option,
        aria,
        cx,
    )
    .aria_selected(selected)
    .fill_width()
    .pointer()
    .background(fill)
}

pub(crate) fn shown_error(
    id: impl Into<ViewKey>,
    error: Option<String>,
    window: &mut crate::session::Surface,
    cx: &mut ClientUi,
) -> Option<crate::scene::Widget> {
    crate::motion::fold_opt(id, error, window, cx, |error, _, cx| {
        block()
            .text_secondary(false, cx)
            .ink(cx.theme().danger_foreground)
            .child(error.clone())
    })
}
