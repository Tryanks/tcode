use super::*;
use crate::material::{MachineFace, machine_square};
use crate::motion::Instant;
use crate::remote::{ClientAttachment, HostRequest};
use crate::scope::{ChoiceKind, StripEntry};
use crate::widgets::menu::ListingItem;

const SQUARE: f32 = 24.;
const REVEAL_MARGIN: f32 = 28.;

#[derive(Clone, Copy)]
pub(super) enum StripReveal {
    Pending,
    Gliding { from: f32, to: f32, since: Instant },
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

    fn pitch(&self) -> f32 {
        SQUARE + self.gap
    }
}

#[derive(Clone)]
struct StripMachine {
    entry: StripEntry,
    state: SmolStr,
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

pub(super) fn request(request: HostRequest, window: &mut Surface, cx: &mut ClientUi) {
    cx.global::<ClientAttachment>().requester()(request, window, cx);
}

fn machine_count(machines: usize) -> SmolStr {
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
    pub(crate) fn scope_dropdown(&self, cx: &mut ModelCx<Self>) -> Option<crate::scene::Widget> {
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
                hstack(),
                "sidebar-scope",
                Role::Button,
                title.clone(),
                cx,
            )
            .dbg("sidebar-scope")
            .max_width(crate::scene::fraction(1.))
            .height(if compact {
                crate::material::bar_height(crate::material::Bar::Strip, true)
            } else {
                20.
            })
            .items_center()
            .gap(4.0)
            .pointer()
            .map_view(|trigger| {
                if compact {
                    trigger.text_title(cx)
                } else {
                    trigger
                        .text_token(&cx.theme().tokens.typography.xs)
                        .font_medium()
                }
            })
            .fg(cx),
            block().clip_min().child(crate::widgets::fade_text(title)),
        )
        .dropdown_menu(move |menu, _, _| {
            let mut section = None;
            choices
                .iter()
                .fold(menu.listing(186.), |menu, choice| {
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
                    .size(if compact { 10. } else { 9. })
                    .fixed()
                    .rotate(turn * std::f32::consts::PI)
            }))
        })
        .touch(compact);
        Some(
            crate::on_actions!(
                block().min_width(0.0),
                cx => Self::on_select_scope, Self::on_manage_hosts
            )
            .on_press(crate::scene::PointerButton::Primary, |_, _, cx| {
                cx.stop_propagation()
            })
            .child(trigger)
            .widget(),
        )
    }

    fn strip(&mut self, cx: &mut ModelCx<Self>) -> Option<Strip> {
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
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> Option<crate::scene::Widget> {
        let strip = self.strip(cx)?;
        let compact = self.compact(cx);
        let size = StripSize::new(compact);
        let outside = size.gap / 2.;
        if compact {
            let inset = COMPACT_PAGE_INSET - outside;
            return Some(
                block()
                    .fill_width()
                    .fixed()
                    .pad_top(4.0)
                    .pad_left(inset)
                    .when(strip.this_machine.is_some(), |frame| frame.pad_right(inset))
                    .child(self.render_scrolling_strip(&strip, window, cx))
                    .widget(),
            );
        }
        Some(
            block()
                .fill_width()
                .fixed()
                .pad_x(cx.theme().tokens.spacing.sm - outside)
                .pad_bottom(2.0)
                .child(
                    block()
                        .child(self.render_fitted_strip(&strip, self.strip_width, window, cx))
                        .on_layout(cx.processor(|this, bounds: fuju::Rect, _, cx| {
                            if this.strip_width != bounds.width {
                                this.strip_width = bounds.width;
                                cx.changed();
                            }
                        }))
                        .fill_width()
                        .height(size.height),
                )
                .widget(),
        )
    }

    fn render_fitted_strip(
        &self,
        strip: &Strip,
        width: f32,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        let fixed = 1 + usize::from(strip.this_machine.is_some());
        let cells = (width / StripSize::new(false).pitch()) as usize;
        let (shown, rest) = strip.split(cells.saturating_sub(fixed));
        let more = (!rest.is_empty()).then(|| {
            let items: Vec<_> = rest.iter().map(|machine| (*machine).clone()).collect();
            self.strip_cell(
                "sidebar-strip-more",
                tr!("sidebar.scope_more_machines").into(),
                machine_square(&MachineFace::Glyph(IconName::Ellipsis), SQUARE, cx),
                CellState {
                    selected: false,
                    offline: false,
                    asks_user: rest.iter().any(|machine| machine.asks_user),
                },
                window,
                cx,
            )
            .dropdown_menu(move |menu, _, _| {
                items.iter().fold(menu.listing(112.), |menu, machine| {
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
            hstack().fill().items_center(),
            self.all_cell(strip, window, cx),
            ..shown,
            ..more,
            block().grow(),
            ..this_machine
        )
        .widget()
    }

    fn render_scrolling_strip(
        &mut self,
        strip: &Strip,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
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
            hstack().fill_width().items_center(),
            self.all_cell(strip, window, cx),
            block()
                .fixed()
                .width(1.)
                .height(20.0)
                .margin_x(5.)
                .background(cx.theme().border),
            kids!(
                block().grow().min_width(0.0),
                hstack()
                    .id("compact-machine-strip")
                    .fill_width()
                    .when(strip.this_machine.is_none(), |cells| {
                        cells.pad_right(COMPACT_PAGE_INSET)
                    })
                    .overflow_x_scroll_area()
                    .track_scroll(&self.strip_scroll)
                    .edge_fades(crate::material::content_surface(cx), 0.)
                    .children(cells),
                block().absolute().size(0.).on_layout(
                    cx.processor(move |this, _, _, cx| this.reveal_in_strip(selected, cx))
                )
            ),
            ..this_machine
        )
        .widget()
    }

    fn reveal_in_strip(&mut self, selected: Option<usize>, cx: &mut ModelCx<Self>) {
        if !matches!(self.strip_reveal, Some(StripReveal::Pending)) {
            return;
        }
        self.strip_reveal = None;
        let Some(cell) = selected.and_then(|index| self.strip_scroll.bounds_for_item(index)) else {
            return;
        };
        let viewport = self.strip_scroll.bounds();
        let from = self.strip_scroll.offset().x;
        let margin = REVEAL_MARGIN;
        let delta = if cell.x < viewport.x + margin {
            cell.x - viewport.x - margin
        } else {
            (cell.right() + margin - viewport.right()).max(0.)
        };
        let to = (from + delta).clamp(0., self.strip_scroll.max_offset().x);
        if to != from {
            self.strip_reveal = Some(StripReveal::Gliding {
                from,
                to,
                since: cx.clock().now(),
            });
            cx.changed();
        }
    }

    fn advance_strip_reveal(&mut self, window: &mut Surface, cx: &ClientUi) {
        let Some(StripReveal::Gliding { from, to, since }) = self.strip_reveal else {
            return;
        };
        let elapsed = cx.clock().now().saturating_duration_since(since);
        let progress = if cx.reduce_motion() {
            1.
        } else {
            crate::motion::Curve::STEP.progress(elapsed)
        };
        self.strip_scroll
            .set_offset(fuju::Point::new(from + (to - from) * progress, 0.));
        if progress < 1. {
            window.request_animation_frame();
        } else {
            self.strip_reveal = None;
        }
    }

    fn all_cell(
        &self,
        strip: &Strip,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
        self.strip_cell(
            "sidebar-strip-all",
            tr!("sidebar.scope_all_machines").into(),
            machine_square(&MachineFace::Glyph(IconName::SquaresFour), SQUARE, cx),
            CellState {
                selected: strip.all,
                offline: false,
                asks_user: strip.asks_user(),
            },
            window,
            cx,
        )
        .on_activate(|_, window, cx| request(HostRequest::Machine(None), window, cx))
        .widget()
    }

    fn machine_cell(
        &self,
        strip: &Strip,
        machine: &StripMachine,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Widget {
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
            machine_square(&machine.face(), SQUARE, cx),
            CellState {
                selected: strip.selected.as_ref() == Some(&key),
                offline: machine.offline,
                asks_user: machine.asks_user,
            },
            window,
            cx,
        )
        .on_activate(move |_, window, cx| {
            request(HostRequest::Machine(Some(key.clone())), window, cx)
        })
        .widget()
    }

    fn strip_cell(
        &self,
        id: impl Into<SmolStr>,
        tooltip: SmolStr,
        square: crate::scene::Block,
        CellState {
            selected,
            offline,
            asks_user,
        }: CellState,
        window: &mut Surface,
        cx: &mut ModelCx<Self>,
    ) -> crate::scene::Block {
        let id = id.into();
        let compact = self.compact(cx);
        let size = StripSize::new(compact);
        let radius = cx.theme().tokens.radius.sm;
        let theme = cx.theme();
        let fill = theme.foreground.opacity(if selected { 0.12 } else { 0. });
        let face = match (selected, offline) {
            (true, false) => theme.foreground,
            (true, true) | (false, false) => theme.muted_foreground,
            (false, true) => theme.muted_foreground.opacity(0.5),
        };
        let fill = crate::motion::step((id.clone(), "fill"), fill, window, cx);
        let face = crate::motion::step((id.clone(), "face"), face, window, cx);
        let surface = if compact {
            crate::material::content_surface(cx)
        } else {
            cx.theme().sidebar
        };
        let dot = crate::motion::shown_if(ss!("{id}-asks"), asks_user, window, cx).map(|shown| {
            block()
                .dbg(format!("{id}-asks"))
                .absolute()
                .top(-2.)
                .right(-2.)
                .child(
                    shown.fade(
                        crate::material::status_dot(surface)
                            .size(9.)
                            .center()
                            .child(crate::material::status_chip_dot(cx.theme().warning)),
                    ),
                )
        });
        let hover = cx.theme().list_hover;
        let hover = if selected { hover.opacity(0.) } else { hover };
        crate::material::accessible_clickable(
            block(),
            id.clone(),
            Role::Button,
            tooltip.clone(),
            cx,
        )
        .aria_selected(selected)
        .with_text_tooltip(tooltip)
        .fixed()
        .width(size.pitch())
        .height(size.height)
        .round(radius)
        .center()
        .pointer()
        .child(
            square
                .dbg(id)
                .background(fill)
                .ink(face)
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
