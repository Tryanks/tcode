use crate::dsl::StyledUiExt as _;
use crate::widgets::TooltipTrigger as _;
use crate::{
    icon::Icon,
    material::{self, TOUCH_TARGET},
    motion::keyed::{Fold, keyed_in},
    scroll::{ScrollArea, ScrollableElement as _},
    theme::ActiveTheme as _,
    typography::TextRole as _,
    widgets::menu::{ContextMenuExt as _, PopupMenu},
};
use gpui::{
    AnyElement, App, Bounds, ClickEvent, Context, Div, ElementId, Hsla, InteractiveElement,
    IntoElement, ParentElement, Pixels, Refineable as _, RenderOnce, SharedString, Stateful,
    StatefulInteractiveElement as _, StyleRefinement, Styled, Window, div, point,
    prelude::FluentBuilder, px,
};
use gpui_base::{ElementExt as _, StyledExt as _, Tab, Tabs};
use std::{cell::RefCell, collections::HashMap, rc::Rc};

type ClickHandler = Rc<dyn Fn(&ClickEvent, &mut Window, &mut App)>;
type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu>;
type ElementBuilder = Rc<dyn Fn(&mut Window, &mut App) -> AnyElement>;

const INDICATOR: f32 = 2.;

#[derive(Clone, Copy, PartialEq, Eq)]
enum Form {
    Underline,
    Segmented,
    Rail,
    List,
    Folder,
    Outlined,
}

#[derive(Clone)]
pub struct TabItem {
    id: ElementId,
    label: SharedString,
    icon: Option<Icon>,
    selected: bool,
    count: Option<usize>,
    note: Option<SharedString>,
    outline: Option<Hsla>,
    tooltip: Option<SharedString>,
    leading: Option<ElementBuilder>,
    trailing: Option<ElementBuilder>,
    on_click: Option<ClickHandler>,
    context_menu: Option<MenuBuilder>,
}

impl TabItem {
    pub fn new(id: impl Into<ElementId>, label: impl Into<SharedString>) -> Self {
        Self {
            id: id.into(),
            label: label.into(),
            icon: None,
            selected: false,
            count: None,
            note: None,
            outline: None,
            tooltip: None,
            leading: None,
            trailing: None,
            on_click: None,
            context_menu: None,
        }
    }
    crate::builders!(into into => pub icon(impl Into<Icon>));
    crate::builders!(val => pub selected(bool));
    crate::builders!(some => pub count(usize), pub note(SharedString), pub outline(Hsla), pub tooltip(SharedString));
    crate::builders!(rc =>
        pub leading(impl Fn(&mut Window, &mut App) -> AnyElement + 'static),
        pub trailing(impl Fn(&mut Window, &mut App) -> AnyElement + 'static),
        pub on_click(impl Fn(&ClickEvent, &mut Window, &mut App) + 'static),
        pub context_menu(impl Fn(PopupMenu, &mut Window, &mut Context<PopupMenu>) -> PopupMenu + 'static),
    );
}

impl FluentBuilder for TabItem {}

#[derive(IntoElement)]
pub struct TabBar {
    id: ElementId,
    form: Form,
    compact: bool,
    icon_only: bool,
    hairline: bool,
    edge_fades: Option<Hsla>,
    label_max_w: Option<Pixels>,
    aria_label: Option<SharedString>,
    items: Vec<TabItem>,
    style: StyleRefinement,
}
impl TabBar {
    pub fn new(id: impl Into<ElementId>) -> Self {
        Self {
            id: id.into(),
            form: Form::Underline,
            compact: false,
            icon_only: false,
            hairline: true,
            edge_fades: None,
            label_max_w: None,
            aria_label: None,
            items: Vec::new(),
            style: StyleRefinement::default(),
        }
    }
    crate::builders!(set => pub underline: form = Form::Underline, pub segmented: form = Form::Segmented, pub rail: form = Form::Rail, pub list: form = Form::List, pub folder: form = Form::Folder, pub outlined: form = Form::Outlined);
    crate::builders!(val => pub hairline(bool), pub compact(bool), pub icon_only(bool));
    crate::builders!(some => pub edge_fades(Hsla));
    crate::builders!(into into => pub label_max_w(impl Into<Pixels>));
    crate::builders!(opt_str => pub aria_label);
    pub fn item(mut self, item: TabItem) -> Self {
        self.items.push(item);
        self
    }
    pub fn items(mut self, items: impl IntoIterator<Item = TabItem>) -> Self {
        self.items.extend(items);
        self
    }
}

crate::impl_styled!(TabBar => style);

struct Metrics {
    item: f32,
    pad: f32,
    bar: f32,
    icon: f32,
}

fn metrics(form: Form, compact: bool) -> Metrics {
    match (form, compact) {
        (Form::Underline, false) => Metrics {
            item: 28.,
            pad: 10.,
            bar: 40.,
            icon: 16.,
        },
        (Form::Underline, true) => Metrics {
            item: TOUCH_TARGET,
            pad: 12.,
            bar: TOUCH_TARGET,
            icon: 18.,
        },
        (Form::Segmented, compact) => {
            let item = segment_height(compact);
            Metrics {
                item,
                pad: if compact { 14. } else { 12. },
                bar: item + 2. * TRACK_INSET,
                icon: if compact { 18. } else { 16. },
            }
        }
        (Form::Rail, compact) => Metrics {
            item: material::selectable_row_height(compact),
            pad: 0.,
            bar: 0.,
            icon: if compact { 20. } else { 16. },
        },
        (Form::List, compact) => Metrics {
            item: if compact { TOUCH_TARGET } else { 28. },
            pad: 10.,
            bar: 0.,
            icon: 16.,
        },
        (Form::Folder, _) => Metrics {
            item: 34.,
            pad: 10.,
            bar: 42.,
            icon: 16.,
        },
        (Form::Outlined, compact) => Metrics {
            item: if compact { 36. } else { 28. },
            pad: 10.,
            bar: if compact { TOUCH_TARGET } else { 32. },
            icon: 16.,
        },
    }
}

fn segment_height(compact: bool) -> f32 {
    if compact { TOUCH_TARGET } else { 28. }
}

fn underline_inset(m: &Metrics, compact: bool, icon_only: bool, trailing: bool) -> (f32, f32) {
    if icon_only {
        (6., 6.)
    } else if trailing {
        (m.pad, if compact { 8. } else { 4. })
    } else {
        (m.pad, m.pad)
    }
}

type Places = Rc<RefCell<HashMap<SharedString, Bounds<Pixels>>>>;
type Place = Box<dyn Fn(&SharedString, Bounds<Pixels>, Bounds<Pixels>) -> Bounds<Pixels>>;

pub(crate) struct Glide {
    places: Places,
    weights: Vec<(SharedString, f32)>,
}

#[derive(Default)]
struct Selection {
    from: Vec<(SharedString, f32)>,
    to: Option<SharedString>,
    change: u64,
}

impl Glide {
    pub(crate) fn new(
        id: &ElementId,
        selected: Option<SharedString>,
        window: &mut Window,
        cx: &mut App,
    ) -> Self {
        let state = window.use_keyed_state((id.clone(), "glide"), cx, |_, _| Selection::default());
        let progress_id = |change: u64| (id.clone(), crate::ss!("glide-{change}"));
        let (to, change) = {
            let state = state.read(cx);
            (state.to.clone(), state.change)
        };
        if to != selected {
            let from = match (&to, &selected) {
                (Some(_), Some(_)) => {
                    let progress = crate::motion::step(progress_id(change), 1f32, window, cx);
                    let from = blend(&state.read(cx).from, to.as_ref(), progress);
                    crate::motion::step(progress_id(change + 1), 0f32, window, cx);
                    from
                }
                _ => Vec::new(),
            };
            state.update(cx, |state, _| {
                state.from = from;
                state.to = selected;
                state.change += 1;
            });
        }
        let (weights, at_rest) = {
            let change = state.read(cx).change;
            let progress = crate::motion::step(progress_id(change), 1f32, window, cx);
            let state = state.read(cx);
            (
                blend(&state.from, state.to.as_ref(), progress),
                progress >= 1. && !state.from.is_empty(),
            )
        };
        if at_rest {
            state.update(cx, |state, _| state.from.clear());
        }
        Self {
            places: Places::default(),
            weights,
        }
    }

    pub(crate) fn measure<E: ParentElement>(&self, key: SharedString, el: E) -> E {
        let places = self.places.clone();
        el.on_prepaint(move |bounds, _, _| {
            places.borrow_mut().insert(key.clone(), bounds);
        })
    }

    fn mark(
        &self,
        place: impl Fn(&SharedString, Bounds<Pixels>, Bounds<Pixels>) -> Bounds<Pixels> + 'static,
        style: StyleRefinement,
    ) -> AnyElement {
        Mark {
            places: self.places.clone(),
            weights: self.weights.clone(),
            place: Box::new(place),
            style,
        }
        .into_any_element()
    }

    pub(crate) fn flat_pill(&self, cx: &App) -> AnyElement {
        let mut pill = div()
            .rounded(outlined_radius(cx) - px(1.))
            .bg(cx.theme().muted);
        self.mark(|_, item, _| item, pill.style().clone())
    }
    pub(crate) fn pill(&self, dim: bool, cx: &App) -> AnyElement {
        let raised = raised_segment(cx);
        let mut pill = div()
            .rounded(segment_radius(cx))
            .bg(if dim { raised.opacity(0.5) } else { raised })
            .shadow_xs();
        let mut style = pill.style().clone();
        if dim {
            for shadow in style.box_shadow.iter_mut().flatten() {
                shadow.color = shadow.color.opacity(0.5);
            }
        }
        self.mark(|_, item, _| item, style)
    }

    pub(crate) fn rail(&self, cx: &App) -> AnyElement {
        let style = div()
            .rounded(cx.theme().tokens.radius.md)
            .bg(cx.theme().list_active)
            .style()
            .clone();
        self.mark(|_, item, _| item, style)
    }

    fn selection(&self, form: Form, cx: &App) -> AnyElement {
        let theme = cx.theme();
        let selection = match form {
            Form::Folder => div()
                .bg(material::content_surface(cx))
                .border_1()
                .border_b_0()
                .border_color(theme.border),
            Form::Outlined => div().bg(theme.muted).border_1().border_color(theme.primary),
            _ => div().bg(theme.muted),
        };
        let mut selection = shaped(selection, form, cx);
        self.mark(|_, item, _| item, selection.style().clone())
    }
}

fn shaped<E: Styled>(el: E, form: Form, cx: &App) -> E {
    match form {
        Form::Folder => el.rounded_t(material::radius_button(cx)),
        _ => el.rounded(surface_radius(form, cx)),
    }
}

fn blend(
    from: &[(SharedString, f32)],
    to: Option<&SharedString>,
    progress: f32,
) -> Vec<(SharedString, f32)> {
    let progress = if from.is_empty() {
        1.
    } else {
        progress.clamp(0., 1.)
    };
    let mut weights: Vec<(SharedString, f32)> = from
        .iter()
        .map(|(key, weight)| (key.clone(), weight * (1. - progress)))
        .collect();
    if let Some(to) = to {
        match weights.iter_mut().find(|(key, _)| key == to) {
            Some((_, weight)) => *weight += progress,
            None => weights.push((to.clone(), progress)),
        }
    }
    weights.retain(|(_, weight)| *weight > 0.);
    weights
}

struct Mark {
    places: Places,
    weights: Vec<(SharedString, f32)>,
    place: Place,
    style: StyleRefinement,
}

impl gpui::Element for Mark {
    crate::element_head!((), ());

    fn request_layout(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        window: &mut Window,
        cx: &mut App,
    ) -> (gpui::LayoutId, ()) {
        let style = gpui::Style {
            position: gpui::Position::Absolute,
            inset: gpui::Edges::all(px(0.).into()),
            ..Default::default()
        };
        (window.request_layout(style, None, cx), ())
    }

    fn prepaint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        _: Bounds<Pixels>,
        _: &mut (),
        _: &mut Window,
        _: &mut App,
    ) {
    }

    fn paint(
        &mut self,
        _: Option<&gpui::GlobalElementId>,
        _: Option<&gpui::InspectorElementId>,
        list: Bounds<Pixels>,
        _: &mut (),
        _: &mut (),
        window: &mut Window,
        cx: &mut App,
    ) {
        let places = self.places.borrow();
        let (mut total, mut edges) = (0f32, [0f32; 4]);
        for (key, weight) in &self.weights {
            let Some(item) = places.get(key) else {
                continue;
            };
            let mark = (self.place)(key, *item, list);
            for (edge, value) in
                edges
                    .iter_mut()
                    .zip([mark.left(), mark.top(), mark.right(), mark.bottom()])
            {
                *edge += value.as_f32() * weight;
            }
            total += weight;
        }
        if total <= 0. {
            return;
        }
        let [left, top, right, bottom] = edges.map(|edge| px(edge / total));
        let mut style = gpui::Style::default();
        style.refine(&self.style);
        style.paint(
            Bounds::from_corners(point(left, top), point(right, bottom)),
            window,
            cx,
            |_, _| {},
        );
    }
}

pub(crate) fn label_color(
    id: &ElementId,
    channel: &'static str,
    target: Hsla,
    window: &mut Window,
    cx: &mut App,
) -> Hsla {
    crate::motion::step((id.clone(), channel), target, window, cx)
}

pub(crate) fn item_key(id: &ElementId) -> SharedString {
    id.to_string().into()
}

impl RenderOnce for TabBar {
    fn render(self, window: &mut Window, cx: &mut App) -> impl IntoElement {
        let Self {
            id,
            form,
            compact,
            icon_only,
            hairline,
            edge_fades,
            label_max_w,
            aria_label,
            items,
            style,
        } = self;
        let m = metrics(form, compact);
        let count = items.len();
        let keyed: Vec<_> = items
            .into_iter()
            .map(|item| (item_key(&item.id), item))
            .collect();
        let positions: HashMap<SharedString, usize> = keyed
            .iter()
            .enumerate()
            .map(|(ix, (key, _))| (key.clone(), ix))
            .collect();
        let selected = keyed
            .iter()
            .find(|(_, item)| item.selected)
            .map(|(key, _)| key.clone());
        let glide = Glide::new(&id, selected, window, cx);
        let insets: Rc<RefCell<HashMap<SharedString, (f32, f32)>>> = Rc::default();
        let fold = match form {
            Form::Underline => Fold::Across(px(UNDERLINE_GAP)),
            Form::Folder => Fold::Across(px(FOLDER_GAP)),
            Form::Outlined => Fold::Across(px(OUTLINED_GAP)),
            Form::Segmented => Fold::Share(px(SEGMENT_GAP)),
            Form::Rail | Form::List => Fold::Down,
        };
        let tabs = keyed_in(
            (id.clone(), "tabs"),
            fold,
            keyed,
            window,
            cx,
            |key, item, window, cx| {
                let position = positions.get(key).map(|ix| (*ix, count));
                let mut item = item.clone();
                item.selected &= position.is_some();
                insets.borrow_mut().insert(
                    key.clone(),
                    if item.outline.is_some() {
                        (0., 0.)
                    } else {
                        underline_inset(&m, compact, icon_only, item.trailing.is_some())
                    },
                );
                render_item(
                    key,
                    item,
                    position,
                    form,
                    compact,
                    icon_only,
                    label_max_w,
                    &m,
                    &glide,
                    window,
                    cx,
                )
            },
        );
        let rail = (form == Form::Rail).then(|| glide.rail(cx));
        let selection = matches!(form, Form::List | Form::Folder | Form::Outlined)
            .then(|| glide.selection(form, cx));
        let pill = (form == Form::Segmented).then(|| glide.pill(false, cx));
        let underline = (form == Form::Underline).then(|| {
            let insets = insets.clone();
            let pad = m.pad;
            glide.mark(
                move |key, tab, list| {
                    let (start, end) = insets.borrow().get(key).copied().unwrap_or((pad, pad));
                    Bounds::from_corners(
                        point(tab.left() + px(start), list.bottom() - px(INDICATOR)),
                        point(tab.right() - px(end), list.bottom()),
                    )
                },
                div()
                    .rounded(px(INDICATOR / 2.))
                    .bg(cx.theme().foreground)
                    .style()
                    .clone(),
            )
        });
        let list = crate::kids!(
            Tabs::new(id.clone())
                .when_some(aria_label, |this, label| this.aria_label(label))
                .relative(),
            ..pill,
            ..rail,
            ..selection
        );
        match form {
            Form::Underline => {
                let list = list
                    .flex()
                    .items_center()
                    .h_full()
                    .min_w_full()
                    .flex_shrink_0()
                    .gap(px(UNDERLINE_GAP));
                let viewport = div()
                    .id((id.clone(), "viewport"))
                    .flex()
                    .h(px(m.bar))
                    .overflow_x_scroll_area()
                    .wheel_sideways()
                    .child(tabs.followed_by(underline).render(list));
                crate::kids!(div()
                    .debug_selector(|| id.to_string())
                    .relative()
                    .min_w_0()
                    .max_w_full()
                    .h(px(m.bar))
                    .min_h(px(m.bar)), if hairline => div()
                                .absolute()
                                .left_0()
                                .right_0()
                                .bottom_0()
                                .h(px(1.))
                                .bg(cx.theme().border), viewport)
                .refine_style(&style)
                .into_any_element()
            }
            Form::Segmented => {
                let list = tabs.render(segment_list(list));
                segmented_track(id.clone(), list, compact, cx)
                    .debug_selector(|| id.to_string())
                    .refine_style(&style)
                    .into_any_element()
            }
            Form::Folder | Form::Outlined => {
                let list = list.flex().h_full().flex_shrink_0().map(|list| match form {
                    Form::Folder => list.items_end().gap(px(FOLDER_GAP)),
                    _ => list.items_center().gap(px(OUTLINED_GAP)),
                });
                div()
                    .id((id.clone(), "viewport"))
                    .flex()
                    .min_w_0()
                    .max_w_full()
                    .h(px(m.bar))
                    .min_h(px(m.bar))
                    .overflow_x_scroll_area()
                    .wheel_sideways()
                    .when_some(edge_fades, |viewport, surface| {
                        viewport.edge_fades(surface, px(0.))
                    })
                    .child(tabs.render(list))
                    .debug_selector(|| id.to_string())
                    .refine_style(&style)
                    .into_any_element()
            }
            Form::Rail | Form::List => {
                let list = list
                    .debug_selector(|| id.to_string())
                    .flex()
                    .flex_col()
                    .when(icon_only, |this| this.items_center())
                    .gap(px(2.))
                    .refine_style(&style);
                tabs.render(list)
            }
        }
    }
}

const UNDERLINE_GAP: f32 = 4.;
const FOLDER_GAP: f32 = 2.;
const OUTLINED_GAP: f32 = 6.;

#[allow(clippy::too_many_arguments)]
fn render_item(
    key: &SharedString,
    item: TabItem,
    position: Option<(usize, usize)>,
    form: Form,
    compact: bool,
    icon_only: bool,
    label_max_w: Option<Pixels>,
    m: &Metrics,
    glide: &Glide,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let TabItem {
        id,
        label,
        icon,
        selected,
        count: tally,
        note,
        outline,
        tooltip,
        leading,
        trailing,
        on_click,
        context_menu,
    } = item;
    let (fg, icon_fg) = {
        let theme = cx.theme();
        match form {
            _ if selected => (theme.foreground, theme.foreground),
            Form::Rail => (theme.foreground, theme.muted_foreground),
            _ => (theme.muted_foreground, theme.muted_foreground),
        }
    };
    let (hovered, on_hover) = crate::motion::hovered((id.clone(), "hover"), window, cx);
    let lit = hovered && !selected && !matches!(form, Form::Rail | Form::List);
    let fg = label_color(
        &id,
        "fg",
        if lit { cx.theme().foreground } else { fg },
        window,
        cx,
    );
    let icon_fg = label_color(&id, "icon-fg", icon_fg, window, cx);
    let muted = cx.theme().muted;
    let hover_fill = label_color(
        &id,
        "hover-fill",
        if lit { muted } else { muted.opacity(0.) },
        window,
        cx,
    );
    let on_hover = Rc::new(on_hover);
    let trailing = trailing
        .filter(|_| !icon_only)
        .map(|build| build(window, cx));
    let outline = crate::motion::shown((id.clone(), "outline"), outline, window, cx).map(|shown| {
        let (selector, radius) = (format!("{id}-outline"), surface_radius(form, cx));
        div()
            .debug_selector(move || selector)
            .absolute()
            .inset_0()
            .rounded(radius)
            .border_1()
            .border_color(shown.value)
            .opacity(shown.progress())
    });
    let focus = crate::motion::focus_ring::handle(&id, window, cx);
    let leading = leading
        .filter(|_| !icon_only)
        .map(|build| build(window, cx));
    let theme = cx.theme();
    let accessible = match &note {
        Some(note) => crate::ss!("{label} · {note}"),
        None => label.clone(),
    };
    let accessible = match &tooltip {
        Some(tooltip) => crate::ss!("{accessible} · {tooltip}"),
        None => accessible,
    };
    let accessible = match tally {
        Some(tally) => crate::tr_s!("tabs.with_count", label = accessible, count = tally).into(),
        None => accessible,
    };
    let gap = px(if compact { 8. } else { 6. });
    let selector = id.to_string();
    let tab = Tab::new(id.clone())
        .debug_selector(move || selector)
        .selected(selected)
        .when_some(position, |tab, (ix, count)| tab.set_position(ix + 1, count))
        .accessibility_label(accessible)
        .track_focus(&focus)
        .cursor_pointer()
        .gap(gap);
    let has_trailing = trailing.is_some();
    let tab = if has_trailing {
        tab
    } else {
        surface(
            tab.text_color(fg),
            form,
            selected,
            hover_fill,
            compact,
            icon_only,
            false,
            m,
            cx,
        )
        .when(!matches!(form, Form::Rail | Form::List), |tab| {
            let on_hover = on_hover.clone();
            tab.on_hover(move |hovered, window, cx| on_hover(hovered, window, cx))
        })
    };
    let tab = tab
        .when_some(icon, |this, icon| {
            let color = icon.explicit_text_color().unwrap_or(icon_fg);
            let icon = if icon_only {
                icon.size(px(m.icon))
            } else {
                icon
            };
            this.child(icon.flex_none().text_color(color))
        })
        .children(leading)
        .when(!icon_only, |this| {
            this.child(
                div()
                    .flex_none()
                    .when_some(label_max_w, |label, width| {
                        label.max_w(width).overflow_hidden()
                    })
                    .child(super::fade_text(label.clone())),
            )
            .when_some(note, |this, note| this.child(material::tag(note, cx)))
            .when_some(tally, |this, tally| {
                this.child(
                    div()
                        .flex_none()
                        .text_color(theme.muted_foreground)
                        .child(tally.to_string()),
                )
            })
        })
        .when_some(tooltip, |this, tooltip| this.with_text_tooltip(tooltip))
        .when(icon_only, |this| this.with_text_tooltip(label))
        .when_some(on_click, |tab, handler| {
            tab.on_click(move |event, window, cx| handler(event, window, cx))
        });
    let Some(trailing) = trailing else {
        let mut tab = glide.measure(key.clone(), tab.children(outline));
        let corners = tab.style().corner_radii.clone();
        let tab = match context_menu {
            Some(builder) => tab
                .context_menu(move |menu, window, cx| builder(menu, window, cx))
                .into_any_element(),
            None => tab.into_any_element(),
        };
        return crate::motion::focus_ring::Ringed::new(tab, &focus, corners, cx).into_any_element();
    };
    let row = crate::kids!(
        surface(
            div().id((id, "surface")).text_color(fg),
            form,
            selected,
            hover_fill,
            compact,
            icon_only,
            true,
            m,
            cx,
        )
        .when(!matches!(form, Form::Rail | Form::List), |row| {
            row.on_hover(move |hovered, window, cx| on_hover(hovered, window, cx))
        }),
        {
            let mut tab = tab
                .h_full()
                .rounded(surface_radius(form, cx))
                .when(matches!(form, Form::Rail | Form::List), |tab| {
                    tab.grow_min().justify_start()
                });
            let corners = tab.style().corner_radii.clone();
            crate::motion::focus_ring::Ringed::new(tab, &focus, corners, cx)
        },
        div().flex_none().flex().items_center().child(trailing),
        ..outline
    );
    let row = glide.measure(key.clone(), row);
    match context_menu {
        Some(builder) => row
            .context_menu(move |menu, window, cx| builder(menu, window, cx))
            .into_any_element(),
        None => row.into_any_element(),
    }
}

#[allow(clippy::too_many_arguments)]
fn surface<E: Styled + InteractiveElement + ParentElement + FluentBuilder>(
    el: E,
    form: Form,
    selected: bool,
    hover_fill: Hsla,
    compact: bool,
    icon_only: bool,
    trailing: bool,
    m: &Metrics,
    cx: &App,
) -> E {
    let (start, end) = underline_inset(m, compact, icon_only, trailing);
    let el = el
        .relative()
        .flex()
        .items_center()
        .flex_none()
        .text_body(compact, cx);
    match form {
        Form::Rail => material::selectable_row_under_mark(el, selected, compact, cx)
            .when(selected, |this| this.font_medium())
            .when(icon_only, |this| this.w(px(m.item)).px_0().justify_center())
            .when(!icon_only, |this| this.w_full().justify_start()),
        Form::List => shaped(el, form, cx)
            .h(px(m.item))
            .w_full()
            .px(px(m.pad))
            .justify_start()
            .when(selected, |this| this.font_semibold()),
        Form::Folder | Form::Outlined => shaped(el, form, cx)
            .h(px(m.item))
            .pl(px(6.))
            .pr(px(m.pad))
            .when(selected, |this| this.font_semibold())
            .when(form == Form::Outlined, |this| {
                this.border_1().border_color(if selected {
                    cx.theme().border.opacity(0.)
                } else {
                    cx.theme().border
                })
            }),
        Form::Underline | Form::Segmented => el
            .font_medium()
            .gap(px(if compact { 8. } else { 6. }))
            .map(|this| {
                if icon_only {
                    this.min_w(px(m.item)).justify_center()
                } else {
                    this.pl(px(start)).pr(px(end))
                }
            })
            .map(|this| {
                if form == Form::Segmented {
                    return segment(this, hover_fill, compact, cx);
                }
                this.h(px(m.item))
                    .rounded(surface_radius(form, cx))
                    .bg(hover_fill)
            }),
    }
}

fn surface_radius(form: Form, cx: &App) -> Pixels {
    match form {
        Form::Segmented => segment_radius(cx),
        _ => material::radius_button(cx),
    }
}

const TRACK_INSET: f32 = 2.;
const SEGMENT_GAP: f32 = 2.;

fn segment_radius(cx: &App) -> Pixels {
    material::radius_input(cx) - px(TRACK_INSET)
}

pub(crate) fn segment_list<E: Styled>(list: E) -> E {
    list.flex()
        .items_center()
        .h_full()
        .min_w_full()
        .flex_shrink_0()
        .gap(px(SEGMENT_GAP))
        .p(px(TRACK_INSET))
}

fn outlined_radius(cx: &App) -> Pixels {
    cx.theme().tokens.radius.sm
}

pub(crate) fn outlined_segment<E: Styled>(el: E, hover_fill: Hsla, cx: &App) -> E {
    el.relative()
        .h_full()
        .rounded(outlined_radius(cx) - px(1.))
        .bg(hover_fill)
}

pub(crate) fn outlined_track<E: IntoElement + Styled>(
    id: impl Into<ElementId>,
    list: E,
    compact: bool,
    cx: &App,
) -> ScrollArea<Stateful<Div>> {
    let height = px(if compact { 34. } else { 26. });
    div()
        .id((id.into(), "viewport"))
        .flex()
        .h(height)
        .min_h(height)
        .min_w_0()
        .rounded(outlined_radius(cx))
        .border_1()
        .border_color(cx.theme().border)
        .overflow_x_scroll_area()
        .wheel_sideways()
        .child(list.flex().h_full().min_w_full().flex_shrink_0())
}

pub(crate) fn segmented_track(
    id: impl Into<ElementId>,
    list: impl IntoElement,
    compact: bool,
    cx: &App,
) -> ScrollArea<Stateful<Div>> {
    let id = id.into();
    let height = segment_height(compact) + 2. * TRACK_INSET;
    let (track, radius) = (cx.theme().secondary, material::radius_input(cx));
    div()
        .id((id, "viewport"))
        .flex()
        .h(px(height))
        .min_h(px(height))
        .min_w_0()
        .rounded(radius)
        .bg(track)
        .overflow_x_scroll_area()
        .wheel_sideways()
        .edge_fades(track, radius)
        .child(list)
}

fn raised_segment(cx: &App) -> Hsla {
    let theme = cx.theme();
    theme.by_mode(theme.popover, theme.foreground.opacity(0.12))
}

pub(crate) fn segment<E: Styled>(el: E, hover_fill: Hsla, compact: bool, cx: &App) -> E {
    el.relative()
        .h(px(segment_height(compact)))
        .flex_grow(1.)
        .flex_basis(px(0.))
        .flex_shrink_0()
        .justify_center()
        .rounded(segment_radius(cx))
        .bg(hover_fill)
}

#[cfg(test)]
mod tests {
    use super::*;
    use gpui::{Context, Modifiers, Render, TestAppContext, VisualTestContext};
    use std::cell::Cell;

    fn bounds(cx: &mut VisualTestContext, selector: &'static str) -> gpui::Bounds<Pixels> {
        cx.debug_bounds(selector).unwrap()
    }

    struct Closable(Rc<Cell<(usize, usize)>>);

    impl Render for Closable {
        fn render(&mut self, _: &mut Window, _: &mut Context<Self>) -> impl IntoElement {
            let (select, close) = (self.0.clone(), self.0.clone());
            TabBar::new("bar").item(
                TabItem::new("tab", "Terminal")
                    .on_click(move |_, _, _| select.set((select.get().0 + 1, select.get().1)))
                    .trailing(move |_, _| {
                        let close = close.clone();
                        crate::widgets::Button::new("close")
                            .debug_selector(|| "close".into())
                            .label("x")
                            .on_click(move |_, _, _| close.set((close.get().0, close.get().1 + 1)))
                            .into_any_element()
                    }),
            )
        }
    }

    #[gpui::test]
    fn a_trailing_control_does_not_activate_its_tab(cx: &mut TestAppContext) {
        cx.update(crate::test_client::init);
        let clicks = Rc::new(Cell::new((0, 0)));
        let (_, cx) = cx.add_window_view({
            let clicks = clicks.clone();
            move |_, _| Closable(clicks)
        });
        cx.update(|window, cx| window.draw(cx).clear(cx));
        let close = bounds(cx, "close");
        cx.simulate_click(close.center(), Modifiers::default());
        assert_eq!(clicks.get(), (0, 1));
        let tab = bounds(cx, "tab");
        cx.simulate_click(tab.center(), Modifiers::default());
        assert_eq!(clicks.get(), (1, 1));
    }
}
