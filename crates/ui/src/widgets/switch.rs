use crate::scene::Decorate as _;
use crate::scene::{Control, Skin};
use crate::ui_prelude::*;

pub struct Switch {
    id: ViewKey,
    style: Skin,
    checked: bool,
    disabled: bool,
    small: bool,
    label: Option<SmolStr>,
    aria_label: Option<SmolStr>,
    on_activate: Option<super::ToggleHandler>,
    tooltip: Option<SmolStr>,
}

impl Switch {
    pub fn new(id: impl Into<ViewKey>) -> Self {
        Self {
            id: id.into(),
            style: Skin::default(),
            checked: false,
            disabled: false,
            small: false,
            label: None,
            aria_label: None,
            on_activate: None,
            tooltip: None,
        }
    }
    crate::builders!(val => pub checked(bool), pub disabled(bool));
    crate::builders!(flag => pub small);
    crate::builders!(into into => pub label(impl Into<SmolStr>), pub aria_label(impl Into<SmolStr>), pub tooltip(impl Into<SmolStr>));
    crate::builders!(rc => pub on_activate(impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static));
}
crate::impl_styled!(Switch => style);

impl Control for Switch {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let checked = self.checked;
        let (width, height, thumb) = if self.small {
            (28., 16., 12.)
        } else {
            (36., 20., 16.)
        };
        let inset = 2.;
        let checked_bg = cx.theme().primary;
        let unchecked_bg = if self.small {
            cx.theme().border
        } else {
            cx.theme().muted
        };
        let thumb_bg = cx.theme().background;
        let track_bg = crate::motion::step(
            (self.id.clone(), "track-bg"),
            if checked { checked_bg } else { unchecked_bg },
            window,
            cx,
        );
        let thumb_left = crate::motion::step(
            (self.id.clone(), "thumb-left"),
            if checked {
                width - thumb - inset * 2.
            } else {
                0.
            },
            window,
            cx,
        );
        let opacity = crate::motion::step(
            (self.id.clone(), "dim"),
            if self.disabled { 0.5 } else { 1. },
            window,
            cx,
        );
        let focus = crate::motion::focus_ring::handle(&self.id, window, cx);
        hstack()
            .id(self.id.clone())
            .role(fuju::Role::Switch)
            .when(!self.disabled, |this| this.focus_target(&focus).pointer())
            .checked(checked)
            .disabled(self.disabled)
            .when_some(
                self.aria_label.or_else(|| self.label.clone()),
                |this, label| this.aria_label(label),
            )
            .when_some(
                self.on_activate.filter(|_| !self.disabled),
                |this, handler| this.on_activate(move |_, w, cx| handler(&!checked, w, cx)),
            )
            .gap(8.0)
            .items_center()
            .refine_style(&self.style)
            .child(crate::motion::focus_ring::Ringed::new(
                block()
                    .id((self.id, "track"))
                    .width(width)
                    .height(height)
                    .round(height)
                    .horizontal()
                    .items_center()
                    .border(inset)
                    .border_color(cx.theme().background.opacity(0.))
                    .background(track_bg)
                    .opacity(opacity)
                    .child(
                        block()
                            .size(thumb)
                            .round(height)
                            .background(thumb_bg)
                            .left(thumb_left),
                    )
                    .when_some(self.tooltip, |this, text| this.with_text_tooltip(text)),
                &focus,
                fuju::Corners::all(height),
                cx,
            ))
            .when_some(self.label, |this, label| {
                this.child(block().line_height(height).child(label))
            })
    }
}
