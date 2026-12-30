use super::*;
use crate::material::{MachineFace, machine_square};
use crate::motion::Instant;
use crate::remote::{ClientAttachment, HostRequest};
use crate::scope::{ChoiceKind, StripEntry};
use crate::widgets::menu::ListingItem;
use gpui::{AvailableSpace, StatefulInteractiveElement as _};

const SQUARE: f32 = 24.;
const REVEAL_MARGIN: f32 = 28.;

#[derive(Clone, Copy)]
pub(super) enum StripReveal {
    Pending,
    Gliding {
        from: Pixels,
        to: Pixels,
        since: Instant,
    },
}

struct StripSize {
    gap: f32,
    height: f32,
}

impl StripSize {
    fn new(compact: bool) -> Self {
        if compact {
            Self {
                gap: 6.,
                height: 36.,
            }
        } else {
            Self {
                gap: 4.,
                height: 34.,
            }
        }
    }

    fn pitch(&self) -> Pixels {
        px(SQUARE + self.gap)
    }
}

#[derive(Clone)]
struct StripMachine {
    entry: StripEntry,
    state: SharedString,
    offline: bool,
    asks_user: bool,
}

struct CellState {
    selected: bool,
    offline: bool,
    asks_user: bool,
}

struct Strip {
    all: bool,
    selected: Option<HostKey>,
    machines: Vec<StripMachine>,
    this_machine: Option<StripMachine>,
}

impl Strip {
    fn asks_user(&self) -> bool {
        self.machines
            .iter()
            .chain(&self.this_machine)
            .any(|machine| machine.asks_user)
    }

    fn selected_index(&self) -> Option<usize> {
        self.machines
            .iter()
            .position(|machine| Some(&machine.entry.key) == self.selected.as_ref())
    }

    fn split(&self, slots: usize) -> (Vec<&StripMachine>, Vec<&StripMachine>) {
        if self.machines.len() <= slots {
            return (self.machines.iter().collect(), Vec::new());
        }
        let (shown, rest) = self.machines.split_at(slots.saturating_sub(1));
        let (mut shown, mut rest): (Vec<_>, Vec<_>) =
            (shown.iter().collect(), rest.iter().collect());
        if let Some(hidden) = self
            .selected_index()
            .and_then(|index| index.checked_sub(shown.len()))
            && let Some(last) = shown.last_mut()
        {
            let displaced = std::mem::replace(last, rest.remove(hidden));
            rest.insert(0, displaced);
        }
        (shown, rest)
    }
}

pub(super) fn request(request: HostRequest, window: &mut Window, cx: &mut App) {
    cx.global::<ClientAttachment>().requester()(request, window, cx);
}

fn machine_count(machines: usize) -> SharedString {
    if machines == 1 {
        tr!("sidebar.scope_machine_one").into()
    } else {
        tr!("sidebar.scope_machines", count = machines).into()
    }
}

impl StripMachine {
    fn face(&self) -> MachineFace {
        if self.entry.this_machine {
            MachineFace::Glyph(IconName::Laptop)
        } else {
            MachineFace::named(&self.entry.title, self.entry.icon.as_deref())
        }
    }

    fn menu_item(&self) -> ListingItem {
        ListingItem {
            label: self.entry.title.clone(),
            detail: if self.asks_user {
                Some(tr!("sidebar.waiting").into())
            } else {
                self.offline.then(|| self.state.clone())
            },
            checked: false,
            muted: self.offline,
        }
    }
}

impl SessionsSidebar {
    pub(crate) fn scope_dropdown(&self, cx: &mut Context<Self>) -> Option<gpui::AnyElement> {
        let view = self.scope_view.as_ref()?;
        if view.choices.len() < 2 {
            return None;
        }
        let compact = self.compact(cx);
        let title = view
            .choices
            .iter()
            .find(|choice| choice.scope == view.selected)
            .map(|choice| choice.title.clone())
            .unwrap_or_default();
        let (choices, selected) = (view.choices.clone(), view.selected.clone());
        let trigger = kids!(
            crate::material::accessible_clickable(
                h_flex(),
                "sidebar-scope",
                Role::Button,
                title.clone(),
                cx,
            )
            .dbg("sidebar-scope")
            .max_w_full()
            .h(px(if compact {
                crate::material::bar_height(crate::material::Bar::Strip, true)
            } else {
                20.
            }))
            .items_center()
            .gap_1()
            .cursor_pointer()
            .map(|trigger| {
                if compact {
                    trigger.text_title(cx)
                } else {
                    trigger
                        .text_token(&cx.theme().tokens.typography.xs)
                        .font_medium()
                }
            })
            .fg(cx),
            div().clip_min().child(crate::widgets::fade_text(title)),
        )
        .dropdown_menu(move |menu, _, _| {
            let mut section = None;
            choices
                .iter()
                .fold(menu.listing(px(186.)), |menu, choice| {
                    let entered = section.replace(choice.kind) != Some(choice.kind);
                    let caption = match choice.kind {
                        ChoiceKind::All => None,
                        ChoiceKind::Group => Some(tr!("sidebar.scope_groups")),
                        ChoiceKind::Direct => Some(tr!("sidebar.scope_direct")),
                        ChoiceKind::Space => Some(tr!("sidebar.scope_spaces")),
                    };
                    menu.when_some(caption.filter(|_| entered), |menu, caption| {
                        menu.label(caption)
                    })
                    .listing_item(
                        ListingItem {
                            label: choice.title.clone(),
                            detail: (choice.kind == ChoiceKind::Group)
                                .then(|| machine_count(choice.machines)),
                            checked: choice.scope == selected,
                            muted: false,
                        },
                        SelectScope(choice.scope.clone()),
                    )
                })
                .separator()
                .menu(tr!("sidebar.scope_manage"), ManageHosts)
        })
        .marks_open(move |trigger, open| {
            trigger.child(crate::motion::Sampled::new(move |window, cx| {
                let turn = crate::motion::step(
                    "sidebar-scope-chevron",
                    if open { 1f32 } else { 0. },
                    window,
                    cx,
                );
                Icon::new(IconName::ChevronSmall)
                    .size(px(if compact { 10. } else { 9. }))
                    .flex_none()
                    .rotate(gpui::radians(turn * std::f32::consts::PI))
            }))
        })
        .touch(compact);
        Some(
            crate::on_actions!(
                div().min_w_0(),
                cx => Self::on_select_scope, Self::on_manage_hosts
            )
            .on_mouse_down(gpui::MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .child(trigger)
            .into_any_element(),
        )
    }

    fn strip(&mut self, cx: &mut Context<Self>) -> Option<Strip> {
        let view = self.scope_view.as_ref()?;
        let (entries, selected) = (view.strip.clone(), view.machine.clone());
        if entries.is_empty() {
            return None;
        }
        let lists = self.host_lists(cx);
        let machine = |entry: StripEntry| {
            let store = self.store_of(&entry.key);
            let (state, offline) = match &store {
                Some(store) => {
                    let store = store.read(cx);
                    (
                        crate::remote::connection_label(store, cx).into(),
                        !link_up(store),
                    )
                }
                None => (tr!("remote.path.offline").into(), true),
            };
            StripMachine {
                asks_user: !offline
                    && lists
                        .iter()
                        .any(|lists| lists.host == entry.key && lists.asks_user()),
                entry,
                state,
                offline,
            }
        };
        let (this_machine, machines): (Vec<_>, Vec<_>) = entries
            .into_iter()
            .map(machine)
            .partition(|machine| machine.entry.this_machine);
        Some(Strip {
            all: selected.is_none(),
            selected,
            machines,
            this_machine: this_machine.into_iter().next(),
        })
    }

    pub(super) fn render_machine_strip(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Option<gpui::AnyElement> {
        let strip = self.strip(cx)?;
        let compact = self.compact(cx);
        let size = StripSize::new(compact);
        let outside = px(size.gap / 2.);
        if compact {
            let inset = px(COMPACT_PAGE_INSET) - outside;
            return Some(
                div()
                    .w_full()
                    .flex_none()
                    .pt_1()
                    .pl(inset)
                    .when(strip.this_machine.is_some(), |frame| frame.pr(inset))
                    .child(self.render_scrolling_strip(&strip, window, cx))
                    .into_any_element(),
            );
        }
        Some(
            div()
                .w_full()
                .flex_none()
                .px(cx.theme().tokens.spacing.sm - outside)
                .pb_0p5()
                .child(
                    gpui::canvas(
                        cx.processor(move |this, bounds: gpui::Bounds<Pixels>, window, cx| {
                            let mut row =
                                this.render_fitted_strip(&strip, bounds.size.width, window, cx);
                            row.prepaint_as_root(
                                bounds.origin,
                                bounds.size.map(AvailableSpace::Definite),
                                window,
                                cx,
                            );
                            row
                        }),
                        |_, mut row, window, cx| row.paint(window, cx),
                    )
                    .w_full()
                    .h(px(size.height)),
                )
                .into_any_element(),
        )
    }

    fn render_fitted_strip(
        &self,
        strip: &Strip,
        width: Pixels,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let fixed = 1 + usize::from(strip.this_machine.is_some());
        let cells = (width / StripSize::new(false).pitch()) as usize;
        let (shown, rest) = strip.split(cells.saturating_sub(fixed));
        let more = (!rest.is_empty()).then(|| {
            let items: Vec<_> = rest.iter().map(|machine| (*machine).clone()).collect();
            self.strip_cell(
                "sidebar-strip-more",
                tr!("sidebar.scope_more_machines").into(),
                machine_square(&MachineFace::Glyph(IconName::Ellipsis), px(SQUARE), cx),
                CellState {
                    selected: false,
                    offline: false,
                    asks_user: rest.iter().any(|machine| machine.asks_user),
                },
                window,
                cx,
            )
            .dropdown_menu(move |menu, _, _| {
                items.iter().fold(menu.listing(px(112.)), |menu, machine| {
                    menu.listing_item(
                        machine.menu_item(),
                        SelectMachine(machine.entry.key.clone()),
                    )
                })
            })
        });
        let shown: Vec<_> = shown
            .into_iter()
            .map(|machine| self.machine_cell(strip, machine, window, cx))
            .collect();
        let this_machine = strip
            .this_machine
            .as_ref()
            .map(|machine| self.machine_cell(strip, machine, window, cx));
        kids!(
            h_flex().size_full().items_center(),
            self.all_cell(strip, window, cx),
            ..shown,
            ..more,
            div().flex_1(),
            ..this_machine
        )
        .into_any_element()
    }

    fn render_scrolling_strip(
        &mut self,
        strip: &Strip,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        self.advance_strip_reveal(window, cx);
        let cells: Vec<_> = strip
            .machines
            .iter()
            .map(|machine| self.machine_cell(strip, machine, window, cx))
            .collect();
        let selected = strip.selected_index();
        let this_machine = strip
            .this_machine
            .as_ref()
            .map(|machine| self.machine_cell(strip, machine, window, cx));
        kids!(
            h_flex().w_full().items_center(),
            self.all_cell(strip, window, cx),
            div()
                .flex_none()
                .w(px(1.))
                .h_5()
                .mx(px(5.))
                .bg(cx.theme().border),
            kids!(
                div().relative().flex_1().min_w_0(),
                h_flex()
                    .id("compact-machine-strip")
                    .w_full()
                    .when(strip.this_machine.is_none(), |cells| {
                        cells.pr(px(COMPACT_PAGE_INSET))
                    })
                    .overflow_x_scroll_area()
                    .track_scroll(&self.strip_scroll)
                    .edge_fades(crate::material::content_surface(cx), px(0.))
                    .children(cells),
                gpui::canvas(
                    cx.processor(move |this, _, _, cx| this.reveal_in_strip(selected, cx)),
                    |_, _, _, _| {},
                )
                .absolute()
                .size_0()
            ),
            ..this_machine
        )
        .into_any_element()
    }

    fn reveal_in_strip(&mut self, selected: Option<usize>, cx: &mut Context<Self>) {
        if !matches!(self.strip_reveal, Some(StripReveal::Pending)) {
            return;
        }
        self.strip_reveal = None;
        let Some(cell) = selected.and_then(|index| self.strip_scroll.bounds_for_item(index)) else {
            return;
        };
        let viewport = self.strip_scroll.bounds();
        let from = self.strip_scroll.offset().x;
        let margin = px(REVEAL_MARGIN);
        let (first, last) = (
            viewport.left() + margin - cell.left(),
            viewport.right() - margin - cell.right(),
        );
        let to = from
            .min(last)
            .max(first)
            .min(px(0.))
            .max(-self.strip_scroll.max_offset().x);
        if to != from {
            self.strip_reveal = Some(StripReveal::Gliding {
                from,
                to,
                since: cx.background_executor().now(),
            });
            cx.notify();
        }
    }

    fn advance_strip_reveal(&mut self, window: &mut Window, cx: &App) {
        let Some(StripReveal::Gliding { from, to, since }) = self.strip_reveal else {
            return;
        };
        let elapsed = cx
            .background_executor()
            .now()
            .saturating_duration_since(since);
        let progress = if cx.reduce_motion() {
            1.
        } else {
            crate::motion::Curve::STEP.progress(elapsed)
        };
        self.strip_scroll
            .set_offset(gpui::point(from + (to - from) * progress, px(0.)));
        if progress < 1. {
            window.request_animation_frame();
        } else {
            self.strip_reveal = None;
        }
    }

    fn all_cell(
        &self,
        strip: &Strip,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        self.strip_cell(
            "sidebar-strip-all",
            tr!("sidebar.scope_all_machines").into(),
            machine_square(&MachineFace::Glyph(IconName::SquaresFour), px(SQUARE), cx),
            CellState {
                selected: strip.all,
                offline: false,
                asks_user: strip.asks_user(),
            },
            window,
            cx,
        )
        .on_click(|_, window, cx| request(HostRequest::Machine(None), window, cx))
        .into_any_element()
    }

    fn machine_cell(
        &self,
        strip: &Strip,
        machine: &StripMachine,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> gpui::AnyElement {
        let entry = &machine.entry;
        let tooltip = if entry.this_machine {
            entry.title.clone()
        } else {
            ss!("{}\n{}", entry.title, machine.state)
        };
        let key = entry.key.clone();
        self.strip_cell(
            ss!("sidebar-strip-{}", key.name()),
            tooltip,
            machine_square(&machine.face(), px(SQUARE), cx),
            CellState {
                selected: strip.selected.as_ref() == Some(&key),
                offline: machine.offline,
                asks_user: machine.asks_user,
            },
            window,
            cx,
        )
        .on_click(move |_, window, cx| request(HostRequest::Machine(Some(key.clone())), window, cx))
        .into_any_element()
    }

    fn strip_cell(
        &self,
        id: impl Into<SharedString>,
        tooltip: SharedString,
        square: gpui::Div,
        CellState {
            selected,
            offline,
            asks_user,
        }: CellState,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> crate::material::Clickable<gpui::Div> {
        let id = id.into();
        let compact = self.compact(cx);
        let size = StripSize::new(compact);
        let radius = cx.theme().tokens.radius.sm;
        let theme = cx.theme();
        let (fill, face) = match (selected, offline) {
            (true, false) => (theme.list_active, theme.foreground),
            (true, true) => (theme.list_active, theme.muted_foreground),
            (false, false) => (theme.list_active.opacity(0.), theme.muted_foreground),
            (false, true) => (
                theme.list_active.opacity(0.),
                theme.muted_foreground.opacity(0.5),
            ),
        };
        let fill = crate::motion::step((id.clone(), "fill"), fill, window, cx);
        let face = crate::motion::step((id.clone(), "face"), face, window, cx);
        let surface = if compact {
            crate::material::content_surface(cx)
        } else {
            cx.theme().sidebar
        };
        let dot = crate::motion::shown_if(ss!("{id}-asks"), asks_user, window, cx).map(|shown| {
            div()
                .dbg(format!("{id}-asks"))
                .absolute()
                .top(px(-2.))
                .right(px(-2.))
                .child(
                    shown.fade(
                        crate::material::status_dot(surface)
                            .size(px(9.))
                            .center()
                            .child(crate::material::status_chip_dot(cx.theme().warning)),
                    ),
                )
        });
        let hover = cx.theme().list_hover;
        let hover = if selected { hover.opacity(0.) } else { hover };
        crate::material::accessible_clickable(div(), id.clone(), Role::Button, tooltip.clone(), cx)
            .aria_selected(selected)
            .with_text_tooltip(tooltip)
            .flex_none()
            .w(size.pitch())
            .h(px(size.height))
            .rounded(radius)
            .center()
            .cursor_pointer()
            .child(
                square
                    .dbg(id)
                    .relative()
                    .bg(fill)
                    .text_color(face)
                    .child(crate::motion::hover_layer(
                        None,
                        hover.opacity(0.),
                        hover,
                        radius,
                        crate::material::HOVER.into(),
                    ))
                    .children(dot),
            )
    }
}
