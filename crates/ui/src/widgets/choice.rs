use crate::ui_prelude::*;
use crate::widgets::tabs::{
    Glide, item_key, label_color, outlined_segment, outlined_track, segment, segment_list,
    segmented_track,
};
use gpui::{Axis, RenderOnce, StyleRefinement};
use gpui_base::{Radio, RadioGroup, StyledExt as _};
use std::rc::Rc;

type SelectHandler = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct Choice {
    id: ElementId,
    label: SharedString,
    selected: bool,
    disabled: bool,
    recommended: bool,
    on_select: Option<SelectHandler>,
}

impl Choice {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            selected: false,
            disabled: false,
            recommended: false,
            on_select: None,
        }
    }
    crate::builders!(val => pub selected(bool), pub disabled(bool), pub recommended(bool));
    crate::builders!(rc => pub on_select(impl Fn(&mut Window, &mut App) + 'static));
}

#[derive(IntoElement)]
pub struct ChoiceGroup {
    id: ElementId,
    compact: bool,
    outlined: bool,
    aria_label: Option<SharedString>,
    choices: Vec<Choice>,
    style: StyleRefinement,
}

impl ChoiceGroup {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            compact: false,
            outlined: false,
            aria_label: None,
            choices: Vec::new(),
            style: StyleRefinement::default(),
        }
    }
    crate::builders!(val => pub compact(bool));
    crate::builders!(flag => pub outlined);
    crate::builders!(into into => pub aria_label(impl Into<SharedString>));
    pub fn choice(mut self, choice: Choice) -> Self {
        self.choices.push(choice);
        self
    }
    pub fn choices(mut self, choices: impl IntoIterator<Item = Choice>) -> Self {
        self.choices.extend(choices);
        self
    }
}

crate::impl_styled!(ChoiceGroup => style);

impl RenderOnce for ChoiceGroup {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            compact,
            outlined,
            aria_label,
            choices,
            style,
        } = self;
        let count = choices.len();
        let selected = choices.iter().position(|choice| choice.selected);
        let dim = selected.is_some_and(|ix| choices[ix].disabled);
        let glide = Glide::new(
            &id,
            selected.map(|ix| item_key(&choices[ix].id)),
            window,
            cx,
        );
        let radios: Vec<_> = choices
            .into_iter()
            .enumerate()
            .map(|(ix, choice)| {
                render_choice(choice, ix, count, compact, outlined, &glide, window, cx)
            })
            .collect();
        let pill = if outlined {
            glide.flat_pill(cx)
        } else {
            glide.pill(dim, cx)
        };
        let group = kids!(
            RadioGroup::new(id.clone())
                .axis(Axis::Horizontal)
                .when_some(aria_label, |this, label| this.aria_label(label)),
            pill,
            ..radios
        )
        .relative();
        if outlined {
            return outlined_track(id.clone(), group, compact, cx)
                .dbg(id.to_string())
                .refine_style(&style)
                .into_any_element();
        }
        segmented_track(id.clone(), segment_list(group), compact, cx)
            .dbg(id.to_string())
            .refine_style(&style)
            .into_any_element()
    }
}

#[allow(clippy::too_many_arguments)]
fn render_choice(
    choice: Choice,
    ix: usize,
    count: usize,
    compact: bool,
    outlined: bool,
    glide: &Glide,
    window: &mut Window,
    cx: &mut App,
) -> crate::motion::focus_ring::Ringed {
    let Choice {
        id,
        label,
        selected,
        disabled,
        recommended,
        on_select,
    } = choice;
    let (hovered, on_hover) = crate::motion::hovered((id.clone(), "hover"), window, cx);
    let lit = hovered && !selected && !disabled;
    let target = if selected || lit {
        cx.theme().foreground
    } else {
        cx.theme().muted_foreground
    };
    let fg = label_color(&id, "fg", target, window, cx);
    let opacity = crate::motion::step(
        (id.clone(), "dim"),
        if disabled { 0.5 } else { 1. },
        window,
        cx,
    );
    let muted = cx.theme().muted;
    let hover_fill = label_color(
        &id,
        "hover-fill",
        if lit { muted } else { muted.opacity(0.) },
        window,
        cx,
    );
    let focus = crate::motion::focus_ring::handle(&id, window, cx);
    let accessible: SharedString = if recommended {
        tr_s!("choice.recommended_option", label = label.clone()).into()
    } else {
        label.clone()
    };
    let selector = id.to_string();
    let key = item_key(&id);
    let radio = Radio::new(id)
        .dbg(selector)
        .checked(selected)
        .disabled(disabled)
        .set_position(ix + 1, count)
        .accessibility_label(accessible)
        .track_focus(&focus)
        .flex()
        .items_center()
        .px(px(match (compact, outlined) {
            (true, _) => 14.,
            (false, true) => 8.,
            (false, false) => 12.,
        }))
        .gap(px(if compact { 8. } else { 6. }))
        .text_body(compact, cx)
        .map(|radio| match (outlined, selected) {
            (false, _) => radio.font_medium(),
            (true, true) => radio.font_semibold(),
            (true, false) => radio.font_normal(),
        })
        .whitespace_nowrap()
        .text_color(fg)
        .when(!disabled, |this| this.cursor_pointer())
        .on_hover(on_hover)
        .opacity(opacity)
        .when_some(on_select.filter(|_| !disabled), |this, handler| {
            this.on_change(move |_, _, window, cx| handler(window, cx))
        })
        .child(div().flex_none().child(super::fade_text(label)))
        .when(recommended, |this| {
            this.child(Icon::new(IconName::Star).flex_none())
                .with_text_tooltip(tr!("choice.recommended"))
        });
    let radio = if outlined {
        outlined_segment(radio, hover_fill, cx)
    } else {
        segment(radio, hover_fill, compact, cx)
    };
    let mut radio = glide.measure(key, radio);
    let corners = radio.style().corner_radii.clone();
    crate::motion::focus_ring::Ringed::new(radio, &focus, corners, cx)
}
