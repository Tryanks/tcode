use crate::dsl::{DbgExt as _, StyledUiExt as _};
use crate::motion::Interpolate;
use crate::scene::{
    Activation, Build as _, Container, Control, Decorate, Interactive, IntoWidget, Skin, ViewKey,
    Widget, block,
};
use crate::scene::{Block, Input};
use crate::session::{ClientUi, Surface};
use crate::widgets::TooltipTrigger as _;
use crate::{
    icon::Icon,
    sizing::{Sizable, Size},
    theme::ActiveTheme as _,
    widgets::Spinner,
};
use fuju::Corners;
use smol_str::SmolStr;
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
    Size(f32),
    Corners(Corners),
}

impl From<f32> for ButtonRounded {
    fn from(value: f32) -> Self {
        Self::Size(value)
    }
}

pub struct Button {
    id: ViewKey,
    base: Block,
    focusable: bool,
    icon: Option<Icon>,
    label: Option<SmolStr>,
    children: Vec<Widget>,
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
    tooltip: Option<SmolStr>,
    aria_label: Option<SmolStr>,
    on_activate: Option<ClickHandler>,
    on_hover: Option<super::ToggleHandler>,
    press_then: Option<super::popover::SheetToggle>,
    focus: Option<crate::session::Focus>,
    motion: Option<crate::motion::owned::Owned>,
}

pub(crate) type ClickHandler = Rc<dyn Fn(&Activation, &mut Surface, &mut ClientUi)>;

const CHIP_HEIGHT: f32 = 28.;

impl Button {
    pub fn new(id: impl Into<ViewKey>) -> Self {
        let id = id.into();
        Self {
            base: block().id(id.clone()),
            focusable: true,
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
            on_activate: None,
            on_hover: None,
            press_then: None,
            focus: None,
            motion: None,
        }
    }
    pub fn new_dbg(id: impl Into<SmolStr>) -> Self {
        let id = id.into();
        Self::new(id.clone()).dbg(id.as_str())
    }
    crate::builders!(flag => pub outline, pub square, pub compact);
    crate::builders!(val => pub touch(bool), pub loading(bool), pub disabled(bool), pub selected(bool));
    crate::builders!(opt_str => pub label, pub tooltip, pub aria_label);
    crate::builders!(into into => pub icon(impl Into<Icon>));
    crate::builders!(rc => pub on_activate(impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static), pub on_hover(impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static));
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
    pub fn aria_tooltip(self, text: impl Into<SmolStr>) -> Self {
        let text = text.into();
        self.aria_label(text.clone()).tooltip(text)
    }
    pub fn unavailable(self, why: impl Into<SmolStr>) -> Self {
        let mut this = self.disabled(true).aria_tooltip(why);
        this.explains = true;
        this
    }
    pub fn icon_tip(self, icon: impl Into<Icon>, tip: impl Into<SmolStr>) -> Self {
        self.icon(icon).tooltip(tip)
    }
    pub fn icon_aria_tip(self, icon: impl Into<Icon>, tip: impl Into<SmolStr>) -> Self {
        self.icon(icon).aria_tooltip(tip)
    }
    pub(crate) fn click<V: 'static>(
        self,
        cx: &mut crate::session::ModelCx<V>,
        handler: impl Fn(&mut V, &Activation, &mut Surface, &mut crate::session::ModelCx<V>) + 'static,
    ) -> Self {
        self.on_activate(cx.handler(handler))
    }
    pub(crate) fn click_copy(self, text: impl Into<String>) -> Self {
        let text = text.into();
        self.on_activate(move |_, _, cx| cx.copy_text(text.clone()))
    }
    pub(crate) fn click_url(self, url: impl Into<String>) -> Self {
        let url = url.into();
        self.on_activate(move |_, _, cx| cx.open_url(&url))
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
    pub fn rounded(mut self, rounded: impl Into<f32>) -> Self {
        self.rounded = ButtonRounded::Size(rounded.into());
        self
    }
    pub fn rounded_corners(mut self, corners: Corners) -> Self {
        self.rounded = ButtonRounded::Corners(corners);
        self
    }
    pub fn focusable(mut self, focusable: bool) -> Self {
        self.focusable = focusable;
        self
    }
    pub fn track_focus(mut self, handle: &crate::session::Focus) -> Self {
        self.focus = Some(handle.clone());
        self
    }
    pub(crate) fn motion(mut self, motion: &crate::motion::owned::Owned) -> Self {
        self.motion = Some(motion.scope(format!("button:{}", self.id)));
        self
    }
    pub(crate) fn expanded(mut self, value: bool) -> Self {
        self.selected |= value;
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

impl Sizable for Button {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}

impl Decorate for Button {
    fn style(&mut self) -> &mut Skin {
        self.base.style()
    }
}

impl Container for Button {
    fn children_mut(&mut self) -> &mut Vec<crate::scene::Widget> {
        &mut self.children
    }
}

impl Interactive for Button {
    fn input(&mut self) -> &mut Input {
        self.base.input()
    }
}

impl Control for Button {
    fn compose(mut self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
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
        let fg = self.base.skin.props.color.unwrap_or(fg);
        let dimmed = self.base.skin.props.opacity * dimmed;
        let (bg, border) = match (is_hovered, self.selected) {
            (true, _) => (hover, border),
            (false, true) => (theme.muted, theme.primary),
            (false, false) => (bg, border),
        };
        let glide = |channel, colour, window: &mut Surface, cx: &mut ClientUi| {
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
            && (self.on_activate.is_some() || self.press_then.is_some()))
        .then(|| {
            let (on_activate, then) = (self.on_activate, self.press_then);
            move |event: &Activation, window: &mut Surface, cx: &mut ClientUi| {
                if let Some(handler) = &on_activate {
                    handler(event, window, cx);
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
            let build = move |shown: &SmolStr, _: &mut Surface, _: &mut ClientUi| match current
                .take()
                .filter(|_| *shown == glyph)
            {
                Some(icon) => icon.widget(),
                None => leaving.clone().path(shown.clone()).widget(),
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
        let content = crate::scene::hstack()
            .fill()
            .items_center()
            .justify_center()
            .map_view(|this| match self.size {
                Size::XSmall | Size::Small => this.gap(4.0),
                _ => this.gap(8.0),
            })
            .when_some(icon, |this, icon| {
                this.child(
                    crate::kids!(block().fixed(), icon, if spinning > 0. => block()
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
            .role(fuju::Role::Button)
            .when(self.focusable && !self.disabled && !self.loading, |this| {
                this.focus_target(&focus)
            })
            .when(press.is_some(), |this| this.pointer())
            .disabled(self.disabled || self.loading)
            .aria_selected(self.selected)
            .when_some(accessibility_label, |this, label| this.aria_label(label))
            .opacity(dimmed)
            .horizontal()
            .flex_shrink(0.)
            .items_center()
            .justify_center()
            .corners(corners)
            .when(self.chip, |this| this.height(CHIP_HEIGHT).pad_x(8.0))
            .when(!self.chip && icon_only, |this| match self.size {
                Size::XSmall => this.size(20.0),
                Size::Small => this.size(24.0),
                Size::Size(v) => this.size(v),
                _ => this.size(32.0),
            })
            .when(
                !self.chip && !icon_only && !matches!(self.variant, ButtonVariant::Text),
                |this| match self.size {
                    Size::XSmall => this.height(20.0).pad_x(6.),
                    Size::Small => this.height(24.0).pad_x(10.),
                    Size::Size(v) => this.height(v).pad_x(v * 0.2 + 2.),
                    _ => this
                        .height(32.0)
                        .pad_x(if self.compact { 10. } else { 12. }),
                },
            )
            .when(self.touch, |this| {
                this.min_width(if self.touch_in_row {
                    crate::material::TOUCH_ROW_ACTION_WIDTH
                } else {
                    crate::material::TOUCH_TARGET
                })
                .min_height(crate::material::TOUCH_TARGET)
            })
            .when(
                matches!(self.variant, ButtonVariant::Default) || self.outline,
                |this| this.border(1.),
            )
            .border_color(border)
            .background(bg)
            .ink(fg)
            .when_some(press, |this, f| this.on_activate(f))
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
            .map_view(|this| {
                if self.explains {
                    block()
                        .fixed()
                        .child(this.pointer_events(fuju::PointerEvents::None))
                } else {
                    this
                }
            })
            .when_some(self.tooltip, |this, text| {
                this.with_tooltip_on(self.explains, move |_, _| super::Tooltip::new(text.clone()))
            });
        crate::motion::focus_ring::Ringed::new(button, &focus, corners, cx).opacity(dimmed)
    }
}

pub(crate) fn close_button(id: &'static str, tooltip: impl Into<SmolStr>) -> Button {
    Button::new_dbg(id)
        .stop_press()
        .ghost_sm_compact()
        .icon_aria_tip(crate::icon::IconName::Close, tooltip)
}

pub(crate) fn tinted(fill: fuju::Color, tint: fuju::Color) -> fuju::Color {
    crate::motion::Colour(fill)
        .interpolate(
            crate::motion::Colour(fuju::Color { a: 255, ..tint }),
            f32::from(tint.a) / 255.,
        )
        .0
}

struct Clocks {
    id: ViewKey,
    motion: Option<crate::motion::owned::Owned>,
}

impl Clocks {
    fn clock(&self) -> crate::motion::Clock<'_> {
        crate::motion::Clock::from(self.motion.as_ref())
    }

    fn channel(&self, channel: &'static str) -> ViewKey {
        ViewKey::Child(std::sync::Arc::new(self.id.clone()), channel.into())
    }

    fn transition<T>(
        &self,
        channel: &'static str,
        target: T,
        window: &mut Surface,
        cx: &mut ClientUi,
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
