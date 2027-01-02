use crate::scene::{Control, Skin};
use crate::ui_prelude::*;
use crate::widgets::tabs::{
    Glide, item_key, label_color, outlined_segment, outlined_track, segment, segment_list,
    segmented_track,
};

use std::rc::Rc;

type SelectHandler = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

pub struct Choice {
    id: ViewKey,
    label: SmolStr,
    selected: bool,
    disabled: bool,
    recommended: bool,
    on_select: Option<SelectHandler>,
}

impl Choice {
    pub fn new(id: impl Into<ViewKey>, label: impl Into<SmolStr>) -> Self {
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
    crate::builders!(rc => pub on_select(impl Fn(&mut Surface, &mut ClientUi) + 'static));
}

pub struct ChoiceGroup {
    id: ViewKey,
    compact: bool,
    outlined: bool,
    aria_label: Option<SmolStr>,
    choices: Vec<Choice>,
    style: Skin,
}

impl ChoiceGroup {
    pub fn new(id: impl Into<ViewKey>) -> Self {
        Self {
            id: id.into(),
            compact: false,
            outlined: false,
            aria_label: None,
            choices: Vec::new(),
            style: Skin::default(),
        }
    }
    crate::builders!(val => pub compact(bool));
    crate::builders!(flag => pub outlined);
    crate::builders!(into into => pub aria_label(impl Into<SmolStr>));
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

impl Control for ChoiceGroup {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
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
            hstack()
                .id(id.clone())
                .role(fuju::Role::RadioGroup)
                .when_some(aria_label, |this, label| this.aria_label(label)),
            pill,
            ..radios
        );
        if outlined {
            return glide
                .follow(outlined_track(id.clone(), group, compact, cx))
                .dbg(id.to_string())
                .refine_style(&style)
                .widget();
        }
        glide
            .follow(segmented_track(
                id.clone(),
                segment_list(group),
                compact,
                cx,
            ))
            .dbg(id.to_string())
            .refine_style(&style)
            .widget()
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
    window: &mut Surface,
    cx: &mut ClientUi,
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
    let accessible: SmolStr = if recommended {
        tr_s!("choice.recommended_option", label = label.clone()).into()
    } else {
        label.clone()
    };
    let selector = id.to_string();
    let key = item_key(&id);
    let radio = hstack()
        .id(id)
        .role(fuju::Role::RadioButton)
        .dbg(selector)
        .checked(selected)
        .disabled(disabled)
        .set_position(ix + 1, count)
        .aria_label(accessible)
        .when(!disabled, |this| this.focus_target(&focus))
        .horizontal()
        .items_center()
        .pad_x(match (compact, outlined) {
            (true, _) => 14.,
            (false, true) => 8.,
            (false, false) => 12.,
        })
        .gap(if compact { 8. } else { 6. })
        .text_body(compact, cx)
        .map_view(|radio| match (outlined, selected) {
            (false, _) => radio.font_medium(),
            (true, true) => radio.font_semibold(),
            (true, false) => radio.font_normal(),
        })
        .single_line()
        .ink(fg)
        .when(!disabled, |this| this.pointer())
        .on_hover(on_hover)
        .opacity(opacity)
        .when_some(on_select.filter(|_| !disabled), |this, handler| {
            this.on_activate(move |_, window, cx| handler(window, cx))
        })
        .child(block().fixed().child(super::fade_text(label)))
        .when(recommended, |this| {
            this.child(Icon::new(IconName::Star).fixed())
                .with_text_tooltip(tr!("choice.recommended"))
        });
    let radio = if outlined {
        outlined_segment(radio, hover_fill, cx)
    } else {
        segment(radio, hover_fill, compact, cx)
    };
    let mut radio = glide.measure(key, radio);
    let corners = radio.style().props.corners;
    crate::motion::focus_ring::Ringed::new(radio, &focus, corners, cx)
}
