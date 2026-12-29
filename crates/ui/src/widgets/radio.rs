use crate::dsl::{DbgExt as _, StyledUiExt as _};
use crate::{theme::ActiveTheme as _, typography::TextRole as _};
use gpui::{
    AnyElement, App, ElementId, IntoElement, ParentElement as _, RenderOnce, SharedString,
    StatefulInteractiveElement as _, Styled as _, Window, div, prelude::FluentBuilder, px,
};
use gpui_base::{Radio, RadioGroup, StyledExt as _, v_flex};
use std::rc::Rc;

const INDICATOR: f32 = 16.;

type SelectHandler = Rc<dyn Fn(&mut Window, &mut App)>;

pub struct RadioOption {
    id: ElementId,
    title: SharedString,
    description: Option<SharedString>,
    badge: Option<AnyElement>,
    selected: bool,
    on_select: Option<SelectHandler>,
}

impl RadioOption {
    pub fn new(id: impl Into<ElementId>, title: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: None,
            badge: None,
            selected: false,
            on_select: None,
        }
    }

    crate::builders!(into into => pub description(impl Into<SharedString>));
    crate::builders!(into into_any_element => pub badge(impl IntoElement));
    crate::builders!(val => pub selected(bool));
    crate::builders!(rc => pub on_select(impl Fn(&mut Window, &mut App) + 'static));
}

impl FluentBuilder for RadioOption {}

#[derive(IntoElement)]
pub struct RadioList {
    id: ElementId,
    compact: bool,
    disabled: bool,
    flat: bool,
    options: Vec<RadioOption>,
}

impl RadioList {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            compact: false,
            disabled: false,
            flat: false,
            options: Vec::new(),
        }
    }

    crate::builders!(val => pub compact(bool), pub disabled(bool), pub flat(bool));

    pub fn options(mut self, options: impl IntoIterator<Item = RadioOption>) -> Self {
        self.options.extend(options);
        self
    }
}

impl RenderOnce for RadioList {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let size = self.options.len();
        let last = size.saturating_sub(1);
        let mut group = RadioGroup::new(self.id.clone()).w_full();
        for (index, option) in self.options.into_iter().enumerate() {
            let row = option_row(
                option,
                (index, size),
                self.compact,
                self.disabled,
                self.flat,
                window,
                cx,
            );
            group = group.child(row);
            if index != last && !self.flat {
                group = group.child(crate::material::row_hairline(
                    px(crate::material::CARD_INSET),
                    cx,
                ));
            }
        }
        group
    }
}

fn option_row(
    option: RadioOption,
    (index, size): (usize, usize),
    compact: bool,
    disabled: bool,
    flat: bool,
    window: &mut Window,
    cx: &mut App,
) -> impl IntoElement {
    let id = option.id.clone();
    let primary = cx.theme().primary;
    let border = crate::motion::step(
        (id.clone(), "radio-border"),
        if option.selected {
            primary
        } else {
            cx.theme().input
        },
        window,
        cx,
    );
    let dot = crate::motion::step(
        (id.clone(), "radio-dot"),
        if option.selected { 1. } else { 0. },
        window,
        cx,
    );
    let focus = crate::motion::focus_ring::handle(&id, window, cx);
    let indicator = crate::motion::focus_ring::Ringed::new(
        div()
            .flex_none()
            .size(px(INDICATOR))
            .rounded_full()
            .border_1()
            .border_color(border)
            .bg(cx.theme().background)
            .center()
            .child(
                div()
                    .size(px(INDICATOR / 2. * (0.4 + 0.6 * dot)))
                    .rounded_full()
                    .bg(primary.opacity(dot)),
            ),
        &focus,
        crate::motion::focus_ring::corners(px(INDICATOR / 2.)),
        cx,
    );
    let on_select = option.on_select.clone();
    let title_line = cx.theme().tokens.typography.md.line_height;
    crate::kids!(
        Radio::new(id.clone())
            .dbg(id.to_string())
            .track_focus(&focus)
            .checked(option.selected)
            .disabled(disabled)
            .set_position(index + 1, size)
            .accessibility_label(option.title.clone())
            .when_some(on_select.filter(|_| !disabled), |radio, handler| {
                radio.on_change(move |_, _, window, cx| handler(window, cx))
            })
            .when_some(
                option.on_select.filter(|_| option.selected && !disabled),
                |radio, handler| radio.on_click(move |_, window, cx| handler(window, cx)),
            )
            .h_flex()
            .w_full()
            .min_h(px(crate::material::TOUCH_TARGET))
            .px(px(crate::material::CARD_INSET))
            .py(px(10.))
            .gap_md(cx)
            .items_start()
            .relative()
            .when(flat, |row| {
                row.px_0().py(px(4.)).when(!compact, |row| row.min_h_0())
            })
            .when(!disabled, |row| {
                row.cursor_pointer().when(!flat, |row| {
                    row.child(crate::material::row_hover(px(0.), cx))
                })
            })
            .when(disabled, |row| row.opacity(0.5)),
        div().h(title_line).flex().items_center().child(indicator),
        crate::kids!(
            v_flex().grow_min().gap_0p5(),
            crate::kids!(
                gpui_base::h_flex().gap_2().items_center(),
                div().min_w_0().text_body(compact, cx).child(option.title),
                ..option.badge
            ),
            ..option
                .description
                .map(|text| crate::typography::secondary(text, compact, cx))
        )
    )
}
