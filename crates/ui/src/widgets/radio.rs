use crate::dsl::{DbgExt as _, StyledUiExt as _};
use crate::scene::Interactive as _;
use crate::scene::{
    Block, Build, Container as _, Control, Decorate as _, IntoWidget, ViewKey, Widget, block,
};
use crate::scene::{hstack, vstack};
use crate::session::{ClientUi, Surface};
use crate::{
    theme::{ActiveTheme as _, Theme},
    typography::TextRole as _,
};
use smol_str::SmolStr;
use std::rc::Rc;

const INDICATOR: f32 = 16.;

type SelectHandler = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

pub struct RadioOption {
    id: ViewKey,
    title: SmolStr,
    description: Option<SmolStr>,
    badge: Option<Widget>,
    selected: bool,
    on_select: Option<SelectHandler>,
}

impl RadioOption {
    pub fn new(id: impl Into<ViewKey>, title: impl Into<SmolStr>) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: None,
            badge: None,
            selected: false,
            on_select: None,
        }
    }

    crate::builders!(into into => pub description(impl Into<SmolStr>));
    crate::builders!(into widget => pub badge(impl IntoWidget));
    crate::builders!(val => pub selected(bool));
    crate::builders!(rc => pub on_select(impl Fn(&mut Surface, &mut ClientUi) + 'static));
}

pub struct RadioList {
    id: ViewKey,
    compact: bool,
    disabled: bool,
    flat: bool,
    options: Vec<RadioOption>,
}

impl RadioList {
    pub fn new(id: impl Into<ViewKey>) -> Self {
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

impl Control for RadioList {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let size = self.options.len();
        let last = size.saturating_sub(1);
        let mut group = vstack()
            .id(self.id)
            .role(fuju::Role::RadioGroup)
            .fill_width();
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
                    crate::material::CARD_INSET,
                    cx,
                ));
            }
        }
        group
    }
}

pub(crate) fn indicator(theme: &Theme, border: fuju::Color, dot: f32) -> Block {
    block()
        .fixed()
        .size(INDICATOR)
        .pill()
        .border(1.)
        .border_color(border)
        .background(theme.background)
        .center()
        .child(
            block()
                .size(INDICATOR / 2. * (0.4 + 0.6 * dot))
                .pill()
                .background(theme.primary.opacity(dot)),
        )
}

fn option_row(
    option: RadioOption,
    (index, size): (usize, usize),
    compact: bool,
    disabled: bool,
    flat: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> impl IntoWidget {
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
        indicator(cx.theme(), border, dot),
        &focus,
        fuju::Corners::all(INDICATOR / 2.),
        cx,
    );
    let on_select = option.on_select.clone();
    let title_line = cx.theme().tokens.typography.md.line_height;
    crate::kids!(
        hstack()
            .id(id.clone())
            .role(fuju::Role::RadioButton)
            .dbg(id.to_string())
            .when(!disabled, |this| this.focus_target(&focus))
            .checked(option.selected)
            .disabled(disabled)
            .set_position(index + 1, size)
            .aria_label(option.title.clone())
            .when_some(on_select.filter(|_| !disabled), |radio, handler| radio
                .on_activate(move |_, w, cx| handler(w, cx)))
            .fill_width()
            .min_height(crate::material::TOUCH_TARGET)
            .pad_x(crate::material::CARD_INSET)
            .pad_y(10.)
            .gap_md(cx)
            .items_start()
            .when(flat, |row| {
                row.pad_x(0.0)
                    .pad_y(4.)
                    .when(!compact, |row| row.min_height(0.0))
            })
            .when(!disabled, |row| {
                row.pointer()
                    .when(!flat, |row| row.child(crate::material::row_hover(0., cx)))
            })
            .when(disabled, |row| row.opacity(0.5)),
        block()
            .height(title_line)
            .horizontal()
            .items_center()
            .child(indicator),
        crate::kids!(
            vstack().grow_min().gap(2.0),
            crate::kids!(
                crate::scene::hstack().gap(8.0).items_center(),
                block()
                    .min_width(0.0)
                    .text_body(compact, cx)
                    .child(option.title),
                ..option.badge
            ),
            ..option
                .description
                .map(|text| crate::typography::secondary(text, compact, cx))
        )
    )
}
