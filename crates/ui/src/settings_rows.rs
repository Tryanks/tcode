use crate::ui_prelude::*;
use std::{cell::Cell, rc::Rc};

use gpui::{ClickEvent, RenderOnce, Role, Toggled};

use crate::motion::{GlideState, SizeGlide, owned::Owned, reflow::Reflow};
use crate::widgets::input::InputState;
use crate::widgets::switch::Switch;

pub const FIELD_WIDTH: f32 = 240.;
pub const CONTENT_MAX_WIDTH: f32 = 768.;

pub(crate) fn content_column(
    column: gpui::Div,
    compact: bool,
    motion: &Owned,
    window: &mut Window,
    cx: &App,
) -> gpui::Div {
    let spacing = &cx.theme().tokens.spacing;
    let inset = motion.transition(
        "content-inset",
        if compact {
            px(crate::material::COMPACT_PAGE_INSET)
        } else {
            spacing.xl
        },
        window,
        cx,
    );
    h_flex()
        .w_full()
        .justify_center()
        .px(inset)
        .py(spacing.xl)
        .child(column.w(px(CONTENT_MAX_WIDTH)).max_w_full())
}

pub(crate) fn content_header(
    id: &'static str,
    title: impl IntoElement,
    close_id: &'static str,
    close_label: impl Into<SharedString>,
    state: &Entity<crate::window_state::WindowState>,
    cx: &App,
) -> gpui_base::Toolbar {
    let state = state.clone();
    crate::material::bar(id, crate::material::Bar::Strip, false, cx)
        .pl(cx.theme().tokens.spacing.xl)
        .child(title)
        .child(
            crate::widgets::button::close_button(close_id, close_label).on_click(
                move |_, _, cx| {
                    state.update(cx, |state, cx| state.back(cx));
                },
            ),
        )
}

pub fn settings_group(
    caption: impl Into<SharedString>,
    rows: Vec<AnyElement>,
    cx: &App,
) -> gpui::Div {
    kids!(
        v_flex(),
        crate::material::group_caption(caption, cx),
        crate::material::group(cx).children(rows)
    )
}

pub fn grouped_keyed<T: Clone + 'static, C: std::borrow::BorrowMut<App>, E: IntoElement>(
    id: impl Into<gpui::ElementId>,
    items: impl IntoIterator<Item = (SharedString, T)>,
    window: &mut Window,
    cx: &mut C,
    mut build: impl FnMut(&SharedString, &T, &mut Window, &mut C) -> E,
) -> AnyElement {
    crate::motion::keyed(id, items, window, cx, |key, value, window, cx| {
        let row = build(key, value, window, cx);
        hairlined(row, std::borrow::Borrow::<App>::borrow(&*cx))
    })
    .render(v_flex().w_full().mt(px(-1.)))
}

pub fn hairlined(row: impl IntoElement, cx: &App) -> AnyElement {
    kids!(
        v_flex().w_full(),
        crate::material::row_hairline(px(crate::material::CARD_INSET), cx,),
        row
    )
    .into_any_element()
}

pub fn footnote(text: impl Into<SharedString>, compact: bool, cx: &App) -> gpui::Div {
    div()
        .pl(px(crate::material::CARD_INSET))
        .pt(cx.theme().tokens.spacing.sm)
        .text_secondary(compact, cx)
        .child(text.into())
}

pub fn external_link(id: impl Into<SharedString>, label: SharedString, url: String) -> Button {
    Button::new(id.into())
        .ghost_xs()
        .icon(IconName::ExternalLink)
        .label(label)
        .click_url(url)
}

pub fn row_labels(
    title: impl Into<SharedString>,
    description: Option<SharedString>,
    reset: impl Into<Option<AnyElement>>,
    compact: bool,
    cx: &App,
) -> gpui::Div {
    kids!(
        v_flex().w_full().grow_min().gap_0p5(),
        kids!(
            h_flex().min_w_0().items_center(),
            div().min_w_0().text_body(compact, cx).child(title.into()),
            ..reset.into()
        ),
        ..description.map(|desc| crate::typography::secondary(desc, compact, cx))
    )
}

pub fn reset_action(
    id: impl Into<gpui::ElementId>,
    overridden: bool,
    on_reset: impl Fn(&ClickEvent, &mut Window, &mut App) + 'static,
) -> AnyElement {
    ResetAction {
        id: id.into(),
        overridden,
        on_reset: Rc::new(on_reset),
    }
    .into_any_element()
}

#[derive(IntoElement)]
struct ResetAction {
    id: gpui::ElementId,
    overridden: bool,
    on_reset: crate::widgets::button::ClickHandler,
}

impl RenderOnce for ResetAction {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Some(shown) =
            crate::motion::shown_if((self.id.clone(), "reset"), self.overridden, window, cx)
        else {
            return crate::empty();
        };
        let label = tr_s!("settings.reset_item");
        let on_reset = self.on_reset;
        let selector = self.id.to_string();
        shown.fade(
            div().pl_1().child(
                Button::new(self.id)
                    .dbg(selector)
                    .ghost_xs()
                    .icon(IconName::Undo)
                    .tooltip(label.clone())
                    .aria_label(label)
                    .on_click(move |event, window, cx| {
                        cx.stop_propagation();
                        on_reset(event, window, cx);
                    }),
            ),
        )
    }
}

pub fn row_frame(compact: bool, cx: &App) -> gpui::Div {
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
    fill: Rc<Cell<Pixels>>,
    own: Rc<Cell<Pixels>>,
    id: SharedString,
    inset: Pixels,
    compact: bool,
}

pub(crate) fn flip_row(motion: &Owned, id: impl Into<SharedString>, compact: bool) -> FlipRow {
    let id = id.into();
    let reflow = motion.reflow(id.clone(), u64::from(compact));
    flip_row_with(motion, id, reflow, compact)
}

#[cfg(feature = "remote-hosting")]
pub(crate) fn flip_row_in(
    motion: &Owned,
    id: impl Into<SharedString>,
    compact: bool,
    window: &mut Window,
    cx: &mut App,
) -> FlipRow {
    let id = id.into();
    let reflow = motion.reflow_in(id.clone(), u64::from(compact), window, cx);
    FlipRow {
        inset: Pixels::ZERO,
        ..flip_row_with(motion, id, reflow, compact)
    }
}

fn flip_row_with(motion: &Owned, id: SharedString, reflow: Reflow, compact: bool) -> FlipRow {
    FlipRow {
        id: id.clone(),
        reflow,
        height: motion.glide_state(format!("{id}-height")),
        field: motion.glide_state(format!("{id}-field")),
        fill: motion.keep(format!("{id}-fill")),
        own: motion.keep(format!("{id}-own")),
        inset: px(crate::material::CARD_INSET) * 2.,
        compact,
    }
}

impl FlipRow {
    pub(crate) fn compact(&self) -> bool {
        self.compact
    }

    pub(crate) fn frame(&self, cx: &App) -> gpui::Div {
        row_frame(self.compact, cx)
    }

    pub(crate) fn part(&self, key: &'static str, child: impl IntoElement) -> AnyElement {
        self.reflow.part(key, child)
    }

    pub(crate) fn row(
        &self,
        labels: impl IntoElement,
        control: impl IntoElement,
        cx: &App,
    ) -> gpui::Div {
        kids!(
            self.frame(cx),
            self.part("labels", labels),
            self.part("control", control)
        )
    }

    pub(crate) fn field(&self, field: impl IntoElement, cx: &App) -> gpui::Div {
        self.glide_field(
            field,
            (self.fill.get(), |frame| frame.w_full()),
            (px(FIELD_WIDTH), |frame| frame.w(px(FIELD_WIDTH))),
            cx,
        )
    }

    #[cfg(feature = "remote-hosting")]
    pub(crate) fn field_among(
        &self,
        field: impl IntoElement,
        beside: Pixels,
        cx: &App,
    ) -> gpui::Div {
        self.glide_field(
            field,
            (self.fill.get() - beside, |frame| frame.flex_1()),
            (px(FIELD_WIDTH), |frame| frame.w(px(FIELD_WIDTH))),
            cx,
        )
    }

    pub(crate) fn stretch(&self, control: impl IntoElement, cx: &App) -> gpui::Div {
        let frame = self.glide_field(
            control,
            (self.fill.get(), |frame| frame.w_full()),
            (self.own.get(), |frame| frame),
            cx,
        );
        let compact = self.compact;
        let (own, state) = (self.own.clone(), self.field.clone());
        gpui_base::ElementExt::on_prepaint(frame, move |bounds, _, cx| {
            if !compact && !state.moving(cx.background_executor().now()) {
                own.set(bounds.size.width);
            }
        })
    }

    fn glide_field(
        &self,
        field: impl IntoElement,
        compact: (Pixels, fn(gpui::Div) -> gpui::Div),
        inline: (Pixels, fn(gpui::Div) -> gpui::Div),
        cx: &App,
    ) -> gpui::Div {
        let (target, at_rest) = if self.compact { compact } else { inline };
        let width = self
            .field
            .toward(
                u64::from(self.compact),
                gpui::size(target, Pixels::ZERO),
                cx,
            )
            .width;
        let state = self.field.clone();
        let id = self.id.clone();
        let drawn = div()
            .dbg(format!("{id}-field"))
            .when(width != target && target > Pixels::ZERO, |drawn| {
                drawn.flex_none().w(width)
            })
            .child(field);
        let drawn = gpui_base::ElementExt::on_prepaint(drawn, move |bounds, window, _| {
            state.painted_at(bounds.size, window)
        });
        at_rest(div()).max_w_full().child(drawn)
    }

    pub(crate) fn render(self, row: impl IntoElement) -> AnyElement {
        let fill = self.fill.clone();
        let inset = self.inset;
        let row =
            gpui_base::ElementExt::on_prepaint(div().w_full().child(row), move |bounds, _, _| {
                fill.set(bounds.size.width - inset);
            });
        SizeGlide::new(&self.height, self.reflow.render(row))
            .on_change(u64::from(self.compact))
            .into_any_element()
    }
}

type ToggleHandler = Rc<dyn Fn(&bool, &mut Window, &mut App)>;

#[derive(IntoElement)]
pub struct ToggleRow {
    id: SharedString,
    title: SharedString,
    description: Option<SharedString>,
    note: Option<SharedString>,
    error: Option<SharedString>,
    checked: bool,
    compact: bool,
    disabled: bool,
    flat: bool,
    reset: Option<AnyElement>,
    accessory: Option<AnyElement>,
    on_toggle: ToggleHandler,
}

impl ToggleRow {
    pub fn new(
        id: impl Into<SharedString>,
        title: impl Into<SharedString>,
        checked: bool,
        compact: bool,
        on_toggle: impl Fn(&bool, &mut Window, &mut App) + 'static,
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
    crate::builders!(val => pub note(Option<SharedString>), pub error(Option<SharedString>), pub accessory(Option<AnyElement>), pub disabled(bool));
    crate::builders!(flag => pub flat);
    crate::builders!(into => pub reset(impl Into<Option<AnyElement>>));
}

impl RenderOnce for ToggleRow {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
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
            .use_keyed_state(ss!("{id}-focus"), cx, |_, cx| {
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
                    crate::material::flat_row(h_flex().items_center(), compact, cx)
                } else {
                    crate::material::group_row(cx)
                },
                ss!("{id}-row"),
                Role::Switch,
                title.clone(),
                cx,
            )
            .dbg(selector)
            .track_focus(&focus)
            .aria_toggled(if checked {
                Toggled::True
            } else {
                Toggled::False
            })
            .when(!disabled, |row| {
                row.cursor_pointer()
                    .capture_key_down(move |event: &gpui::KeyDownEvent, window, cx| {
                        if !row_focus.is_focused(window) {
                            return;
                        }
                        if event.keystroke.key == "space"
                            && !event.is_held
                            && !event.keystroke.modifiers.modified()
                        {
                            window.prevent_default();
                            cx.stop_propagation();
                            key_toggle(&!checked, window, cx);
                        }
                    })
                    .on_click(move |_, window, cx| on_toggle(&!checked, window, cx))
            }),
            labels
                .children(note.map(|note| {
                    crate::typography::secondary(note, compact, cx).dbg(note_selector)
                }))
                .children(error.map(|error| {
                    error.fold(
                        div()
                            .text_secondary(compact, cx)
                            .text_color(cx.theme().danger_foreground)
                            .child(error.value.clone()),
                    )
                })),
            ..accessory.map(|accessory| div().flex_none().child(accessory)),
            Switch::new(id)
                .checked(checked)
                .disabled(disabled)
                .when(flat, Switch::small)
        )
    }
}

pub fn dropdown_trigger(id: &'static str, label: impl Into<SharedString>, cx: &App) -> Button {
    Button::new(id).dbg(id).ghost_outline_compact().child(kids!(
        h_flex()
            .w(px(160.))
            .items_center()
            .justify_between()
            .gap_2(),
        fade_flex(label.into()),
        crate::muted_icon(IconName::ChevronDown, cx)
    ))
}

const SELECT_MENU_MAX_HEIGHT: f32 = 360.;

#[derive(Clone)]
pub struct SelectRowOption<T> {
    pub value: T,
    pub id: SharedString,
    pub label: SharedString,
    pub description: Option<SharedString>,
    pub selected: bool,
}

type OnSelect<T> = Rc<dyn Fn(T, &mut Window, &mut App)>;

pub(crate) struct SelectRow<T> {
    trigger_id: &'static str,
    popover_id: gpui::ElementId,
    menu_id: gpui::ElementId,
    menu_width: f32,
    title: SharedString,
    description: Option<SharedString>,
    selected_label: SharedString,
    options: Vec<SelectRowOption<T>>,
    reset: Option<AnyElement>,
    on_select: OnSelect<T>,
}

impl<T: Clone + 'static> SelectRow<T> {
    pub(crate) fn new(
        trigger_id: &'static str,
        title: impl Into<SharedString>,
        selected_label: impl Into<SharedString>,
        options: Vec<SelectRowOption<T>>,
        on_select: impl Fn(T, &mut Window, &mut App) + 'static,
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
    crate::builders!(into => pub(crate) popover_id(impl Into<gpui::ElementId>), pub(crate) menu_id(impl Into<gpui::ElementId>));
    crate::builders!(val => pub(crate) menu_width(f32));
    crate::builders!(opt_str => pub(crate) description);
    crate::builders!(into => pub(crate) reset(impl Into<Option<AnyElement>>));
    pub(crate) fn render_with(self, row: FlipRow, cx: &App) -> AnyElement {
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
    popover_id: impl Into<gpui::ElementId>,
    menu_id: impl Into<gpui::ElementId>,
    menu_width: f32,
    menu_label: SharedString,
    options: Vec<SelectRowOption<T>>,
    compact: bool,
    on_select: impl Fn(T, &mut Window, &mut App) + 'static,
    cx: &App,
) -> crate::widgets::Popover {
    let on_select = Rc::new(on_select);
    let menu_id = menu_id.into();
    crate::material::overlay_popover(popover_id, cx)
        .trigger(trigger)
        .content(move |_, _, cx| {
            v_flex()
                .id(menu_id.clone())
                .role(Role::Menu)
                .aria_label(menu_label.clone())
                .p_1()
                .min_w(px(menu_width))
                .max_h(px(SELECT_MENU_MAX_HEIGHT))
                .overflow_y_scroll_area()
                .gap_0p5()
                .children(options.clone().into_iter().map(|option| {
                    let popover = cx.entity();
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
                    .w_full()
                    .text_body(compact, cx)
                    .cursor_pointer();
                    let item = if let Some(description) = option.description {
                        item.items_start().child(kids!(
                            v_flex().flex_1().gap_0p5(),
                            div().child(label),
                            crate::typography::secondary(description, compact, cx)
                        ))
                    } else {
                        item.child(div().flex_1().child(label))
                    };
                    item.child_if(option.selected, || Icon::new(IconName::Check))
                        .on_click(move |_, window, cx| {
                            on_select(option.value.clone(), window, cx);
                            popover.update(cx, |state, cx| state.dismiss(window, cx));
                        })
                }))
        })
}

pub(crate) fn follow_input(
    state: &gpui::Entity<InputState>,
    value: &str,
    window: &mut Window,
    cx: &mut App,
) -> bool {
    let input = state.read(cx);
    if input.value() == value || gpui::Focusable::focus_handle(input, cx).is_focused(window) {
        return false;
    }
    let value = value.to_owned();
    state.update(cx, |input, cx| input.set_value(value, window, cx));
    true
}

const COMPACT_HOST_WIDTH: f32 = 104.;

pub(crate) fn host_selector(
    hosts: Vec<&Entity<crate::store::WorkspaceStore>>,
    current: &Entity<crate::store::WorkspaceStore>,
    label: impl Into<SharedString>,
    compact: bool,
    on_select: impl Fn(crate::store::HostKey, &mut Window, &mut App) + 'static,
    cx: &mut App,
) -> crate::widgets::Popover {
    let shown = current.read(cx).host_key();
    let options = hosts
        .into_iter()
        .map(|store| {
            let label = crate::machines::host_title(store, cx);
            let host = store.read(cx).host_key();
            SelectRowOption {
                id: format!("settings-host-{}", host.name()).into(),
                label,
                description: None,
                selected: host == shown,
                value: host,
            }
        })
        .collect();
    let trigger = Button::new_dbg("settings-host-selector")
        .text()
        .xsmall()
        .touch(compact)
        .aria_label(tr!("settings.choose_host"))
        .child(kids!(
            gpui_base::h_flex()
                .gap_1()
                .text_caption(cx)
                .when(compact, |row| row.max_w(px(COMPACT_HOST_WIDTH))),
            div().clip_min().child(fade_text(label.into())),
            crate::muted_icon(IconName::ChevronDown, cx)
        ));
    select_menu(
        trigger,
        "settings-host-popover",
        "settings-host-menu",
        200.,
        tr!("settings.choose_host").into(),
        options,
        compact,
        on_select,
        cx,
    )
}
