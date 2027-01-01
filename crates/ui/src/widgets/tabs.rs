use crate::dsl::StyledUiExt as _;
use crate::scene::{
    Activation, Block, Build, Container, Control, Decorate, Interactive, IntoWidget, Skin, ViewKey,
    Widget, block,
};
use crate::session::Model;
use crate::session::{ClientUi, ModelCx, Surface};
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
use fuju::{Color, Rect};
use smol_str::SmolStr;
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    rc::Rc,
};

type ClickHandler = Rc<dyn Fn(&Activation, &mut Surface, &mut ClientUi)>;
type MenuBuilder = Rc<dyn Fn(PopupMenu, &mut Surface, &mut ModelCx<PopupMenu>) -> PopupMenu>;
type ElementBuilder = Rc<dyn Fn(&mut Surface, &mut ClientUi) -> Widget>;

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
    id: ViewKey,
    label: SmolStr,
    icon: Option<Icon>,
    selected: bool,
    count: Option<usize>,
    note: Option<SmolStr>,
    outline: Option<Color>,
    tooltip: Option<SmolStr>,
    leading: Option<ElementBuilder>,
    trailing: Option<ElementBuilder>,
    on_activate: Option<ClickHandler>,
    context_menu: Option<MenuBuilder>,
}

impl TabItem {
    pub fn new(id: impl Into<ViewKey>, label: impl Into<SmolStr>) -> Self {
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
            on_activate: None,
            context_menu: None,
        }
    }
    crate::builders!(into into => pub icon(impl Into<Icon>));
    crate::builders!(val => pub selected(bool));
    crate::builders!(some => pub count(usize), pub note(SmolStr), pub outline(Color), pub tooltip(SmolStr));
    crate::builders!(rc =>
        pub leading(impl Fn(&mut Surface, &mut ClientUi) -> Widget + 'static),
        pub trailing(impl Fn(&mut Surface, &mut ClientUi) -> Widget + 'static),
        pub on_activate(impl Fn(&Activation, &mut Surface, &mut ClientUi) + 'static),
        pub context_menu(impl Fn(PopupMenu, &mut Surface, &mut ModelCx<PopupMenu>) -> PopupMenu + 'static),
    );
}

pub struct TabBar {
    id: ViewKey,
    form: Form,
    compact: bool,
    icon_only: bool,
    hairline: bool,
    edge_fades: Option<Color>,
    label_max_w: Option<f32>,
    aria_label: Option<SmolStr>,
    items: Vec<TabItem>,
    style: Skin,
}
impl TabBar {
    pub fn new(id: impl Into<ViewKey>) -> Self {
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
            style: Skin::default(),
        }
    }
    crate::builders!(set => pub underline: form = Form::Underline, pub segmented: form = Form::Segmented, pub rail: form = Form::Rail, pub list: form = Form::List, pub folder: form = Form::Folder, pub outlined: form = Form::Outlined);
    crate::builders!(val => pub hairline(bool), pub compact(bool), pub icon_only(bool));
    crate::builders!(some => pub edge_fades(Color));
    crate::builders!(into into => pub label_max_w(impl Into<f32>));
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

#[derive(Default)]
struct TabBounds {
    items: HashMap<SmolStr, Rect>,
    strip: Rect,
}
type Places = Model<TabBounds>;
type Place = Box<dyn Fn(&SmolStr, Rect, Rect) -> Rect>;

#[derive(Default)]
struct TabReveal {
    item: Cell<Option<fuju::Read<fuju::Geometry>>>,
    size: Cell<Option<(f32, f32, f32)>>,
}

impl TabReveal {
    fn shift(&self, frame: fuju::Geometry, item: fuju::Geometry) -> Option<f32> {
        if !frame.arranged || !item.arranged || frame.size.width <= 0. || item.size.width <= 0. {
            return None;
        }
        let x = frame.local(item.bounds.origin())?.x;
        let size = (frame.size.width, frame.max_scroll.x, item.size.width);
        if self.size.replace(Some(size)) == Some(size) {
            return None;
        }
        let left = x - TRACK_INSET;
        let right = x + item.size.width + TRACK_INSET - frame.size.width;
        let delta = right.max(0.).min(left);
        (delta != 0.).then_some(delta)
    }
}

pub(crate) struct Glide {
    selected: Option<SmolStr>,
    reveal: Rc<TabReveal>,
    places: Places,
    weights: Vec<(SmolStr, f32)>,
}

#[derive(Default)]
struct Selection {
    from: Vec<(SmolStr, f32)>,
    to: Option<SmolStr>,
    change: u64,
    reveal: Rc<TabReveal>,
}

impl Glide {
    pub(crate) fn new(
        id: &ViewKey,
        selected: Option<SmolStr>,
        window: &mut Surface,
        cx: &mut ClientUi,
    ) -> Self {
        let state = window.local((id.clone(), "glide"), cx, |_, _| Selection::default());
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
                state.to.clone_from(&selected);
                state.reveal = Rc::default();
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
            selected,
            reveal: state.read(cx).reveal.clone(),
            places: window.local((id.clone(), "tab-measures"), cx, |_, _| {
                TabBounds::default()
            }),
            weights,
        }
    }

    pub(crate) fn follow(&self, mut viewport: ScrollArea<Block>) -> ScrollArea<Block> {
        let reveal = self.reveal.clone();
        viewport.input().handlers.push(Box::new(move |_, mut view| {
            let frame = view.geometry();
            let target = view.target();
            let read = reveal.clone();
            view.effect(
                move |rx| {
                    (
                        frame.get(rx),
                        read.item
                            .get()
                            .and_then(|item| item.try_with(rx, |g| *g).ok()),
                    )
                },
                move |cx, (frame, item)| {
                    if let Some(delta) = item.and_then(|item| reveal.shift(frame, item)) {
                        target.scroll_by(cx, fuju::Point::new(delta, 0.));
                    }
                },
            );
            view
        }));
        viewport
    }

    pub(crate) fn measure<E: Interactive>(&self, key: SmolStr, mut el: E) -> E {
        if self.selected.as_ref() == Some(&key) {
            let reveal = self.reveal.clone();
            el.input().handlers.push(Box::new(move |_, mut view| {
                reveal.item.set(Some(view.geometry()));
                view
            }));
        }
        let places = self.places.clone();
        el.on_layout(move |bounds, _, cx| {
            places.update(cx, |measures, cx| {
                if measures.items.insert(key.clone(), bounds) != Some(bounds) {
                    cx.changed();
                }
            })
        })
    }

    fn mark(&self, place: impl Fn(&SmolStr, Rect, Rect) -> Rect + 'static, style: Skin) -> Widget {
        Mark {
            places: self.places.clone(),
            weights: self.weights.clone(),
            place: Box::new(place),
            style,
        }
        .widget()
    }

    pub(crate) fn flat_pill(&self, cx: &ClientUi) -> Widget {
        let mut pill = block()
            .round(outlined_radius(cx) - 1.)
            .background(cx.theme().muted);
        self.mark(|_, item, _| item, pill.style().clone())
    }
    pub(crate) fn pill(&self, dim: bool, cx: &ClientUi) -> Widget {
        let raised = raised_segment(cx);
        let mut pill = block()
            .round(segment_radius(cx))
            .background(if dim { raised.opacity(0.5) } else { raised })
            .shadow_small();
        let mut style = pill.style().clone();
        if dim {
            for shadow in &mut style.props.shadows {
                shadow.color = shadow.color.opacity(0.5);
            }
        }
        self.mark(|_, item, _| item, style)
    }

    pub(crate) fn rail(&self, cx: &ClientUi) -> Widget {
        let style = block()
            .round(cx.theme().tokens.radius.md)
            .background(cx.theme().list_active)
            .style()
            .clone();
        self.mark(|_, item, _| item, style)
    }

    fn selection(&self, form: Form, cx: &ClientUi) -> Widget {
        let theme = cx.theme();
        let selection = match form {
            Form::Folder => block()
                .background(material::content_surface(cx))
                .border(1.)
                .border_bottom(0.)
                .border_color(theme.border),
            Form::Outlined => block()
                .background(theme.muted)
                .border(1.)
                .border_color(theme.primary),
            _ => block().background(theme.muted),
        };
        let mut selection = shaped(selection, form, cx);
        self.mark(|_, item, _| item, selection.style().clone())
    }
}

fn shaped<E: Decorate>(el: E, form: Form, cx: &ClientUi) -> E {
    match form {
        Form::Folder => el.round_top(material::radius_button(cx)),
        _ => el.round(surface_radius(form, cx)),
    }
}

fn blend(from: &[(SmolStr, f32)], to: Option<&SmolStr>, progress: f32) -> Vec<(SmolStr, f32)> {
    let progress = if from.is_empty() {
        1.
    } else {
        progress.clamp(0., 1.)
    };
    let mut weights: Vec<(SmolStr, f32)> = from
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
    weights: Vec<(SmolStr, f32)>,
    place: Place,
    style: Skin,
}

impl Control for Mark {
    fn compose(self, _: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
        let places = self.places.read(cx);
        let list = places.strip;
        let (mut total, mut edges) = (0f32, [0f32; 4]);
        for (key, weight) in &self.weights {
            let Some(item) = places.items.get(key) else {
                continue;
            };
            let mark = (self.place)(key, *item, list);
            for (edge, value) in edges
                .iter_mut()
                .zip([mark.x, mark.y, mark.right(), mark.bottom()])
            {
                *edge += value * weight;
            }
            total += weight;
        }
        let marker = block()
            .absolute()
            .inset(0.)
            .pointer_events(fuju::PointerEvents::None)
            .on_layout(move |bounds, _, cx| {
                self.places.update(cx, |places, cx| {
                    if places.strip != bounds {
                        places.strip = bounds;
                        cx.changed();
                    }
                })
            });
        if total <= 0. {
            return marker;
        }
        let [left, top, right, bottom] = edges.map(|edge| edge / total);
        let mut indicator = block();
        indicator.skin = self.style;
        marker.child(
            indicator
                .absolute()
                .left(left - list.x)
                .top(top - list.y)
                .width((right - left).max(0.))
                .height((bottom - top).max(0.)),
        )
    }
}

pub(crate) fn label_color(
    id: &ViewKey,
    channel: &'static str,
    target: Color,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Color {
    crate::motion::step((id.clone(), channel), target, window, cx)
}

pub(crate) fn item_key(id: &ViewKey) -> SmolStr {
    id.to_string().into()
}

impl Control for TabBar {
    fn compose(self, window: &mut Surface, cx: &mut ClientUi) -> impl IntoWidget {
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
        let positions: HashMap<SmolStr, usize> = keyed
            .iter()
            .enumerate()
            .map(|(ix, (key, _))| (key.clone(), ix))
            .collect();
        let selected = keyed
            .iter()
            .find(|(_, item)| item.selected)
            .map(|(key, _)| key.clone());
        let glide = Glide::new(&id, selected, window, cx);
        let insets: Rc<RefCell<HashMap<SmolStr, (f32, f32)>>> = Rc::default();
        let fold = match form {
            Form::Underline => Fold::Across(UNDERLINE_GAP),
            Form::Folder => Fold::Across(FOLDER_GAP),
            Form::Outlined => Fold::Across(OUTLINED_GAP),
            Form::Segmented => Fold::Share(SEGMENT_GAP),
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
                    Rect::from_corners(
                        fuju::Point::new(tab.x + start, list.bottom() - INDICATOR),
                        fuju::Point::new(tab.right() - end, list.bottom()),
                    )
                },
                block()
                    .round(INDICATOR / 2.)
                    .background(cx.theme().foreground)
                    .style()
                    .clone(),
            )
        });
        let list = crate::kids!(
            block()
                .id(id.clone())
                .role(fuju::Role::TabList)
                .when_some(aria_label, |this, label| this.aria_label(label)),
            ..pill,
            ..rail,
            ..selection
        );
        match form {
            Form::Underline => {
                let list = list
                    .horizontal()
                    .items_center()
                    .fill_height()
                    .min_width(crate::scene::fraction(1.))
                    .flex_shrink(0.)
                    .gap(UNDERLINE_GAP);
                let viewport = block()
                    .id((id.clone(), "viewport"))
                    .horizontal()
                    .height(m.bar)
                    .overflow_x_scroll_area()
                    .wheel_sideways()
                    .child(tabs.followed_by(underline).render(list))
                    .map_view(|viewport| glide.follow(viewport));
                crate::kids!(block()
                    .test_id(|| id.to_string())

                    .min_width(0.0)
                    .max_width(crate::scene::fraction(1.))
                    .height(m.bar)
                    .min_height(m.bar), if hairline => block()
                                .absolute()
                                .left(0.0)
                                .right(0.0)
                                .bottom(0.0)
                                .height(1.)
                                .background(cx.theme().border), viewport)
                .refine_style(&style)
                .widget()
            }
            Form::Segmented => {
                let list = tabs.render(segment_list(list));
                glide
                    .follow(segmented_track(id.clone(), list, compact, cx))
                    .test_id(|| id.to_string())
                    .refine_style(&style)
                    .widget()
            }
            Form::Folder | Form::Outlined => {
                let list = list
                    .horizontal()
                    .fill_height()
                    .flex_shrink(0.)
                    .map_view(|list| match form {
                        Form::Folder => list.items_end().gap(FOLDER_GAP),
                        _ => list.items_center().gap(OUTLINED_GAP),
                    });
                block()
                    .id((id.clone(), "viewport"))
                    .horizontal()
                    .min_width(0.0)
                    .max_width(crate::scene::fraction(1.))
                    .height(m.bar)
                    .min_height(m.bar)
                    .overflow_x_scroll_area()
                    .wheel_sideways()
                    .when_some(edge_fades, |viewport, surface| {
                        viewport.edge_fades(surface, 0.)
                    })
                    .child(tabs.render(list))
                    .map_view(|viewport| glide.follow(viewport))
                    .test_id(|| id.to_string())
                    .refine_style(&style)
                    .widget()
            }
            Form::Rail | Form::List => {
                let list = list
                    .test_id(|| id.to_string())
                    .vertical()
                    .when(icon_only, |this| this.items_center())
                    .gap(2.)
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
    key: &SmolStr,
    item: TabItem,
    position: Option<(usize, usize)>,
    form: Form,
    compact: bool,
    icon_only: bool,
    label_max_w: Option<f32>,
    m: &Metrics,
    glide: &Glide,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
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
        on_activate,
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
        block()
            .test_id(move || selector)
            .absolute()
            .inset(0.0)
            .round(radius)
            .border(1.)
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
    let gap = if compact { 8. } else { 6. };
    let selector = id.to_string();
    let tab = crate::scene::hstack()
        .id(id.clone())
        .role(fuju::Role::Tab)
        .test_id(move || selector)
        .aria_selected(selected)
        .when_some(position, |tab, (ix, count)| tab.set_position(ix + 1, count))
        .aria_label(accessible)
        .focus_target(&focus)
        .pointer()
        .gap(gap);
    let has_trailing = trailing.is_some();
    let tab = if has_trailing {
        tab
    } else {
        surface(
            tab.ink(fg),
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
            let icon = if icon_only { icon.size(m.icon) } else { icon };
            this.child(icon.fixed().ink(color))
        })
        .children(leading)
        .when(!icon_only, |this| {
            this.child(
                block()
                    .fixed()
                    .when_some(label_max_w, |label, width| label.max_width(width).clip())
                    .child(super::fade_text(label.clone())),
            )
            .when_some(note, |this, note| this.child(material::tag(note, cx)))
            .when_some(tally, |this, tally| {
                this.child(
                    block()
                        .fixed()
                        .ink(theme.muted_foreground)
                        .child(tally.to_string()),
                )
            })
        })
        .when_some(tooltip, |this, tooltip| this.with_text_tooltip(tooltip))
        .when(icon_only, |this| this.with_text_tooltip(label))
        .when_some(on_activate, |tab, handler| {
            tab.on_activate(move |event, window, cx| handler(event, window, cx))
        });
    let Some(trailing) = trailing else {
        let mut tab = glide.measure(key.clone(), tab.children(outline));
        tab.input().ring = Some(crate::material::focus_ring(cx));
        return match context_menu {
            Some(builder) => tab
                .context_menu(move |menu, window, cx| builder(menu, window, cx))
                .widget(),
            None => tab.widget(),
        };
    };
    let row = crate::kids!(
        surface(
            block().id((id, "surface")).ink(fg),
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
                .fill_height()
                .round(surface_radius(form, cx))
                .when(matches!(form, Form::Rail | Form::List), |tab| {
                    tab.grow_min().justify_start()
                });
            let corners = tab.style().props.corners;
            crate::motion::focus_ring::Ringed::new(tab, &focus, corners, cx)
        },
        block().fixed().horizontal().items_center().child(trailing),
        ..outline
    );
    let row = glide.measure(key.clone(), row);
    match context_menu {
        Some(builder) => row
            .context_menu(move |menu, window, cx| builder(menu, window, cx))
            .widget(),
        None => row.widget(),
    }
}

#[allow(clippy::too_many_arguments)]
fn surface<E: Decorate + Interactive + Container + Build>(
    el: E,
    form: Form,
    selected: bool,
    hover_fill: Color,
    compact: bool,
    icon_only: bool,
    trailing: bool,
    m: &Metrics,
    cx: &ClientUi,
) -> E {
    let (start, end) = underline_inset(m, compact, icon_only, trailing);
    let el = el
        .horizontal()
        .items_center()
        .fixed()
        .text_body(compact, cx);
    match form {
        Form::Rail => material::selectable_row_under_mark(el, selected, compact, cx)
            .when(selected, |this| this.font_medium())
            .when(icon_only, |this| {
                this.width(m.item).pad_x(0.0).justify_center()
            })
            .when(!icon_only, |this| this.fill_width().justify_start()),
        Form::List => shaped(el, form, cx)
            .height(m.item)
            .fill_width()
            .pad_x(m.pad)
            .justify_start()
            .when(selected, |this| this.font_semibold()),
        Form::Folder | Form::Outlined => shaped(el, form, cx)
            .height(m.item)
            .pad_left(6.)
            .pad_right(m.pad)
            .when(selected, |this| this.font_semibold())
            .when(form == Form::Outlined, |this| {
                this.border(1.).border_color(if selected {
                    cx.theme().border.opacity(0.)
                } else {
                    cx.theme().border
                })
            }),
        Form::Underline | Form::Segmented => el
            .font_medium()
            .gap(if compact { 8. } else { 6. })
            .map_view(|this| {
                if icon_only {
                    this.min_width(m.item).justify_center()
                } else {
                    this.pad_left(start).pad_right(end)
                }
            })
            .map_view(|this| {
                if form == Form::Segmented {
                    return segment(this, hover_fill, compact, cx);
                }
                this.height(m.item)
                    .round(surface_radius(form, cx))
                    .background(hover_fill)
            }),
    }
}

fn surface_radius(form: Form, cx: &ClientUi) -> f32 {
    match form {
        Form::Segmented => segment_radius(cx),
        _ => material::radius_button(cx),
    }
}

const TRACK_INSET: f32 = 2.;
const SEGMENT_GAP: f32 = 2.;

fn segment_radius(cx: &ClientUi) -> f32 {
    material::radius_input(cx) - TRACK_INSET
}

pub(crate) fn segment_list<E: Decorate>(list: E) -> E {
    list.horizontal()
        .items_center()
        .fill_height()
        .min_width(crate::scene::fraction(1.))
        .flex_shrink(0.)
        .gap(SEGMENT_GAP)
        .pad(TRACK_INSET)
}

fn outlined_radius(cx: &ClientUi) -> f32 {
    cx.theme().tokens.radius.sm
}

pub(crate) fn outlined_segment<E: Decorate>(el: E, hover_fill: Color, cx: &ClientUi) -> E {
    el.fill_height()
        .round(outlined_radius(cx) - 1.)
        .background(hover_fill)
}

pub(crate) fn outlined_track<E: IntoWidget + Decorate>(
    id: impl Into<ViewKey>,
    list: E,
    compact: bool,
    cx: &ClientUi,
) -> ScrollArea<Block> {
    let height = if compact { 34. } else { 26. };
    block()
        .id((id.into(), "viewport"))
        .horizontal()
        .height(height)
        .min_height(height)
        .min_width(0.0)
        .round(outlined_radius(cx))
        .border(1.)
        .border_color(cx.theme().border)
        .overflow_x_scroll_area()
        .wheel_sideways()
        .child(
            list.horizontal()
                .fill_height()
                .min_width(crate::scene::fraction(1.))
                .flex_shrink(0.),
        )
}

pub(crate) fn segmented_track(
    id: impl Into<ViewKey>,
    list: impl IntoWidget,
    compact: bool,
    cx: &ClientUi,
) -> ScrollArea<Block> {
    let id = id.into();
    let height = segment_height(compact) + 2. * TRACK_INSET;
    let (track, radius) = (cx.theme().secondary, material::radius_input(cx));
    block()
        .id((id, "viewport"))
        .horizontal()
        .height(height)
        .min_height(height)
        .min_width(0.0)
        .round(radius)
        .background(track)
        .overflow_x_scroll_area()
        .wheel_sideways()
        .edge_fades(track, radius)
        .child(list)
}

fn raised_segment(cx: &ClientUi) -> Color {
    let theme = cx.theme();
    theme.by_mode(theme.popover, theme.foreground.opacity(0.12))
}

pub(crate) fn segment<E: Decorate>(el: E, hover_fill: Color, compact: bool, cx: &ClientUi) -> E {
    el.height(segment_height(compact))
        .flex_grow(1.)
        .basis(0.)
        .flex_shrink(0.)
        .justify_center()
        .round(segment_radius(cx))
        .background(hover_fill)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::scene::Component;
    use crate::session::ModelCx;
    use crate::test_frames::Driver;
    use fuju::Modifiers;
    use std::cell::Cell;

    fn bounds(cx: &mut Driver, selector: &'static str) -> fuju::Rect {
        cx.bounds(selector).unwrap()
    }

    struct Closable(Rc<Cell<(usize, usize)>>);

    impl Component for Closable {
        fn view(&mut self, _: &mut Surface, _: &mut ModelCx<Self>) -> impl IntoWidget {
            let (select, close) = (self.0.clone(), self.0.clone());
            TabBar::new("bar").item(
                TabItem::new("tab", "Terminal")
                    .on_activate(move |_, _, _| select.set((select.get().0 + 1, select.get().1)))
                    .trailing(move |_, _| {
                        let close = close.clone();
                        crate::widgets::Button::new("close")
                            .test_id(|| "close".into())
                            .label("x")
                            .on_activate(move |_, _, _| {
                                close.set((close.get().0, close.get().1 + 1))
                            })
                            .widget()
                    }),
            )
        }
    }

    #[test]
    fn a_trailing_control_does_not_activate_its_tab() {
        let cx = &mut crate::test_frames::Driver::new();
        cx.with_client(crate::test_client::init);
        let clicks = Rc::new(Cell::new((0, 0)));
        let (_, cx) = cx.mount({
            let clicks = clicks.clone();
            move |_, _| Closable(clicks)
        });
        crate::test_frames::draw(cx);
        let close = bounds(cx, "close");
        cx.click_at(close.center(), Modifiers::default());
        assert_eq!(clicks.get(), (0, 1));
        let tab = bounds(cx, "tab");
        cx.click_at(tab.center(), Modifiers::default());
        assert_eq!(clicks.get(), (1, 1));
    }
}
