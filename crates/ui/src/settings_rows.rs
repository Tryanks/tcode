use crate::ui_prelude::*;
use std::{cell::Cell, rc::Rc};

use crate::scene::{Activation, Control};
use fuju::Role;

use crate::motion::{GlideState, SizeGlide, owned::Owned, reflow::Reflow};
use crate::widgets::input::InputState;
use crate::widgets::switch::Switch;

pub const FIELD_WIDTH: f32 = 240.;
pub const CONTENT_MAX_WIDTH: f32 = 768.;

pub(crate) fn content_column(
    column: crate::scene::Block,
    compact: bool,
    motion: &Owned,
    window: &mut Surface,
    cx: &ClientUi,
) -> crate::scene::Block {
    let spacing = &cx.theme().tokens.spacing;
    let inset = motion.transition(
        "content-inset",
        if compact {
            crate::material::COMPACT_PAGE_INSET
        } else {
            spacing.xl
        },
        window,
        cx,
    );
    hstack()
        .items_start()
        .fixed()
        .fill_width()
        .justify_center()
        .pad_x(inset)
        .pad_y(spacing.xl)
        .child(
            column
                .width(CONTENT_MAX_WIDTH)
                .max_width(crate::scene::fraction(1.)),
        )
}

pub(crate) fn content_header(
    id: &'static str,
    title: impl IntoWidget,
    close_id: &'static str,
    close_label: impl Into<SmolStr>,
    state: &Model<crate::window_state::WindowState>,
    cx: &ClientUi,
) -> crate::scene::Block {
    let state = state.clone();
    crate::material::bar(id, crate::material::Bar::Strip, false, cx)
        .pad_left(cx.theme().tokens.spacing.xl)
        .child(title)
        .child(
            crate::widgets::button::close_button(close_id, close_label).on_activate(
                move |_, _, cx| {
                    state.update(cx, |state, cx| state.back(cx));
                },
            ),
        )
}

pub fn settings_group(
    caption: impl Into<SmolStr>,
    rows: Vec<Widget>,
    cx: &ClientUi,
) -> crate::scene::Block {
    kids!(
        vstack(),
        crate::material::group_caption(caption, cx),
        crate::material::group(cx).children(rows)
    )
}

pub fn grouped_keyed<T: Clone + 'static, C: std::borrow::BorrowMut<ClientUi>, E: IntoWidget>(
    id: impl Into<crate::scene::ViewKey>,
    items: impl IntoIterator<Item = (SmolStr, T)>,
    window: &mut Surface,
    cx: &mut C,
    mut build: impl FnMut(&SmolStr, &T, &mut Surface, &mut C) -> E,
) -> Widget {
    crate::motion::keyed(id, items, window, cx, |key, value, window, cx| {
        let row = build(key, value, window, cx);
        hairlined(row, std::borrow::Borrow::<ClientUi>::borrow(&*cx))
    })
    .render(vstack().fill_width().margin_top(-1.))
}

pub fn hairlined(row: impl IntoWidget, cx: &ClientUi) -> Widget {
    kids!(
        vstack().fill_width(),
        crate::material::row_hairline(crate::material::CARD_INSET, cx,),
        row
    )
    .widget()
}

pub fn footnote(text: impl Into<SmolStr>, compact: bool, cx: &ClientUi) -> crate::scene::Block {
    block()
        .pad_left(crate::material::CARD_INSET)
        .pad_top(cx.theme().tokens.spacing.sm)
        .text_secondary(compact, cx)
        .child(text.into())
}

pub fn external_link(id: impl Into<SmolStr>, label: SmolStr, url: String) -> Button {
    Button::new(id.into())
        .ghost_xs()
        .icon(IconName::ExternalLink)
        .label(label)
        .click_url(url)
}

pub fn row_labels(
    title: impl Into<SmolStr>,
    description: Option<SmolStr>,
    reset: impl Into<Option<Widget>>,
    compact: bool,
    cx: &ClientUi,
) -> crate::scene::Block {
    kids!(
        vstack().fill_width().grow_min().gap(2.0),
        kids!(
            hstack().min_width(0.0).items_center(),
            block()
                .min_width(0.0)
                .text_body(compact, cx)
                .child(title.into()),
            ..reset.into()
        ),
        ..description.map(|desc| crate::typography::secondary(desc, compact, cx))
    )
}

pub fn reset_action(
    id: impl Into<crate::scene::ViewKey>,
    overridden: bool,
    on_reset: impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static,
) -> Widget {
    ResetAction {
        id: id.into(),
        overridden,
        on_reset: Rc::new(on_reset),
    }
    .widget()
}

struct ResetAction {
    id: crate::scene::ViewKey,
    overridden: bool,
    on_reset: crate::widgets::button::ClickHandler,
}

impl Control for ResetAction {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let Some(shown) =
            crate::motion::shown_if((self.id.clone(), "reset"), self.overridden, window, cx)
        else {
            return crate::empty();
        };
        let label = tr_s!("settings.reset_item");
        let on_reset = self.on_reset;
        let selector = self.id.to_string();
        shown.fade(
            block().pad_left(4.0).child(
                Button::new(self.id)
                    .dbg(selector)
                    .ghost_xs()
                    .icon(IconName::Undo)
                    .tooltip(label.clone())
                    .aria_label(label)
                    .on_activate(move |event, window, cx| {
                        cx.stop_propagation();
                        on_reset(event, window, cx);
                    }),
            ),
        )
    }
}

pub fn row_frame(compact: bool, cx: &ClientUi) -> crate::scene::Block {
    if compact {
        crate::material::group_row_stacked(cx)
    } else {
        crate::material::group_row(cx)
    }
}

pub(crate) struct FlipRow {
    reflow: Reflow,
    height: GlideState,
    field: GlideState,
    fill: Rc<Cell<f32>>,
    own: Rc<Cell<f32>>,
    id: SmolStr,
    inset: f32,
    compact: bool,
}

pub(crate) fn flip_row(motion: &Owned, id: impl Into<SmolStr>, compact: bool) -> FlipRow {
    let id = id.into();
    let reflow = motion.reflow(id.clone(), u64::from(compact));
    flip_row_with(motion, id, reflow, compact)
}

#[cfg(feature = "remote-hosting")]
pub(crate) fn flip_row_in(
    motion: &Owned,
    id: impl Into<SmolStr>,
    compact: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> FlipRow {
    let id = id.into();
    let reflow = motion.reflow_in(id.clone(), u64::from(compact), window, cx);
    FlipRow {
        inset: 0.0,
        ..flip_row_with(motion, id, reflow, compact)
    }
}

fn flip_row_with(motion: &Owned, id: SmolStr, reflow: Reflow, compact: bool) -> FlipRow {
    FlipRow {
        id: id.clone(),
        reflow,
        height: motion.glide_state(format!("{id}-height")),
        field: motion.glide_state(format!("{id}-field")),
        fill: motion.keep(format!("{id}-fill")),
        own: motion.keep(format!("{id}-own")),
        inset: (crate::material::CARD_INSET) * 2.,
        compact,
    }
}

impl FlipRow {
    pub(crate) fn compact(&self) -> bool {
        self.compact
    }

    pub(crate) fn frame(&self, cx: &ClientUi) -> crate::scene::Block {
        row_frame(self.compact, cx)
    }

    pub(crate) fn part(&self, key: &'static str, child: impl IntoWidget) -> Widget {
        self.reflow.part(key, child)
    }

    pub(crate) fn row(
        &self,
        labels: impl IntoWidget,
        control: impl IntoWidget,
        cx: &ClientUi,
    ) -> crate::scene::Block {
        kids!(
            self.frame(cx),
            self.part("labels", labels),
            self.part("control", control)
        )
    }

    pub(crate) fn field(&self, field: impl IntoWidget, cx: &ClientUi) -> crate::scene::Block {
        self.glide_field(
            field,
            (self.fill.get(), |frame| frame.fill_width()),
            (FIELD_WIDTH, |frame| frame.width(FIELD_WIDTH)),
            cx,
        )
    }

    #[cfg(feature = "remote-hosting")]
    pub(crate) fn field_among(
        &self,
        field: impl IntoWidget,
        beside: f32,
        cx: &ClientUi,
    ) -> crate::scene::Block {
        self.glide_field(
            field,
            (self.fill.get() - beside, |frame| frame.grow()),
            (FIELD_WIDTH, |frame| frame.width(FIELD_WIDTH)),
            cx,
        )
    }

    pub(crate) fn stretch(&self, control: impl IntoWidget, cx: &ClientUi) -> crate::scene::Block {
        let frame = self.glide_field(
            control,
            (self.fill.get(), |frame| frame.fill_width()),
            (self.own.get(), |frame| frame),
            cx,
        );
        let compact = self.compact;
        let (own, state) = (self.own.clone(), self.field.clone());
        crate::scene::Interactive::on_layout(frame, move |bounds, _, cx| {
            if !compact && !state.moving(cx.clock().now()) {
                own.set(bounds.width);
            }
        })
    }

    fn glide_field(
        &self,
        field: impl IntoWidget,
        compact: (f32, fn(crate::scene::Block) -> crate::scene::Block),
        inline: (f32, fn(crate::scene::Block) -> crate::scene::Block),
        cx: &ClientUi,
    ) -> crate::scene::Block {
        let (target, at_rest) = if self.compact { compact } else { inline };
        let width = self
            .field
            .toward(u64::from(self.compact), fuju::Size::new(target, 0.0), cx)
            .width;
        let state = self.field.clone();
        let id = self.id.clone();
        let drawn = block()
            .dbg(format!("{id}-field"))
            .when(width != target && target > 0.0, |drawn| {
                drawn.fixed().width(width)
            })
            .child(field);
        let drawn = crate::scene::Interactive::on_layout(drawn, move |bounds, window, _| {
            state.painted_at(bounds.size(), window)
        });
        at_rest(block())
            .max_width(crate::scene::fraction(1.))
            .child(drawn)
    }

    pub(crate) fn render(self, row: impl IntoWidget) -> Widget {
        let fill = self.fill.clone();
        let inset = self.inset;
        let row = crate::scene::Interactive::on_layout(
            block().fill_width().child(row),
            move |bounds, _, _| {
                fill.set(bounds.width - inset);
            },
        );
        SizeGlide::new(&self.height, self.reflow.render(row))
            .on_change(u64::from(self.compact))
            .widget()
    }
}

type ToggleHandler = Rc<dyn Fn(&bool, &mut Surface, &mut ClientUi)>;

pub struct ToggleRow {
    id: SmolStr,
    title: SmolStr,
    description: Option<SmolStr>,
    note: Option<SmolStr>,
    error: Option<SmolStr>,
    checked: bool,
    compact: bool,
    disabled: bool,
    flat: bool,
    reset: Option<Widget>,
    accessory: Option<Widget>,
    on_toggle: ToggleHandler,
}

impl ToggleRow {
    pub fn new(
        id: impl Into<SmolStr>,
        title: impl Into<SmolStr>,
        checked: bool,
        compact: bool,
        on_toggle: impl Fn(&bool, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        Self {
            id: id.into(),
            title: title.into(),
            description: None,
            note: None,
            error: None,
            checked,
            compact,
            disabled: false,
            flat: false,
            reset: None,
            accessory: None,
            on_toggle: Rc::new(on_toggle),
        }
    }

    crate::builders!(opt_str => pub description);
    crate::builders!(val => pub note(Option<SmolStr>), pub error(Option<SmolStr>), pub accessory(Option<Widget>), pub disabled(bool));
    crate::builders!(flag => pub flat);
    crate::builders!(into => pub reset(impl Into<Option<Widget>>));
}

impl Control for ToggleRow {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let Self {
            id,
            title,
            description,
            note,
            error,
            checked,
            compact,
            disabled,
            flat,
            reset,
            accessory,
            on_toggle,
        } = self;
        let focus = window
            .local(ss!("{id}-focus"), cx, |_, cx| {
                cx.focus_handle().tab_stop(true).tab_index(0)
            })
            .read(cx)
            .clone();
        let row_focus = focus.clone();
        let key_toggle = on_toggle.clone();
        let error = crate::motion::shown(ss!("{id}-error"), error, window, cx);
        let selector = id.clone();
        let note_selector = format!("{id}-note");
        let labels = if flat {
            crate::material::flat_labels(title.clone(), description, compact, cx)
        } else {
            row_labels(title.clone(), description, reset, compact, cx)
        };
        kids!(
            crate::material::accessible_clickable(
                if flat {
                    crate::material::flat_row(hstack().items_center(), compact, cx)
                } else {
                    crate::material::group_row(cx)
                },
                ss!("{id}-row"),
                Role::Switch,
                title.clone(),
                cx,
            )
            .dbg(selector)
            .focus_target(&focus)
            .aria_toggled(if checked {
                fuju::Toggle::On
            } else {
                fuju::Toggle::Off
            })
            .when(!disabled, |row| {
                row.pointer()
                    .capture_key_down(move |event: &fuju::KeyInput, window, cx| {
                        if !row_focus.is_focused(window) {
                            return;
                        }
                        if event.key == " "
                            && !event.repeat
                            && event.modifiers == Default::default()
                        {
                            window.prevent_default();
                            cx.stop_propagation();
                            key_toggle(&!checked, window, cx);
                        }
                    })
                    .on_activate(move |_, window, cx| on_toggle(&!checked, window, cx))
            }),
            labels
                .children(note.map(|note| {
                    crate::typography::secondary(note, compact, cx).dbg(note_selector)
                }))
                .children(error.map(|error| {
                    error.fold(
                        block()
                            .text_secondary(compact, cx)
                            .ink(cx.theme().danger_foreground)
                            .child(error.value.clone()),
                    )
                })),
            ..accessory.map(|accessory| block().fixed().child(accessory)),
            Switch::new(id)
                .checked(checked)
                .disabled(disabled)
                .when(flat, Switch::small)
        )
    }
}

pub fn dropdown_trigger(id: &'static str, label: impl Into<SmolStr>, cx: &ClientUi) -> Button {
    Button::new(id).dbg(id).ghost_outline_compact().child(kids!(
        hstack()
            .width(160.)
            .items_center()
            .justify_between()
            .gap(8.0),
        fade_flex(label.into()),
        crate::muted_icon(IconName::ChevronDown, cx)
    ))
}

const SELECT_MENU_MAX_HEIGHT: f32 = 360.;

#[derive(Clone)]
pub struct SelectRowOption<T> {
    pub value: T,
    pub id: SmolStr,
    pub label: SmolStr,
    pub description: Option<SmolStr>,
    pub selected: bool,
}

type OnSelect<T> = Rc<dyn Fn(T, &mut Surface, &mut ClientUi)>;

pub(crate) struct SelectRow<T> {
    trigger_id: &'static str,
    popover_id: crate::scene::ViewKey,
    menu_id: crate::scene::ViewKey,
    menu_width: f32,
    title: SmolStr,
    description: Option<SmolStr>,
    selected_label: SmolStr,
    options: Vec<SelectRowOption<T>>,
    reset: Option<Widget>,
    on_select: OnSelect<T>,
}

impl<T: Clone + 'static> SelectRow<T> {
    pub(crate) fn new(
        trigger_id: &'static str,
        title: impl Into<SmolStr>,
        selected_label: impl Into<SmolStr>,
        options: Vec<SelectRowOption<T>>,
        on_select: impl Fn(T, &mut Surface, &mut ClientUi) + 'static,
    ) -> Self {
        Self {
            trigger_id,
            popover_id: ss!("{trigger_id}-popover").into(),
            menu_id: ss!("{trigger_id}-menu").into(),
            menu_width: 240.,
            title: title.into(),
            description: None,
            selected_label: selected_label.into(),
            options,
            reset: None,
            on_select: Rc::new(on_select),
        }
    }
    crate::builders!(into => pub(crate) popover_id(impl Into<crate::scene::ViewKey>), pub(crate) menu_id(impl Into<crate::scene::ViewKey>));
    crate::builders!(val => pub(crate) menu_width(f32));
    crate::builders!(opt_str => pub(crate) description);
    crate::builders!(into => pub(crate) reset(impl Into<Option<Widget>>));
    pub(crate) fn render_with(self, row: FlipRow, cx: &ClientUi) -> Widget {
        let compact = row.compact();
        let on_select = self.on_select;
        let trigger = dropdown_trigger(self.trigger_id, self.selected_label, cx);
        let dropdown = select_menu(
            trigger,
            self.popover_id,
            self.menu_id,
            self.menu_width,
            self.title.clone(),
            self.options,
            compact,
            move |value, window, cx| on_select(value, window, cx),
            cx,
        );
        let layout = row.row(
            row_labels(self.title, self.description, self.reset, compact, cx),
            dropdown,
            cx,
        );
        row.render(layout)
    }
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn select_menu<T: Clone + 'static>(
    trigger: Button,
    popover_id: impl Into<crate::scene::ViewKey>,
    menu_id: impl Into<crate::scene::ViewKey>,
    menu_width: f32,
    menu_label: SmolStr,
    options: Vec<SelectRowOption<T>>,
    compact: bool,
    on_select: impl Fn(T, &mut Surface, &mut ClientUi) + 'static,
    cx: &ClientUi,
) -> crate::widgets::Popover {
    let on_select = Rc::new(on_select);
    let menu_id = menu_id.into();
    crate::material::overlay_popover(popover_id, cx)
        .trigger(trigger)
        .content(move |_, window, cx| {
            let available = (window.viewport_size().width - 16.).max(0.);
            vstack()
                .id(menu_id.clone())
                .role(Role::Menu)
                .aria_label(menu_label.clone())
                .pad(4.0)
                .min_width(menu_width.min(available))
                .max_width(available)
                .max_height(SELECT_MENU_MAX_HEIGHT)
                .overflow_y_scroll_area()
                .gap(2.0)
                .children(options.clone().into_iter().map(|option| {
                    let popover = cx.owner();
                    let on_select = on_select.clone();
                    let label = option.label.clone();
                    let selector = option.id.clone();
                    let item = crate::material::accessible_clickable(
                        crate::material::menu_item_frame(
                            compact,
                            crate::material::ItemFill::Hover,
                            cx,
                        ),
                        option.id,
                        Role::MenuItem,
                        label.clone(),
                        cx,
                    )
                    .dbg(selector)
                    .aria_selected(option.selected)
                    .fill_width()
                    .fixed()
                    .text_body(compact, cx)
                    .pointer();
                    let item = if let Some(description) = option.description {
                        item.items_start().child(kids!(
                            vstack().grow_min().gap(2.0),
                            block().child(label),
                            crate::typography::secondary(description, compact, cx)
                        ))
                    } else {
                        item.child(block().grow_min().child(label))
                    };
                    item.child_if(option.selected, || Icon::new(IconName::Check))
                        .on_activate(move |_, window, cx| {
                            on_select(option.value.clone(), window, cx);
                            popover.update(cx, |state, cx| state.dismiss(window, cx));
                        })
                }))
        })
}

pub(crate) fn follow_input(
    state: &crate::session::Model<InputState>,
    value: &str,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> bool {
    let input = state.read(cx);
    if input.value() == value || crate::scene::Focusable::focus_handle(input, cx).is_focused(window)
    {
        return false;
    }
    let value = value.to_owned();
    state.update(cx, |input, cx| input.set_value(value, window, cx));
    true
}
