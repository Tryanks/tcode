use crate::ui_prelude::*;
use gpui::{RenderOnce, StyleRefinement};
use gpui_base::StyledExt as _;
use gpui_base::{SwitchThumb, SwitchTrack};

#[derive(IntoElement)]
pub struct Switch {
    id: ElementId,
    style: StyleRefinement,
    checked: bool,
    disabled: bool,
    small: bool,
    label: Option<SharedString>,
    aria_label: Option<SharedString>,
    on_click: Option<super::ToggleHandler>,
    tooltip: Option<SharedString>,
}

impl Switch {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            style: StyleRefinement::default(),
            checked: false,
            disabled: false,
            small: false,
            label: None,
            aria_label: None,
            on_click: None,
            tooltip: None,
        }
    }
    crate::builders!(val => pub checked(bool), pub disabled(bool));
    crate::builders!(flag => pub small);
    crate::builders!(into into => pub label(impl Into<SharedString>), pub aria_label(impl Into<SharedString>), pub tooltip(impl Into<SharedString>));
    crate::builders!(rc => pub on_click(impl Fn(&bool, &mut Window, &mut App) + 'static));
}
crate::impl_styled!(Switch => style);

impl RenderOnce for Switch {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let checked = self.checked;
        let (width, height, thumb) = if self.small {
            (px(28.), px(16.), px(12.))
        } else {
            (px(36.), px(20.), px(16.))
        };
        let inset = px(2.);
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
                width - thumb - inset * 2
            } else {
                px(0.)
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
        gpui_base::Switch::new(self.id.clone())
            .track_focus(&focus)
            .checked(checked)
            .disabled(self.disabled)
            .when_some(
                self.aria_label.or_else(|| self.label.clone()),
                |this, label| this.accessibility_label(label),
            )
            .when_some(self.on_click, |this, handler| {
                this.on_change(move |next, _, window, cx| handler(&next, window, cx))
            })
            .h_flex()
            .gap_2()
            .items_center()
            .refine_style(&self.style)
            .child(crate::motion::focus_ring::Ringed::new(
                SwitchTrack::new((self.id, "track"))
                    .checked(checked)
                    .disabled(self.disabled)
                    .w(width)
                    .h(height)
                    .rounded(height)
                    .flex()
                    .items_center()
                    .border(inset)
                    .border_color(cx.theme().background.opacity(0.))
                    .bg(track_bg)
                    .opacity(opacity)
                    .child(
                        SwitchThumb::new(checked)
                            .disabled(self.disabled)
                            .size(thumb)
                            .rounded(height)
                            .bg(thumb_bg)
                            .left(thumb_left),
                    )
                    .when_some(self.tooltip, |this, text| this.with_text_tooltip(text)),
                &focus,
                crate::motion::focus_ring::corners(height),
                cx,
            ))
            .when_some(self.label, |this, label| {
                this.child(div().line_height(height).child(label))
            })
    }
}
