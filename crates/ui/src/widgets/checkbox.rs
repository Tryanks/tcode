use crate::scene::Input;
use crate::scene::{Control, Skin, fraction};
use crate::sizing::{Sizable, Size};
use crate::ui_prelude::*;

use crate::scene::Decorate as _;

pub struct Checkbox {
    id: ViewKey,
    base: Block,
    style: Skin,
    label: Option<SmolStr>,
    aria_label: Option<SmolStr>,
    children: Vec<Widget>,
    checked: bool,
    disabled: bool,
    size: Size,
    on_activate: Option<super::ToggleHandler>,
}

impl Checkbox {
    pub fn new(id: impl Into<ViewKey>) -> Self {
        let id = id.into();
        Self {
            base: block().id(id.clone()),
            id,
            style: Skin::default(),
            label: None,
            aria_label: None,
            children: Vec::new(),
            checked: false,
            disabled: false,
            size: Size::Medium,
            on_activate: None,
        }
    }
    crate::builders!(val => pub checked(bool), pub disabled(bool));
    crate::builders!(into into => pub label(impl Into<SmolStr>), pub aria_label(impl Into<SmolStr>));
    crate::builders!(rc => pub on_activate(impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static));
}
impl Sizable for Checkbox {
    fn with_size(mut self, size: impl Into<Size>) -> Self {
        self.size = size.into();
        self
    }
}
crate::impl_styled!(Checkbox => style);
impl Container for Checkbox {
    fn children_mut(&mut self) -> &mut Vec<crate::scene::Widget> {
        &mut self.children
    }
}
impl Interactive for Checkbox {
    fn input(&mut self) -> &mut Input {
        self.base.input()
    }
}

impl Control for Checkbox {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let checked = self.checked;
        let indicator_size = match self.size {
            Size::XSmall => 12.,
            Size::Small => 14.,
            Size::Large => 18.,
            Size::Size(v) => v,
            Size::Medium => 16.,
        };
        let label = self.label.clone();
        let (rest_bg, rest_border, primary) =
            (cx.theme().background, cx.theme().input, cx.theme().primary);
        let bg = crate::motion::step(
            (self.id.clone(), "box-bg"),
            if checked { primary } else { rest_bg },
            window,
            cx,
        );
        let border = crate::motion::step(
            (self.id.clone(), "box-border"),
            if checked { primary } else { rest_border },
            window,
            cx,
        );
        let check = crate::motion::step(
            (self.id.clone(), "check"),
            if checked { 1. } else { 0. },
            window,
            cx,
        );
        let check_scale = 0.5 + 0.5 * check;
        let dim = crate::motion::step(
            (self.id.clone(), "dim"),
            if self.disabled { 1. } else { 0. },
            window,
            cx,
        );
        let label_color = crate::motion::step(
            (self.id.clone(), "label"),
            if self.disabled {
                cx.theme().muted_foreground
            } else {
                cx.theme().foreground
            },
            window,
            cx,
        );
        let focus = crate::motion::focus_ring::handle(&self.id, window, cx);
        let radius = cx.theme().tokens.radius.sm;
        self.base
            .role(fuju::Role::CheckBox)
            .when(!self.disabled, |this| this.focus_target(&focus).pointer())
            .checked(checked)
            .disabled(self.disabled)
            .when_some(label.clone().or(self.aria_label), |this, label| {
                this.aria_label(label)
            })
            .when_some(
                self.on_activate.filter(|_| !self.disabled),
                |this, handler| this.on_activate(move |_, w, cx| handler(&!checked, w, cx)),
            )
            .horizontal()
            .gap(8.0)
            .items_start()
            .line_height(fraction(1.))
            .ink(label_color)
            .refine_style(&self.style)
            .child(crate::motion::focus_ring::Ringed::new(
                block()
                    .center()
                    .size(indicator_size)
                    .flex_shrink(0.)
                    .border(1.)
                    .round(radius)
                    .background(bg)
                    .border_color(border)
                    .opacity(1. - 0.5 * dim)
                    .child_if(check > 0., || {
                        Icon::new(IconName::Check)
                            .with_size(Size::Size(indicator_size))
                            .ink(cx.theme().primary_foreground.opacity(check))
                            .transform(fuju::Affine::scale(check_scale, check_scale))
                    }),
                &focus,
                fuju::Corners::all(radius),
                cx,
            ))
            .when_some(label, |this, label| {
                this.child(block().min_width(0.0).child(label))
            })
            .children(self.children)
    }
}
