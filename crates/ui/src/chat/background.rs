use crate::motion::Instant;
use crate::session::WeakModel;
use crate::ui_prelude::*;
use agent::{BackgroundKind, BackgroundStop, ScheduledWake};
use fuju::Role;
use std::cell::RefCell;
use std::collections::{HashMap, HashSet};
use std::rc::Rc;
use std::time::Duration;
use tcode_protocol::BackgroundTaskStatus;

use super::{ChatView, command_terminals};
use crate::overlay::ConfirmSpec;
use crate::store::WorkspaceStore;
use crate::widgets::spinner::Spinner;
use crate::widgets::tooltip::TooltipTrigger as _;

#[derive(Clone, PartialEq)]
pub(in crate::chat) struct Background {
    pub(in crate::chat) harness: String,
    stop: BackgroundStop,
    operates: bool,
    stops_terminals: bool,
    pub(in crate::chat) rows: Vec<BackgroundTaskStatus>,
    wakes: Vec<ScheduledWake>,
    commands: usize,
    stops_seen: HashMap<String, Instant>,
}

impl Background {
    pub(in crate::chat) fn of(
        store: &WorkspaceStore,
        session_id: &str,
        cx: &ClientUi,
    ) -> Option<Self> {
        let status = store.session_status_for(Some(session_id), cx)?;
        if status.background_tasks.is_empty()
            && status.scheduled_wakes.is_empty()
            && !command_terminals::present(store, session_id, cx)
        {
            return None;
        }
        Some(Self {
            harness: store.harness_name_for(Some(session_id), cx),
            stop: status
                .background_control
                .map_or(BackgroundStop::None, |control| control.stop),
            operates: !store.view_only(),
            stops_terminals: store.space_allows(|policy| policy.terminals),
            rows: status.background_tasks.clone(),
            wakes: status.scheduled_wakes.clone(),
            commands: command_terminals::running(status),
            stops_seen: status
                .background_tasks
                .iter()
                .filter_map(|row| {
                    let seen = store.stop_seen(Some(session_id), Some(&row.task.id), cx)?;
                    Some((row.task.id.clone(), seen))
                })
                .collect(),
        })
    }

    pub(in crate::chat) fn waited(
        &self,
        row: &BackgroundTaskStatus,
        cx: &ClientUi,
    ) -> Option<Duration> {
        let seen = self.stops_seen.get(&row.task.id)?;
        Some(cx.clock().now().saturating_duration_since(*seen))
    }

    pub(in crate::chat) fn summary(&self) -> SmolStr {
        let harness = self.harness_rows().next().is_some().then(|| {
            tr_s!(
                "background.running",
                harness = self.harness.as_str(),
                count = self.harness_running()
            )
        });
        let host = (self.commands > 0)
            .then(|| tr_s!("background.running_terminal", count = self.commands));
        crate::i18n::join_list(harness.into_iter().chain(host).chain(self.scheduled())).into()
    }

    fn scheduled(&self) -> Option<String> {
        scheduled(self.wakes.len())
    }

    pub(in crate::chat) fn pill(&self) -> Pill {
        let running = self.running();
        if running > 0 {
            return Pill {
                label: tr_s!("background.pill", count = running).into(),
                mark: PillMark::Running,
            };
        }
        if let Some(scheduled) = self.scheduled() {
            return Pill {
                label: scheduled.into(),
                mark: PillMark::Scheduled,
            };
        }
        let kind = self
            .harness_rows()
            .next()
            .map_or(BackgroundKind::Command, |row| row.task.kind);
        Pill {
            label: tr_s!("background.title").into(),
            mark: PillMark::Over(kind),
        }
    }

    fn harness_rows(&self) -> impl Iterator<Item = &BackgroundTaskStatus> {
        self.rows.iter().filter(|row| row.terminal.is_none())
    }

    fn harness_running(&self) -> usize {
        self.harness_rows().filter(|row| !row.ended).count()
    }

    pub(in crate::chat) fn running(&self) -> usize {
        self.harness_running() + self.commands
    }

    fn stops(&self, row: &BackgroundTaskStatus) -> bool {
        let offered = if row.terminal.is_some() {
            self.stops_terminals
        } else {
            self.stop.stops()
        };
        self.operates && row.listed && offered
    }

    pub(in crate::chat) fn task_for(&self, item_id: &str) -> Option<&BackgroundTaskStatus> {
        self.rows
            .iter()
            .find(|row| row.task.item_id.as_deref() == Some(item_id))
    }

    fn stoppable(&self) -> Vec<&BackgroundTaskStatus> {
        self.rows
            .iter()
            .filter(|row| self.stops(row) && !row.ended && row.stopping_since.is_none())
            .collect()
    }
}

#[derive(Clone, PartialEq)]
pub(in crate::chat) struct Pill {
    pub(in crate::chat) label: SmolStr,
    pub(in crate::chat) mark: PillMark,
}

#[derive(Clone, Copy, PartialEq)]
pub(in crate::chat) enum PillMark {
    Running,
    Scheduled,
    Over(BackgroundKind),
}

impl PillMark {
    pub(in crate::chat) fn icon(self) -> Option<IconName> {
        match self {
            Self::Running => None,
            Self::Scheduled => Some(IconName::Clock),
            Self::Over(kind) => Some(kind_icon(kind)),
        }
    }
}

pub(in crate::chat) fn scheduled(count: usize) -> Option<String> {
    (count > 0).then(|| tr_s!("background.scheduled", count = count))
}

pub(in crate::chat) type Leave = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;

pub(in crate::chat) type OpenedWakes = Rc<RefCell<HashSet<String>>>;

#[derive(Clone)]
pub(in crate::chat) struct Place {
    pub(in crate::chat) store: Model<WorkspaceStore>,
    pub(in crate::chat) session_id: String,
    pub(in crate::chat) chat: WeakModel<ChatView>,
    pub(in crate::chat) key: &'static str,
    pub(in crate::chat) highlight: Option<String>,
    pub(in crate::chat) touch: bool,
    pub(in crate::chat) leave: Option<Leave>,
    pub(in crate::chat) redraw: Rc<dyn Fn(&mut ClientUi)>,
    pub(in crate::chat) opened: OpenedWakes,
}

impl Place {
    pub(in crate::chat) fn go(
        &self,
        window: &mut Surface,
        cx: &mut ClientUi,
        then: impl FnOnce(&mut ChatView, &mut Surface, &mut crate::session::ModelCx<ChatView>) + 'static,
    ) {
        if let Some(leave) = &self.leave {
            leave(window, cx);
        }
        let chat = self.chat.clone();
        window.defer(cx, move |window, cx| {
            let _ = chat.update(cx, |chat, cx| then(chat, window, cx));
        });
    }
}

pub(in crate::chat) fn stops_any(
    store: &WorkspaceStore,
    session_id: Option<&str>,
    cx: &ClientUi,
) -> bool {
    session_id
        .and_then(|id| Background::of(store, id, cx))
        .is_some_and(|background| !background.stoppable().is_empty())
}

pub(in crate::chat) fn stop_all(
    store: &Model<WorkspaceStore>,
    session_id: Option<&str>,
    touch: bool,
    motion: &crate::motion::owned::Owned,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<Widget> {
    let names: Vec<String> = session_id
        .and_then(|id| Background::of(store.read(cx), id, cx))
        .iter()
        .flat_map(Background::stoppable)
        .map(|row| crate::chat::model::one_line(&row.task.name))
        .collect();
    let shown = motion.shown(
        "background-stop-all",
        (!names.is_empty()).then_some(()),
        window,
        cx,
    )?;
    let (store, session_id) = (store.clone(), session_id.map(str::to_owned));
    let ask = Rc::new(move |window: &mut Surface, cx: &mut ClientUi| {
        cx.stop_propagation();
        let (Some(session_id), false) = (session_id.clone(), names.is_empty()) else {
            return;
        };
        let (store, names) = (store.clone(), names.clone());
        window.confirm_dialog(
            cx,
            ConfirmSpec::new(
                match names.len() {
                    1 => tr!("background.stop_confirm_title_one"),
                    count => tr!("background.stop_confirm_title", count = count),
                },
                tr!(
                    "background.stop_confirm_description",
                    names = names.join("\n")
                ),
                tr!("background.stop_confirm"),
                move |_, cx| {
                    store.update(cx, |store, _| {
                        store.stop_background_task(session_id.clone(), None)
                    });
                    true
                },
            )
            .danger(),
        );
    });
    let stop = Button::new_dbg("background-stop-all")
        .outline_xs()
        .text_secondary(false, cx)
        .label(tr!("background.stop_all"))
        .on_activate(clone_move!(ask => move |_, window, cx| ask(window, cx)));
    let stop = block()
        .id("background-stop-all-touch")
        .fixed()
        .when(touch, |hit| {
            hit.horizontal()
                .items_center()
                .min_height(crate::material::TOUCH_TARGET)
                .on_activate(move |_, window, cx| ask(window, cx))
        })
        .child(stop);
    Some(shown.fold_across(stop))
}

pub(in crate::chat) fn body(
    background: &Background,
    place: &Place,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let rows = background
        .harness_rows()
        .map(|row| (ss!("{}-bg-{}", place.key, row.task.id), row.clone()));
    let rows = crate::motion::keyed(
        ss!("{}-background-rows", place.key),
        rows,
        window,
        cx,
        |_, row, window, cx| self::row(background, row, place, window, cx),
    )
    .render(vstack().full_min());
    let harness_rows = background.harness_rows().next().is_some();
    let no_stop = (harness_rows && !background.stop.stops()).then(|| {
        block()
            .dbg("background-no-stop")
            .fill_width()
            .pad_x(4.0)
            .pad_top(4.0)
            .text_secondary(place.touch, cx)
            .muted_fg(cx)
            .child(tr!(
                "background.no_stop",
                harness = background.harness.as_str()
            ))
    });
    let terminals =
        command_terminals::present(place.store.read(cx), &place.session_id, cx).then(|| {
            let title = block()
                .pad_x(4.0)
                .pad_top(4.0)
                .text_secondary(place.touch, cx)
                .muted_fg(cx)
                .child(fade_text(tr!("terminal.title")));
            let rows = command_terminals::rows(place, None, window, cx);
            kids!(vstack().full_min(), if harness_rows => title, rows)
        });
    let titled = harness_rows || terminals.is_some();
    let wakes = background
        .wakes
        .iter()
        .map(|wake| (ss!("{}-wake-{}", place.key, wake.id), wake.clone()));
    let wakes = crate::motion::keyed(
        ss!("{}-wake-rows", place.key),
        wakes,
        window,
        cx,
        |key, wake, window, cx| wake_row(key, wake, place, window, cx),
    )
    .render(vstack().full_min());
    let wakes_title = (titled && !background.wakes.is_empty()).then(|| {
        block()
            .pad_x(4.0)
            .pad_top(4.0)
            .text_secondary(place.touch, cx)
            .muted_fg(cx)
            .child(fade_text(tr!("background.scheduled_title")))
    });
    kids!(
        vstack().full_min(),
        rows,
        ..no_stop,
        ..terminals,
        ..wakes_title,
        wakes
    )
    .widget()
}

pub(in crate::chat) fn wake_row(
    key: &SmolStr,
    wake: &ScheduledWake,
    place: &Place,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let touch = place.touch;
    crate::time::redraw_each_minute(ss!("{key}-minute"), window, cx);
    let whole = place.opened.borrow().contains(&wake.id);
    let now = crate::time::now_local(cx);
    let next = wake
        .next_at
        .map(|at| place.store.read(cx).host_moment_here(at) / 1000)
        .filter(|at| *at > crate::time::now_secs(cx))
        .map(|at| crate::time::format_moment(at, now));
    let when = if wake.recurring {
        let next = next.map(|time| tr_s!("background.scheduled_next", time = time));
        [Some(wake.schedule.clone()), next]
    } else {
        [Some(tr_s!("background.scheduled_once")), next]
    };
    let when = when.into_iter().flatten().collect::<Vec<_>>().join(" · ");
    let name = crate::chat::model::one_line(&wake.prompt);
    let label = format!("{name} · {when}");
    let radius = crate::material::radius_card(cx);
    let prompt = block()
        .fill_width()
        .text_body(touch, cx)
        .fg(cx)
        .map_view(|prompt| {
            if whole {
                prompt
                    .id(ss!("{key}-prompt"))
                    .max_height(WAKE_PROMPT_HEIGHT)
                    .overflow_y_scroll()
                    .whitespace_normal()
                    .child(wake.prompt.trim().to_owned())
                    .widget()
            } else {
                prompt.clip().child(fade_text(name)).widget()
            }
        });
    let selector = key.to_string();
    kids!(
        crate::material::accessible_clickable(hstack(), ss!("{key}-row"), Role::Button, label, cx,)
            .aria_expanded(whole)
            .dbg(selector)
            .full_min()
            .pad_x(4.0)
            .pad_y(4.0)
            .gap(8.0)
            .items_start()
            .round(radius)
            .pointer()
            .when(touch, |row| row.min_height(crate::material::TOUCH_TARGET)),
        crate::material::row_hover(radius, cx),
        block()
            .fixed()
            .pad_top(2.0)
            .child(Icon::new(IconName::Clock).small().muted_fg(cx)),
        kids!(
            vstack().grow_clip(),
            prompt,
            block()
                .fill_width()
                .clip()
                .text_secondary(touch, cx)
                .muted_fg(cx)
                .child(fade_text(when))
        )
    )
    .on_activate(
        clone_move!(id = wake.id, opened = place.opened, redraw = place.redraw => move |_, _, cx| {
            let mut opened = opened.borrow_mut();
            if !opened.remove(&id) {
                opened.insert(id.clone());
            }
            redraw(cx);
        }),
    )
    .widget()
}

const WAKE_PROMPT_HEIGHT: f32 = 160.;

pub(in crate::chat) fn kind_icon(kind: BackgroundKind) -> IconName {
    match kind {
        BackgroundKind::Command => IconName::SquareTerminal,
        BackgroundKind::Agent => IconName::Bot,
        BackgroundKind::Other => IconName::CircleDot,
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in crate::chat) enum Standing {
    Running,
    Stopping,
    Unanswered,
    Ended,
}

impl Standing {
    pub(in crate::chat) fn of(row: &BackgroundTaskStatus, waited: Option<Duration>) -> Self {
        match row.stopping_since {
            _ if row.ended => Self::Ended,
            Some(_) if waited.is_some_and(|waited| waited >= crate::composer::UNANSWERED) => {
                Self::Unanswered
            }
            Some(_) => Self::Stopping,
            None => Self::Running,
        }
    }
}

fn wake_when_unanswered(
    row: &BackgroundTaskStatus,
    place: &Place,
    waited: Option<Duration>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let (Some(since), Some(waited)) = (row.stopping_since, waited) else {
        return;
    };
    let left = crate::composer::UNANSWERED.saturating_sub(waited);
    if left.is_zero() {
        return;
    }
    let redraw = place.redraw.clone();
    let id = ss!("{}-bg-wake-{}-{since}", place.key, row.task.id);
    window.local(id, cx, move |window, cx| {
        cx.spawn_in(window, async move |_, cx| {
            cx.clock().sleep(left).await;
            let _ = cx.with_surface(|_, cx| redraw(cx));
        })
    });
}

pub(in crate::chat) fn wash(
    key: &str,
    highlighted: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Option<fuju::Color> {
    let accent = cx.theme().accent;
    crate::motion::shown_if(ss!("{key}-wash"), highlighted, window, cx)
        .map(|shown| accent.opacity(shown.progress()))
}

pub(in crate::chat) fn stop_button(place: &Place, key: &str, task_id: String) -> Button {
    let (store, session_id) = (place.store.clone(), place.session_id.clone());
    let button = Button::new(ss!("{key}-stop"))
        .dbg(format!("background-stop-{task_id}"))
        .ghost_xs()
        .touch(place.touch)
        .tooltip(tr!("background.stop_task"));
    let button = if place.touch {
        button.label(tr!("background.stop"))
    } else {
        button.icon(IconName::Square)
    };
    button.on_activate(move |_, _, cx| {
        cx.stop_propagation();
        store.update(cx, |store, _| {
            store.stop_background_task(session_id.clone(), Some(task_id.clone()))
        });
    })
}

pub(in crate::chat) fn controls(
    background: &Background,
    row: &BackgroundTaskStatus,
    place: &Place,
    key: &str,
    elapsed: bool,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> Widget {
    let waited = background.waited(row, cx);
    let standing = Standing::of(row, waited);
    wake_when_unanswered(row, place, waited, window, cx);
    let task = &row.task;
    let elapsed = (elapsed && standing != Standing::Ended).then(|| {
        let first_seen = !task.started_reported;
        let clock = crate::widgets::clock::Clock::since(
            ss!("{key}-elapsed"),
            place.store.read(cx).host_moment_here(task.started_at),
            if first_seen {
                |elapsed| {
                    format!("≥ {}", crate::chat::model::format_elapsed_seconds(elapsed)).into()
                }
            } else {
                |elapsed| crate::chat::model::format_elapsed_seconds(elapsed).into()
            },
        );
        let harness = background.harness.clone();
        block()
            .id(ss!("{key}-elapsed-wrap"))
            .fixed()
            .single_line()
            .child(clock)
            .when(first_seen, |clock| {
                clock.with_text_tooltip(tr!("background.first_seen", harness = harness.as_str()))
            })
    });
    let state = crate::motion::cross_fade_part(
        ss!("{key}-state"),
        standing,
        window,
        cx,
        |standing, _, cx| {
            let theme = cx.theme();
            match standing {
                Standing::Running | Standing::Unanswered => crate::empty(),
                Standing::Stopping => kids!(
                    hstack().gap(4.0).items_center().single_line(),
                    Spinner::new().xsmall().color(theme.muted_foreground),
                    fade_text(tr!("background.stopping"))
                )
                .widget(),
                Standing::Ended => block()
                    .single_line()
                    .child(fade_text(tr!("background.ended")))
                    .widget(),
            }
        },
    );
    let stop = (standing == Standing::Running && background.stops(row))
        .then(|| stop_button(place, key, task.id.clone()));
    let force = (standing == Standing::Unanswered && background.operates).then(|| {
        let (store, session_id, harness) = (
            place.store.clone(),
            place.session_id.clone(),
            background.harness.clone(),
        );
        Button::new(ss!("{key}-force"))
            .dbg("background-force-terminate")
            .danger()
            .xsmall()
            .touch(place.touch)
            .label(tr!("background.force_terminate"))
            .tooltip(tr!(
                "background.unanswered_detail",
                harness = harness.as_str()
            ))
            .on_activate(move |_, window, cx| {
                cx.stop_propagation();
                crate::composer::confirm_force_terminate(
                    &store,
                    session_id.clone(),
                    harness.clone(),
                    window,
                    cx,
                );
            })
    });
    kids!(
        hstack()
            .fixed()
            .gap(4.0)
            .items_center()
            .text_secondary(place.touch, cx)
            .muted_fg(cx),
        ..elapsed,
        state,
        ..stop,
        ..force
    )
    .widget()
}

fn row(
    background: &Background,
    row: &BackgroundTaskStatus,
    place: &Place,
    window: &mut Surface,
    cx: &mut ClientUi,
) -> impl crate::scene::IntoWidget + use<> {
    let standing = Standing::of(row, background.waited(row, cx));
    let task = &row.task;
    let id = task.id.clone();
    let key = format!("{}-bg-{}", place.key, id);
    let muted = cx.theme().muted_foreground;
    let name = crate::chat::model::one_line(&task.name);
    let highlighted = place.highlight.is_some() && place.highlight == task.item_id;
    let wash = wash(&key, highlighted, window, cx);
    let radius = crate::material::radius_card(cx);
    let controls = controls(background, row, place, &key, true, window, cx);
    let transcript = (standing == Standing::Running && task.kind == BackgroundKind::Agent)
        .then(|| {
            transcript(
                place.store.read(cx),
                &place.session_id,
                task.item_id.as_deref()?,
            )
        })
        .flatten();
    let line = kids!(
        hstack()
            .full_min()
            .gap(8.0)
            .items_center()
            .when(place.touch, |line| line.min_height(44.)),
        Icon::new(kind_icon(task.kind)).small().fixed().ink(muted),
        block()
            .grow_clip()
            .map_view(|name| {
                if task.kind == BackgroundKind::Command {
                    name.text_meta_mono(place.touch, cx)
                } else {
                    name.text_body(place.touch, cx)
                }
            })
            .ink(if standing == Standing::Ended {
                muted
            } else {
                cx.theme().foreground
            })
            .child(fade_text(SmolStr::from(name.clone()))),
        controls
    );
    let item = task.item_id.clone();
    let place = place.clone();
    let selector = id.clone();
    kids!(
        crate::material::accessible_clickable(vstack(), ss!("{key}-row"), Role::Button, name, cx)
            .dbg(format!("background-row-{selector}"))
            .full_min()
            .pad_x(4.0)
            .pad_y(4.0)
            .round(radius)
            .when_some(wash, |row, wash| row.background(wash))
            .when(standing == Standing::Ended, |row| row.opacity(0.6)),
        crate::material::row_hover(radius, cx),
        line
    )
    .map_view(|row| match (transcript, item) {
        (Some(mirror), _) => row.pointer().on_activate(move |_, window, cx| {
            let mirror = mirror.clone();
            place.go(window, cx, move |chat, window, cx| {
                chat.open_subagent(mirror, window, cx)
            });
        }),
        (None, Some(item)) => row.pointer().on_activate(move |_, window, cx| {
            let item = item.clone();
            place.go(window, cx, move |chat, window, cx| {
                chat.locate_item(&item, window, cx)
            });
        }),
        (None, None) => row,
    })
}

fn transcript(store: &WorkspaceStore, lead: &str, item: &str) -> Option<String> {
    let sessions = store.sidebar_sessions();
    let under_lead = |meta: &tcode_core::project::SessionMeta| {
        let mut parent = meta.parent_session_id.as_deref();
        for _ in 0..sessions.len() {
            match parent {
                Some(id) if id == lead => return true,
                Some(id) => {
                    parent = store
                        .thread_meta(id)
                        .and_then(|meta| meta.parent_session_id.as_deref())
                }
                None => return false,
            }
        }
        false
    };
    sessions
        .iter()
        .find(|meta| meta.native_subagent.as_deref() == Some(item) && under_lead(meta))
        .map(|meta| meta.id.clone())
}

const POINTED_OUT: Duration = Duration::from_secs(4);

impl ChatView {
    pub(in crate::chat) fn background(&self, cx: &ClientUi) -> Option<Background> {
        Background::of(
            self.workspace_store.read(cx),
            self.session_id.as_deref()?,
            cx,
        )
    }

    pub(in crate::chat) fn background_place(
        &self,
        key: &'static str,
        cx: &mut crate::session::ModelCx<Self>,
    ) -> Option<Place> {
        let view = cx.owner().downgrade();
        Some(Place {
            store: self.workspace_store.clone(),
            session_id: self.session_id.clone()?,
            chat: view.clone(),
            key,
            highlight: self.background_highlight.clone(),
            touch: self.window_state.read(cx).compact,
            leave: Some(Rc::new(clone_move!(view => move |_, cx| {
                let _ = view.update(cx, |chat, cx| chat.set_background_open(false, cx));
            }))),
            redraw: Rc::new(move |cx| {
                let _ = view.update(cx, |_, cx| cx.changed());
            }),
            opened: self.opened_wakes.clone(),
        })
    }

    pub(in crate::chat) fn set_background_open(
        &mut self,
        open: bool,
        cx: &mut crate::session::ModelCx<Self>,
    ) {
        if self.background_open != open {
            self.background_open = open;
            cx.changed();
        }
    }

    pub(in crate::chat) fn reveal_background(
        &mut self,
        item_id: String,
        cx: &mut crate::session::ModelCx<Self>,
    ) {
        self.background_highlight = Some(item_id.clone());
        let highlight = self.background_highlight.clone();
        self.rail
            .update(cx, |rail, cx| rail.highlight_background(highlight, cx));
        if !self.body.rail() {
            self.background_open = true;
        }
        self.background_unmark = Some(cx.spawn_after(POINTED_OUT, move |chat, cx| {
            if chat.background_highlight.as_deref() == Some(item_id.as_str()) {
                chat.background_highlight = None;
                chat.rail
                    .update(cx, |rail, cx| rail.highlight_background(None, cx));
                cx.changed();
            }
        }));
        cx.changed();
    }

    pub(in crate::chat) fn locate_item(
        &mut self,
        item_id: &str,
        _: &mut Surface,
        cx: &mut crate::session::ModelCx<Self>,
    ) {
        self.timeline
            .update(cx, |timeline, cx| timeline.locate(item_id, cx));
    }

    pub(in crate::chat) fn open_subagent(
        &mut self,
        mirror: String,
        window: &mut Surface,
        cx: &mut crate::session::ModelCx<Self>,
    ) {
        let host = super::side::agent_host(
            &cx.owner().downgrade(),
            None,
            self.session_id.is_some(),
            &self.window_state,
            cx,
        );
        let store = self.workspace_store.clone();
        window.defer(cx, move |window, cx| {
            crate::agents_panel::open_agent(&store, mirror, host, None, window, cx)
        });
    }
}

#[cfg(test)]
mod tests {
    use crate::test_frames::{Driver, TestPage};
    use agent::{
        AgentEvent, ItemStatus,
        test_support::{ev, item},
    };
    use tcode_protocol::{Command, ServerEvent, Topic};

    use super::*;
    use crate::chat::tests::*;
    use crate::test_frames::{click, draw_settled};

    fn task(id: &str, item_id: Option<&str>, name: &str) -> BackgroundTaskStatus {
        BackgroundTaskStatus {
            task: agent::BackgroundTask {
                id: id.into(),
                name: name.into(),
                kind: BackgroundKind::Command,
                item_id: item_id.map(str::to_owned),
                started_at: 1,
                started_reported: false,
            },
            listed: true,
            stopping_since: None,
            ended: false,
            terminal: None,
            label: None,
        }
    }

    fn stops(thread: &ScriptedThread) -> Vec<Option<String>> {
        thread
            .commands()
            .into_iter()
            .filter_map(|cmd| match cmd {
                Command::StopBackgroundTask { task_id, .. } => Some(task_id),
                _ => None,
            })
            .collect()
    }

    fn backgrounded(
        cx: &mut TestPage,
        tasks: Vec<BackgroundTaskStatus>,
        width: f32,
    ) -> (ScriptedThread, Model<ChatView>, &mut Driver) {
        backgrounded_before(cx, tasks, width, 1)
    }

    fn backgrounded_before(
        cx: &mut TestPage,
        tasks: Vec<BackgroundTaskStatus>,
        width: f32,
        ran: usize,
    ) -> (ScriptedThread, Model<ChatView>, &mut Driver) {
        let mut events = vec![
            ev::turn_started("t1"),
            user_event("u1", "Start the dev server and the tests."),
            ev::started(item::cmd("call_1", "npm run dev", ItemStatus::InProgress)),
            AgentEvent::ItemBackgrounded {
                item_id: "call_1".into(),
                parent_item_id: None,
            },
            ev::turn_done("t1"),
            ev::turn_started("t2"),
            user_event("u2", "Run the tests once more."),
        ];
        events.extend((0..ran).map(|index| {
            ev::completed(item::cmd_done(
                &format!("call_{}", 3 + index),
                "cargo test",
                "",
                Some(0),
            ))
        }));
        events.push(ev::turn_done("t2"));
        let mut thread = ScriptedThread::new(cx, events, 0, false);
        thread.status.background_tasks = tasks;
        thread.host.seed_status(thread.status.clone());
        let store = thread.store.clone();
        let window_state = cx.model(|_| crate::window_state::WindowState::default());
        let (chat, cx) = add_chat_window_hosting_dialogs(cx, |window, cx| {
            ChatView::new(store, window_state, Some(THREAD.to_owned()), window, cx)
        });
        cx.resize(fuju::Size::new(width, 900.));
        cx.update(|_, cx| cx.set_reduce_motion(true));
        thread.deliver(cx);
        draw_settled(cx);
        thread.clear_outgoing();
        (thread, chat, cx)
    }

    #[test]
    fn the_commands_card_fills_its_height_under_a_taller_row() {
        let cx = &mut crate::test_frames::TestPage::new();
        const RAN: usize = 80;
        let (_thread, _chat, cx) = backgrounded_before(
            cx,
            vec![task("98412", Some("call_1"), "npm run dev")],
            1_400.,
            RAN,
        );
        let bounds = |cx: &mut Driver, selector: String| {
            cx.bounds(selector.clone().leak())
                .unwrap_or_else(|| panic!("{selector} is drawn"))
        };
        let stopped = bounds(cx, "rail-command-call_1".into());
        let newest = bounds(cx, format!("rail-command-call_{}", 2 + RAN));
        assert!(
            stopped.size.height > newest.size.height,
            "the row with a stop is the taller: {stopped:?} {newest:?}"
        );
        let more = bounds(cx, "rail-commands-more".into());
        let card = bounds(cx, "rail-card-frame-commands".into());
        let inset = cx.update(|_, cx| cx.theme().tokens.spacing.sm);
        let left = card.bottom() - inset - more.bottom();
        assert!(
            left < newest.size.height,
            "the card has no room for another command: {left:?} under its count, \
             a row being {:?}",
            newest.size.height
        );
    }

    #[test]
    fn background_work_is_one_list_whichever_way_it_is_reached() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (thread, _chat, cx) = backgrounded(
            cx,
            vec![
                task("98412", Some("call_1"), "npm run dev"),
                task("98413", None, "cargo watch -x test"),
            ],
            1_400.,
        );
        let row = |cx: &mut Driver, selector: &'static str| {
            cx.bounds(selector)
                .unwrap_or_else(|| panic!("the Commands card lists {selector}"))
        };
        let earlier = row(cx, "rail-command-call_1");
        let unnamed = row(cx, "rail-command-98413");
        let latest = row(cx, "rail-command-call_3");
        assert!(
            earlier.top() < latest.top() && unnamed.top() < latest.top(),
            "the work in the background comes before the latest turn's commands"
        );
        assert!(
            cx.bounds("background-pill").is_none(),
            "no pill beside the rail"
        );
        click(cx, "background-stop-98412");
        assert_eq!(stops(&thread), [Some("98412".to_owned())]);
        assert!(cx.bounds("background-link-call_1").is_none());
        click(cx, "rail-command-call_1");
        assert!(
            cx.bounds("background-link-call_1").is_some(),
            "the row opens its call's window"
        );

        cx.resize(fuju::Size::new(900., 900.));
        draw_settled(cx);
        assert!(
            cx.bounds("rail-command-call_1").is_none(),
            "no rail at this width"
        );
        assert!(
            cx.bounds("background-row-98413").is_none(),
            "the list is shut"
        );
        click(cx, "background-link-call_1");
        assert!(
            cx.bounds("background-row-98413").is_some(),
            "the call's window opens the list"
        );
        click(cx, "background-stop-98413");
        assert_eq!(stops(&thread), [Some("98413".to_owned())]);
    }

    fn host_row() -> BackgroundTaskStatus {
        BackgroundTaskStatus {
            terminal: Some(7),
            label: None,
            ..task("terminal:7", None, "npm test")
        }
    }

    fn list_terminal(thread: &mut ScriptedThread, tasks: Vec<BackgroundTaskStatus>) {
        thread.status.command_terminals = vec![crate::test_client::terminal_status(
            7,
            Some("npm test"),
            None,
        )];
        thread.status.background_tasks = tasks;
        thread.status.background_control = None;
        thread.host.seed_status(thread.status.clone());
    }

    #[test]
    fn a_command_terminal_offers_stop_on_a_harness_that_cannot_stop() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (mut thread, chat, cx) = backgrounded(cx, Vec::new(), 1_400.);
        let watcher = task("98413", None, "cargo watch -x test");
        list_terminal(&mut thread, vec![watcher, host_row()]);
        draw_settled(cx);
        assert!(cx.bounds("rail-command-98413").is_some());
        assert!(cx.bounds("background-stop-98413").is_none());
        click(cx, "background-stop-terminal:7");
        assert_eq!(stops(&thread), [Some("terminal:7".to_owned())]);

        let window_state = chat.read_with(cx, |chat, _| chat.window_state.clone());
        window_state.update(cx, |state, cx| state.set_compact(true, cx));
        cx.resize(fuju::Size::new(393., 852.));
        draw_settled(cx);
        click(cx, "background-pill");
        assert!(cx.bounds("background-no-stop").is_some());
        assert!(cx.bounds("background-stop-98413").is_none());
        assert!(
            cx.bounds("background-row-terminal:7").is_none(),
            "a command terminal is listed once"
        );

        list_terminal(&mut thread, vec![host_row()]);
        draw_settled(cx);
        assert!(cx.bounds("background-no-stop").is_none());
        click(cx, "background-stop-terminal:7");
        assert_eq!(stops(&thread), [Some("terminal:7".to_owned())]);

        click(cx, "terminal-row-7");
        assert!(
            cx.bounds("terminal-row-7").is_none(),
            "the sheet gives way to the terminal"
        );
        assert_eq!(
            window_state.read_with(cx, |state, _| state.destination()),
            crate::window_state::Destination::Terminal
        );
    }

    #[test]
    fn a_space_without_terminals_is_offered_no_stop_for_a_command_terminal() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (mut thread, _chat, cx) = backgrounded(cx, Vec::new(), 1_400.);
        let watcher = task("98413", None, "cargo watch -x test");
        let link = thread.host.link.clone();
        link.subscribe(tcode_protocol::Subscription {
            topic: Topic::Scope,
            after: None,
            known_index: None,
        })
        .unwrap();
        thread.host.push_req(
            link.subscription_request_id(&Topic::Scope).unwrap(),
            Topic::Scope,
            ServerEvent::ScopeSnapshot {
                scope: tcode_protocol::Scope::Space {
                    space_id: "team".into(),
                    space_name: "Team".into(),
                    projects: Vec::new(),
                    providers: Vec::new(),
                    policy: tcode_protocol::SpacePolicy {
                        terminals: false,
                        ..tcode_protocol::SpacePolicy::unrestricted()
                    },
                },
                host_unix_ms: 0,
                view_only: false,
                home: None,
            },
        );
        draw_settled(cx);
        thread
            .store
            .update(cx, |store, cx| store.show_alone(THREAD.into(), cx));
        let mut meta = tcode_core::project::SessionMeta::new(
            agent::ProviderKind::Codex,
            std::env::temp_dir(),
            None,
        );
        meta.id = THREAD.into();
        thread.event(
            Topic::SpaceIndex {
                space_id: "team".into(),
            },
            tcode_protocol::test_support::index_snapshot(Vec::new(), vec![meta]),
        );
        thread.send_window(Vec::new());
        list_terminal(&mut thread, vec![watcher, host_row()]);
        thread.status.background_control = Some(agent::BackgroundControl {
            stop: BackgroundStop::Each,
            move_running: false,
            reads_output: false,
        });
        thread.host.seed_status(thread.status.clone());
        draw_settled(cx);
        assert!(cx.bounds("background-stop-98413").is_some());
        assert!(cx.bounds("background-stop-all").is_some());
        assert!(cx.bounds("rail-command-terminal:7").is_none());
        assert!(cx.bounds("terminal-row-7").is_some());
        assert!(cx.bounds("terminal-row-close-7").is_none());
        assert!(
            cx.bounds("background-stop-terminal:7").is_none(),
            "a space without terminals is offered no stop its host refuses"
        );
        thread.status.background_tasks = vec![host_row()];
        thread.host.seed_status(thread.status.clone());
        draw_settled(cx);
        assert!(cx.bounds("terminal-row-7").is_some());
        assert!(cx.bounds("background-stop-all").is_none());
    }

    #[test]
    fn an_unanswered_background_stop_is_counted_from_when_it_was_seen() {
        let cx = &mut crate::test_frames::TestPage::new();
        let mut stopping = task("98412", Some("call_1"), "npm run dev");
        stopping.stopping_since = Some(1);
        let (_thread, _chat, cx) = backgrounded(cx, vec![stopping], 1_400.);
        assert!(
            cx.bounds("background-force-terminate").is_none(),
            "a stop just seen is not offered"
        );
        cx.advance(crate::composer::UNANSWERED);
        draw_settled(cx);
        assert!(
            cx.bounds("background-force-terminate").is_some(),
            "offered after the wait"
        );
    }

    #[test]
    fn stop_all_stands_for_a_single_piece_and_asks() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (thread, _chat, cx) = backgrounded(
            cx,
            vec![task("98412", Some("call_1"), "npm run dev")],
            1_400.,
        );
        click(cx, "background-stop-all");
        assert!(cx.update(|window, cx| crate::overlay::dialog_open(window, cx)));
        assert!(stops(&thread).is_empty(), "nothing stops before the answer");
    }

    #[test]
    fn a_running_call_moves_to_the_background_where_the_harness_can() {
        let cx = &mut crate::test_frames::TestPage::new();
        let events = vec![
            ev::turn_started("t1"),
            user_event("u1", "Build it."),
            ev::started(item::cmd(
                "call_2",
                "cargo build --release",
                ItemStatus::InProgress,
            )),
        ];
        let mut thread = ScriptedThread::new(cx, events, 0, true);
        thread.status.background_control = agent::ProviderKind::ClaudeCode.caps().background;
        thread.set_running(true);
        let (_view, cx) = thread.open(cx);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        thread.deliver(cx);
        draw_settled(cx);
        thread.clear_outgoing();
        click(cx, "move-to-background-call_2");
        let moved: Vec<_> = thread
            .commands()
            .into_iter()
            .filter_map(|cmd| match cmd {
                Command::MoveToBackground { item_id, .. } => Some(item_id),
                _ => None,
            })
            .collect();
        assert_eq!(moved, ["call_2"]);

        thread.status.background_control = agent::ProviderKind::Codex.caps().background;
        thread.set_running(true);
        thread.deliver(cx);
        draw_settled(cx);
        assert!(cx.bounds("move-to-background-call_2").is_none());
    }

    #[test]
    fn a_scheduled_wake_is_listed_with_nothing_running() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (mut thread, chat, cx) = backgrounded(cx, Vec::new(), 1_400.);
        thread.status.background_control = agent::ProviderKind::ClaudeCode.caps().background;
        thread.status.scheduled_wakes = vec![ScheduledWake {
            id: "w1".into(),
            schedule: "*/5 * * * *".into(),
            prompt: "Check the build.\nReport what changed.\nRerun what failed.".into(),
            recurring: true,
            next_at: None,
            ends_with_process: false,
        }];
        thread.host.seed_status(thread.status.clone());
        draw_settled(cx);
        let height = |cx: &mut Driver, selector: &'static str| {
            cx.bounds(selector).expect(selector).size.height
        };
        let folded = height(cx, "rail-wake-w1");
        click(cx, "rail-wake-w1");
        assert!(
            height(cx, "rail-wake-w1") > folded,
            "a click shows the whole prompt"
        );

        cx.resize(fuju::Size::new(900., 900.));
        draw_settled(cx);
        click(cx, "background-pill");
        let folded = height(cx, "popover-wake-w1");
        click(cx, "popover-wake-w1");
        assert!(height(cx, "popover-wake-w1") > folded);
        assert!(
            cx.bounds("background-stop-all").is_none(),
            "a wake is nothing Tcode can stop"
        );
        let running = chat.read_with(cx, |chat, cx| {
            chat.background(cx).map(|background| background.running())
        });
        assert_eq!(running, Some(0));
    }

    #[test]
    fn the_output_of_a_background_command_is_read_while_it_is_on_screen() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (mut thread, _chat, cx) = backgrounded(
            cx,
            vec![task("98412", Some("call_1"), "npm run dev")],
            1_400.,
        );
        thread.status.background_control = Some(agent::BackgroundControl {
            stop: BackgroundStop::Each,
            move_running: false,
            reads_output: true,
        });
        thread.host.seed_status(thread.status.clone());
        draw_settled(cx);
        let reads = |thread: &ScriptedThread| -> Vec<u64> {
            let commands = thread.host.commands().into_iter();
            commands
                .filter(|(_, command)| matches!(command, Command::ReadBackgroundOutput { .. }))
                .map(|(id, _)| id)
                .collect()
        };
        let wait = |cx: &mut Driver| {
            cx.advance(Duration::from_secs(3));
            draw_settled(cx);
        };
        wait(cx);
        assert!(reads(&thread).is_empty(), "nothing is read for a shut row");

        click(cx, "rail-command-call_1");
        click(cx, "activity-row-call_1");
        let first = reads(&thread);
        assert_eq!(first.len(), 1);
        thread.host.ack(
            first[0],
            Ok(tcode_protocol::CommandResponse::BackgroundOutput(
                agent::BackgroundOutput {
                    text: "ready on port 3000".into(),
                    truncated: false,
                },
            )),
        );
        draw_settled(cx);
        assert!(cx.bounds("live-output-call_1").is_some());

        wait(cx);
        let second = reads(&thread);
        assert_eq!(second.len(), 1);
        thread.host.ack(
            second[0],
            Err(tcode_protocol::ProtocolError::new("gone", "no such task")),
        );
        draw_settled(cx);
        assert!(
            cx.bounds("live-output-call_1").is_some(),
            "a failed read keeps the last text"
        );

        click(cx, "activity-row-call_1");
        reads(&thread);
        wait(cx);
        assert!(reads(&thread).is_empty(), "nothing is read once it is shut");
        click(cx, "activity-row-call_1");
        assert_eq!(reads(&thread).len(), 1);

        thread.status.background_tasks[0].ended = true;
        thread.host.seed_status(thread.status.clone());
        draw_settled(cx);
        reads(&thread);
        wait(cx);
        assert!(reads(&thread).is_empty(), "an ended command is not read");
    }

    #[test]
    fn a_run_from_earlier_history_is_listed_once_and_leads_to_its_card() {
        let cx = &mut crate::test_frames::TestPage::new();
        let (mut live, lead, (_commands, provider)) = live_turn(cx);
        let store = live.store.clone();
        let launch = [
            ev::turn_started("sweep"),
            ev::started(item::workflow_run("run", &["Dust"], ItemStatus::InProgress)),
            AgentEvent::ItemBackgrounded {
                item_id: "run".into(),
                parent_item_id: None,
            },
            ev::started(item::run_agent(
                "run",
                1,
                "top shelf",
                ItemStatus::InProgress,
                agent::RunPlace::default(),
            )),
            ev::turn_done("sweep"),
        ];
        let latest = [
            ev::turn_started("build"),
            ev::started(item::cmd("call", "cargo build", ItemStatus::InProgress)),
        ];
        for event in launch.into_iter().chain(qa_turns(120, 1)).chain(latest) {
            provider.try_send(event).unwrap();
        }
        live.wait_until(cx, "the latest command", |cx| {
            store.read_with(cx, |store, _| {
                matches!(
                    store.latest_activity(&lead),
                    Some(tcode_core::session::LatestActivity::Command { .. })
                )
            })
        });

        let mut late = crate::test_client::attach_mux(&live.mux());
        let store = late.workspace(cx);
        show_thread(&store, &mut late, &lead, cx);
        let (_chat, cx) = open_shown(&store, &lead, fuju::Size::new((1_400.), 900.), cx);
        late.settle_until(cx, "the rail's command", |cx| {
            cx.bounds("rail-command-call").is_some()
        });
        assert!(cx.bounds("rail-run-run").is_some());
        assert!(cx.bounds("rail-agent-run:1").is_some());
        assert!(cx.bounds("rail-command-run").is_none());

        for event in [
            ev::updated(item::workflow_run(
                "run",
                &["Dust", "Polish"],
                ItemStatus::InProgress,
            )),
            ev::started(item::run_agent(
                "run",
                2,
                "low shelf",
                ItemStatus::InProgress,
                agent::RunPlace::default(),
            )),
        ] {
            provider.try_send(event).unwrap();
        }
        late.settle_until(cx, "the run's next agent", |cx| {
            cx.bounds("rail-agent-run:2").is_some()
        });
        let holds_the_run = store.read_with(cx, |store, cx| {
            store.with_entries_for(
                Some(&lead),
                |timeline| timeline.entries.iter().any(|entry| entry.id == "run"),
                cx,
            )
        });
        assert_eq!(holds_the_run, Some(false));

        cx.resize(fuju::Size::new(900., 900.));
        draw_settled(cx);
        click(cx, "background-pill");
        click(cx, "background-row-run");
        late.settle_until(cx, "the run's card", |cx| {
            cx.bounds("run-card-run").is_some()
        });
    }
}
