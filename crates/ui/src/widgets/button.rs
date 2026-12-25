use crate::dsl::{DbgExt as _, StyledUiExt as _};
use crate::widgets::TooltipTrigger as _;
use crate::{
    icon::Icon,
    sizing::{Sizable, Size},
    theme::ActiveTheme as _,
    widgets::Spinner,
};
use gpui::{
    AnyElement, App, ClickEvent, Corners, ElementId, InteractiveElement, Interactivity,
    IntoElement, ParentElement, Pixels, RenderOnce, SharedString, StatefulInteractiveElement,
    StyleRefinement, Styled, Window, div, prelude::FluentBuilder as _, px,
};
use gpui_base::motion::Interpolate;
use std::rc::Rc;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ButtonVariant {
    #[default]
    Default,
    Primary,
    Secondary,
    Danger,
    Success,
    Ghost,
    Text,
}

pub trait ButtonVariants: Sized {
    fn with_variant(self, variant: ButtonVariant) -> Self;
    fn primary(self) -> Self {
        self.with_variant(ButtonVariant::Primary)
    }
    fn secondary(self) -> Self {
        self.with_variant(ButtonVariant::Secondary)
    }
    fn danger(self) -> Self {
        self.with_variant(ButtonVariant::Danger)
    }
    fn success(self) -> Self {
        self.with_variant(ButtonVariant::Success)
    }
    fn ghost(self) -> Self {
        self.with_variant(ButtonVariant::Ghost)
    }
    fn text(self) -> Self {
        self.with_variant(ButtonVariant::Text)
    }
}

#[derive(Clone, Copy, Default)]
enum ButtonRounded {
    #[default]
    Medium,
    Chip,
    Size(Pixels),
    Corners(Corners<Pixels>),
}

impl From<Pixels> for ButtonRounded {
    fn from(value: Pixels) -> Self {
        Self::Size(value)
    }
}

#[derive(IntoElement)]
pub struct Button {
    id: ElementId,
    base: gpui_base::Button,
    icon: Option<Icon>,
    label: Option<SharedString>,
    children: Vec<AnyElement>,
    disabled: bool,
    explains: bool,
    selected: bool,
    variant: ButtonVariant,
    rounded: ButtonRounded,
    outline: bool,
    compact: bool,
    touch: bool,
    touch_in_row: bool,
    chip: bool,
    square: bool,
    loading: bool,
    size: Size,
    tooltip: Option<SharedString>,
    aria_label: Option<SharedString>,
    on_click: Option<ClickHandler>,
    on_hover: Option<super::ToggleHandler>,
    press_then: Option<super::popover::SheetToggle>,
    focus: Option<gpui::FocusHandle>,
    motion: Option<crate::motion::owned::Owned>,
}

pub(crate) type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

const CHIP_HEIGHT: f32 = 28.;

impl Button {
    pub fn new(id: impl Into<ElementId>) -> Self {
        let id = id.into();
        Self {
            base: gpui_base::Button::new(id.clone()),
            id,
            icon: None,
            label: None,
            children: Vec::new(),
            disabled: false,
            explains: false,
            selected: false,
            variant: ButtonVariant::Default,
            rounded: ButtonRounded::Medium,
            outline: false,
            compact: false,
            touch: false,
            touch_in_row: false,
            chip: false,
            square: false,
            loading: false,
            size: Size::Medium,
            tooltip: None,
            aria_label: None,
            on_click: None,
            on_hover: None,
            press_then: None,
            focus: None,
            motion: None,
        }
    }
    pub fn new_dbg(id: impl Into<SharedString>) -> Self {
        let id = id.into();
        Self::new(id.clone()).dbg(id.as_ref())
    }
    crate::builders!(flag => pub outline, pub square, pub compact);
    crate::builders!(val => pub touch(bool), pub loading(bool), pub disabled(bool), pub selected(bool));
    crate::builders!(opt_str => pub label, pub tooltip, pub aria_label);
    crate::builders!(into into => pub icon(impl Into<Icon>));
    crate::builders!(rc => pub on_click(impl Fn(&ClickEvent, &mut Window, &mut App) + 'static), pub on_hover(impl Fn(&bool, &mut Window, &mut App) + 'static));
    pub fn ghost_xs(self) -> Self {
        self.ghost().xsmall()
    }
    pub fn ghost_sm(self) -> Self {
        self.ghost().small()
    }
    pub fn ghost_compact(self) -> Self {
        self.ghost().compact()
    }
    pub fn ghost_sm_compact(self) -> Self {
        self.ghost().small().compact()
    }
    pub fn ghost_outline_compact(self) -> Self {
        self.ghost().outline().compact()
    }
    pub fn outline_xs(self) -> Self {
        self.outline().xsmall()
    }
    pub fn outline_sm(self) -> Self {
        self.outline().small()
    }
    pub fn primary_xs(self) -> Self {
        self.primary().xsmall()
    }
    pub fn primary_sm(self) -> Self {
        self.primary().small()
    }
    pub fn aria_tooltip(self, text: impl Into<SharedString>) -> Self {
        let text = text.into();
        self.aria_label(text.clone()).tooltip(text)
    }
    pub fn unavailable(self, why: impl Into<SharedString>) -> Self {
        let mut this = self.disabled(true).aria_tooltip(why);
        this.explains = true;
        this
    }
    pub fn icon_tip(self, icon: impl Into<Icon>, tip: impl Into<SharedString>) -> Self {
        self.icon(icon).tooltip(tip)
    }
    pub fn icon_aria_tip(self, icon: impl Into<Icon>, tip: impl Into<SharedString>) -> Self {
        self.icon(icon).aria_tooltip(tip)
    }
    pub(crate) fn click<V: 'static>(
        self,
        cx: &mut gpui::Context<V>,
        handler: impl Fn(&mut V, &ClickEvent, &mut Window, &mut gpui::Context<V>) + 'static,
    ) -> Self {
        self.on_click(cx.listener(handler))
    }
    pub(crate) fn click_copy(self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.on_click(move |_, _, cx| {
            cx.write_to_clipboard(gpui::ClipboardItem::new_string(text.clone()))
        })
    }
    pub(crate) fn click_url(self, url: impl Into<String>) -> Self {
        let url = url.into();
        self.on_click(move |_, _, cx| cx.open_url(&url))
    }
    pub fn touch_in_row(mut self, touch: bool) -> Self {
        self.touch = touch;
        self.touch_in_row = true;
        self
    }
    pub fn chip(mut self) -> Self {
        self.chip = true;
        self.rounded = ButtonRounded::Chip;
        self
    }
    pub fn rounded(mut self, rounded: impl Into<Pixels>) -> Self {
        self.rounded = ButtonRounded::Size(rounded.into());
        self
    }
    pub fn rounded_corners(mut self, corners: Corners<Pixels>) -> Self {
        self.rounded = ButtonRounded::Corners(corners);
        self
    }
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.base = self.base.focusable(focusable);
        self
    }
    pub fn track_focus(mut self, handle: &gpui::FocusHandle) -> Self {
        self.focus = Some(handle.clone());
        self
    }
    pub(crate) fn motion(mut self, motion: &crate::motion::owned::Owned) -> Self {
        self.motion = Some(motion.scope(format!("button:{}", self.id)));
        self
    }
    pub(crate) fn press_action(mut self, then: super::popover::SheetToggle) -> Self {
        self.press_then = Some(then);
        self
    }
}

impl ButtonVariants for Button {
    fn with_variant(mut self, variant: ButtonVariant) -> Self {
        self.variant = variant;
        self
    }
}

impl gpui_base::Selectable for Button {
    fn selected(self, selected: bool) -> Self {
        Button::selected(self, selected)
    }
    fn is_selected(&self) -> bool {
        self.selected
    }
}

impl Sizable for Button {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}

impl Styled for Button {
    fn style(&mut self) -> &mut StyleRefinement {
        self.base.style()
    }
}

impl ParentElement for Button {
    fn extend(&mut self, elements: impl IntoIterator<Item = AnyElement>) {
        self.children.extend(elements);
    }
}

impl InteractiveElement for Button {
    fn interactivity(&mut self) -> &mut Interactivity {
        self.base.interactivity()
    }
}

impl StatefulInteractiveElement for Button {
    fn on_a11y_action(
        mut self,
        action: gpui::accesskit::Action,
        listener: impl FnMut(Option<&gpui::accesskit::ActionData>, &mut Window, &mut App) + 'static,
    ) -> Self {
        if action == gpui::accesskit::Action::Click {
            let listener = std::cell::RefCell::new(listener);
            return self.press_action(Rc::new(move |window, cx| {
                listener.borrow_mut()(None, window, cx);
            }));
        }
        self.base = self.base.on_a11y_action(action, listener);
        self
    }
}

impl RenderOnce for Button {
    fn render(mut self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let (is_hovered, hovered) = crate::motion::hovered(self.id.clone(), window, cx);
        let clocks = Clocks {
            id: self.id.clone(),
            motion: self.motion.take(),
        };
        let spinning = clocks.transition(
            "loading",
            if self.loading && self.icon.is_some() {
                1.
            } else {
                0.
            },
            window,
            cx,
        );
        let dimmed = clocks.transition(
            "opacity",
            if self.disabled || self.loading {
                0.5
            } else {
                1.
            },
            window,
            cx,
        );
        let theme = cx.theme();
        let transparent = theme.background.opacity(0.);
        let (bg, fg, hover, border) = match self.variant {
            ButtonVariant::Default => (theme.background, theme.foreground, None, theme.input),
            ButtonVariant::Primary => (
                theme.primary,
                theme.primary_foreground,
                Some(theme.primary.opacity(0.85)),
                theme.primary,
            ),
            ButtonVariant::Secondary => (theme.secondary, theme.foreground, None, theme.border),
            ButtonVariant::Danger => (
                theme.danger_subtle,
                theme.danger_foreground,
                None,
                theme.danger_border,
            ),
            ButtonVariant::Success => (
                theme.success_subtle,
                theme.success_foreground,
                None,
                theme.success_border,
            ),
            ButtonVariant::Ghost => (transparent, theme.foreground, None, theme.border),
            ButtonVariant::Text => (
                transparent,
                theme.foreground.opacity(0.9),
                None,
                transparent,
            ),
        };
        let (bg, fg) = if self.outline {
            let outline_fg = match self.variant {
                ButtonVariant::Primary => theme.primary,
                ButtonVariant::Danger => theme.danger_foreground,
                ButtonVariant::Success => theme.success_foreground,
                _ => fg,
            };
            (bg.opacity(0.1), outline_fg)
        } else {
            (bg, fg)
        };
        let hover = hover.unwrap_or_else(|| tinted(bg, theme.muted));
        let corners = match self.rounded {
            ButtonRounded::Medium => Corners::all(theme.tokens.radius.md),
            ButtonRounded::Chip => Corners::all(crate::material::radius_chip(cx)),
            ButtonRounded::Size(value) => Corners::all(value),
            ButtonRounded::Corners(corners) => corners,
        };
        let icon_only = self.square || (self.label.is_none() && self.children.is_empty());
        let icon_size = match self.size {
            Size::Size(_) => Size::Medium,
            size => size,
        };
        let fg = self.base.style().text.color.unwrap_or(fg);
        let dimmed = self.base.style().opacity.unwrap_or(1.) * dimmed;
        let (bg, border) = match (is_hovered, self.selected) {
            (true, _) => (hover, border),
            (false, true) => (theme.muted, theme.primary),
            (false, false) => (bg, border),
        };
        let glide = |channel, colour, window: &mut Window, cx: &mut App| {
            clocks
                .transition(channel, crate::motion::Colour(colour), window, cx)
                .0
        };
        let bg = glide("bg", bg, window, cx);
        let fg = glide("fg", fg, window, cx);
        let border = glide("border", border, window, cx);
        let accessibility_label = self.aria_label.clone().or_else(|| self.label.clone());
        let focus = match self.focus.take() {
            Some(focus) => focus,
            None => crate::motion::focus_ring::handle(&self.id, window, cx),
        };
        let press = (!self.disabled
            && !self.loading
            && (self.on_click.is_some() || self.press_then.is_some()))
        .then(|| {
            let (on_click, then) = (self.on_click.clone(), self.press_then.clone());
            move |_: Option<&gpui::accesskit::ActionData>, window: &mut Window, cx: &mut App| {
                if let Some(on_click) = &on_click {
                    on_click(&ClickEvent::default(), window, cx);
                }
                if let Some(then) = &then {
                    then(window, cx);
                }
            }
        });
        let icon = self.icon.map(|icon| {
            let icon = icon.with_size(icon_size).opacity(1. - spinning);
            let glyph = icon.glyph().clone();
            let leaving = icon.clone();
            let mut current = Some(icon);
            let shown = glyph.clone();
            let build = move |shown: &SharedString, _: &mut Window, _: &mut App| match current
                .take()
                .filter(|_| *shown == glyph)
            {
                Some(icon) => icon.into_any_element(),
                None => leaving.clone().path(shown.clone()).into_any_element(),
            };
            clocks.clock().cross_fade_part(
                clocks.channel("icon"),
                shown,
                &crate::motion::Curve::STEP,
                window,
                cx,
                build,
            )
        });
        let content = gpui_base::h_flex()
            .size_full()
            .items_center()
            .justify_center()
            .map(|this| match self.size {
                Size::XSmall | Size::Small => this.gap_1(),
                _ => this.gap_2(),
            })
            .when_some(icon, |this, icon| {
                this.child(
                    crate::kids!(div().relative().flex_none(), icon, if spinning > 0. => div()
                                    .fill_abs()
                                    .center()
                                    .opacity(spinning)
                                    .child(Spinner::new().with_size(icon_size))),
                )
            })
            .when_some(self.label, |this, label| {
                this.child(super::fade_text(label))
            })
            .children(self.children);
        let button = self
            .base
            .track_focus(&focus)
            .disabled(self.disabled || self.loading)
            .selected(self.selected)
            .when_some(accessibility_label, |this, label| {
                this.accessibility_label(label)
            })
            .opacity(dimmed)
            .flex()
            .flex_shrink_0()
            .items_center()
            .justify_center()
            .rounded_tl(corners.top_left)
            .rounded_tr(corners.top_right)
            .rounded_bl(corners.bottom_left)
            .rounded_br(corners.bottom_right)
            .when(self.chip, |this| this.h(px(CHIP_HEIGHT)).px_2())
            .when(!self.chip && icon_only, |this| match self.size {
                Size::XSmall => this.size_5(),
                Size::Small => this.size_6(),
                Size::Size(v) => this.size(v),
                _ => this.size_8(),
            })
            .when(
                !self.chip && !icon_only && !matches!(self.variant, ButtonVariant::Text),
                |this| match self.size {
                    Size::XSmall => this.h_5().px(px(6.)),
                    Size::Small => this.h_6().px(px(10.)),
                    Size::Size(v) => this.h(v).px(v * 0.2 + px(2.)),
                    _ => this.h_8().px(if self.compact { px(10.) } else { px(12.) }),
                },
            )
            .when(self.touch, |this| {
                this.min_w(px(if self.touch_in_row {
                    crate::material::TOUCH_ROW_ACTION_WIDTH
                } else {
                    crate::material::TOUCH_TARGET
                }))
                .min_h(px(crate::material::TOUCH_TARGET))
            })
            .when(
                matches!(self.variant, ButtonVariant::Default) || self.outline,
                |this| this.border_1(),
            )
            .border_color(border)
            .bg(bg)
            .text_color(fg)
            .when_some(self.on_click, |this, handler| {
                this.on_click(move |event, window, cx| handler(event, window, cx))
            })
            .when_some(press, |this, press| {
                this.on_a11y_action(gpui::accesskit::Action::Click, press)
            })
            .on_hover({
                let on_hover = self.on_hover;
                move |is_hovered, window, cx| {
                    hovered(is_hovered, window, cx);
                    if let Some(handler) = &on_hover {
                        handler(is_hovered, window, cx);
                    }
                }
            })
            .child(content)
            .when_some(self.tooltip, |this, text| {
                this.with_tooltip_on(self.explains, move |_, _| super::Tooltip::new(text.clone()))
            });
        crate::motion::focus_ring::Ringed::new(
            button,
            &focus,
            crate::motion::focus_ring::corners_of(corners),
            cx,
        )
        .opacity(dimmed)
    }
}

pub(crate) fn close_button(id: &'static str, tooltip: impl Into<SharedString>) -> Button {
    Button::new_dbg(id)
        .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
        .ghost_sm_compact()
        .icon_aria_tip(crate::icon::IconName::Close, tooltip)
}

pub(crate) fn tinted(fill: gpui::Hsla, tint: gpui::Hsla) -> gpui::Hsla {
    crate::motion::Colour(fill)
        .interpolate(&crate::motion::Colour(gpui::Hsla { a: 1., ..tint }), tint.a)
        .0
}

struct Clocks {
    id: ElementId,
    motion: Option<crate::motion::owned::Owned>,
}

impl Clocks {
    fn clock(&self) -> crate::motion::Clock<'_> {
        crate::motion::Clock::from(self.motion.as_ref())
    }

    fn channel(&self, channel: &'static str) -> ElementId {
        ElementId::NamedChild(std::sync::Arc::new(self.id.clone()), channel.into())
    }

    fn transition<T>(
        &self,
        channel: &'static str,
        target: T,
        window: &mut Window,
        cx: &mut App,
    ) -> T
    where
        T: Interpolate + PartialEq + 'static,
    {
        self.clock().transition(
            self.channel(channel),
            target,
            &crate::motion::Curve::STEP,
            window,
            cx,
        )
    }
}
