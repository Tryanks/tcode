use crate::ui_prelude::*;
use agent::ItemStatus;
use gpui::{Role, relative};
use std::path::Path;
use tcode_core::session::TimelineEntry;

use super::super::{AutoActivityRecency, TimelineView};
use crate::agents_panel::{activity_label, status_mark};
use crate::chat::components::changed_files::quiet_control;
use crate::chat::{ChatView, tools};
use crate::material::{self, StatusTone, event_card};
use crate::motion::{Clock, ListHover, expand::Origins, owned::Owned};
use crate::scroll::VirtualList;
use crate::store::{SubThreadState, WorkspaceStore};
use crate::widgets::menu::{ContextMenuExt as _, CopyText};
use crate::workflow_run::{Mirrors, Run, RunAgent, RunPhase, elapsed, workflow};

const SHOWN_WHOLE: usize = 8;
const MARK: f32 = 13.;

impl TimelineView {
    fn workflow_run(&self, entry: &TimelineEntry, cx: &App) -> Option<Run> {
        let (_, status) = workflow(entry)?;
        let background = self.runs_in_background(entry, status, cx);
        let store = self.workspace_store.read(cx);
        let mirrors = Mirrors::of(store, self.session_id.as_deref()?);
        Run::of_entry(entry, background, &mirrors)
    }

    pub(super) fn compose_workflow_run(
        &mut self,
        entry: &TimelineEntry,
        cwd: &Path,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(run) = self.workflow_run(entry, cx) else {
            return crate::empty();
        };
        let id = &entry.id;
        let compact = self.window_state.read(cx).compact;
        let label = format!("{}, {}", run.title, run.state.label());
        let ran = elapsed(
            ss!("run-elapsed-{id}"),
            run.since(),
            run.ran(),
            &self.workspace_store,
            cx,
        );
        let state = self.motion.cross_fade_part(
            format!("run-state-{id}"),
            run.state,
            window,
            cx,
            |state, _, cx| state.chip(cx),
        );
        let state = div().flex_none().child(state).into_any_element();
        let (beside, under) = if compact {
            (None, Some(state))
        } else {
            (Some(state), None)
        };
        let facts = under
            .into_iter()
            .chain(
                run.name
                    .clone()
                    .map(|name| div().min_w_0().child(fade_text(name)).into_any_element()),
            )
            .chain(ran)
            .collect();
        let header = kids!(
            event_card::header(false, cx),
            event_card::icon_tile(IconName::Network, cx),
            event_card::header_text(run.title.clone(), None, cx)
                .children(event_card::meta_line(facts, cx)),
            ..beside
        );
        let opens_itself = run.agents().count() <= SHOWN_WHOLE;
        let live = run.live;
        let mut phases = Vec::new();
        for phase in run.phases {
            phases.push(self.run_phase(entry, phase, opens_itself, compact, window, cx));
        }
        let phases = (!phases.is_empty()).then(|| {
            event_card::section(cx)
                .gap(px(2.))
                .py(px(if compact { 2. } else { 6. }))
                .children(phases)
        });
        let (summary, failed) = workflow(entry)
            .map(|(workflow, status)| (workflow.summary.clone(), status == ItemStatus::Failed))
            .unwrap_or_default();
        let failure = summary
            .clone()
            .filter(|summary| failed && !summary.trim().is_empty())
            .map(|summary| {
                event_card::section(cx).child(
                    div()
                        .full_min()
                        .whitespace_normal()
                        .text_color(cx.theme().danger_foreground)
                        .dbg(format!("run-failure-{id}"))
                        .child(summary),
                )
            });
        let launch = self.run_launch(entry, live, cwd, cx);
        let card = kids!(
            event_card::event_card(cx)
                .id_dbg(ss!("run-card-{id}"))
                .role(Role::Group)
                .aria_label(label),
            header,
            ..failure,
            ..phases,
            launch
        );
        let mut copy = Vec::new();
        if let Some((workflow, _)) = workflow(entry) {
            tools::copy(&mut copy, "tools.copy_task", &workflow.description);
        }
        tools::copy(
            &mut copy,
            "tools.copy_summary",
            &summary.unwrap_or_default(),
        );
        tools::copy(
            &mut copy,
            "tools.copy_code",
            tools::workflow::script(entry).unwrap_or_default(),
        );
        let card = h_flex()
            .id(ss!("run-card-menu-{id}"))
            .w_full()
            .child(card)
            .context_menu(move |menu, _, _| {
                copy.iter()
                    .cloned()
                    .fold(menu, |menu, (label, text)| menu.menu(label, CopyText(text)))
            })
            .into_any_element();
        self.ringed_when_located(id, px(event_card::RADIUS), card, window, cx)
    }

    fn run_launch(
        &mut self,
        entry: &TimelineEntry,
        live: bool,
        cwd: &Path,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("run-launch-{}", entry.id);
        let link = live.then(|| self.background_link(&entry.id, cx));
        let mut ctx = tools::ToolCtx {
            chat: self,
            cx,
            cwd,
            images_inline: false,
        };
        let open = ctx.is_open(&key);
        let on_click = ctx.toggle(entry, key.clone());
        let body = open
            .then(|| tools::workflow::launch(entry, &mut ctx))
            .flatten();
        let label = if open {
            tr!("workflow.hide_launch")
        } else {
            tr!("workflow.show_launch")
        };
        let bar = kids!(
            h_flex().full_min().gap_2().items_center().justify_between(),
            div().min_w_0().dbg(key.clone()).child(quiet_control(
                ss!("{key}"),
                label.into(),
                on_click,
                cx
            )),
            ..link
        );
        event_card::section(cx)
            .py(px(6.))
            .child(bar)
            .children(body)
            .into_any_element()
    }

    fn run_phase(
        &mut self,
        entry: &TimelineEntry,
        phase: RunPhase,
        opens_itself: bool,
        compact: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let key = format!("run-phase-{}-{}", entry.id, phase.key);
        let rows = Rows {
            store: self.workspace_store.clone(),
            host: self.agent_host(cx),
            motion: self.motion.clone(),
            hover: self.hover.clone(),
            origins: self.side_origins.clone(),
            indented: phase.title.is_some(),
            compact,
        };
        let Some(head) = phase.head(&entry.id) else {
            return rows.list(ss!("{key}-rows"), phase.agents, window, cx);
        };
        let turn = entry.turn;
        let started = !phase.agents.is_empty();
        let expanded = started
            && self.auto_activity_expanded(
                (turn, &entry.id),
                &key,
                opens_itself || phase.active(),
                AutoActivityRecency::Latest,
                cx,
            );
        let state = phase.state();
        let line = kids!(
            h_flex()
                .full_min()
                .relative()
                .min_h(px(material::bar_height(material::Bar::Section, compact)))
                .px_1()
                .gap_2()
                .items_center(),
            if started => self
                .hover
                .layer(key.clone(), cx.theme().accent, material::radius_chip(cx)),
            div().flex_none().size(px(MARK)).child_if(started, || {
                crate::widgets::Chevron::owned_icon(
                    &self.motion,
                    ss!("{key}-chevron"),
                    expanded,
                    window,
                    cx,
                )
                .size(px(MARK))
                .muted_fg(cx)
            }),
            mark(&self.motion, &key, state, window, cx),
            div()
                .grow_min()
                .overflow_hidden()
                .text_body(compact, cx)
                .when(started, |title| title.fg(cx))
                .when(!started, |title| title.muted_fg(cx))
                .child(fade_text(head.title.clone())),
            head.counts(cx).text_secondary(compact, cx)
        );
        if !started {
            return line.dbg(key).into_any_element();
        }
        let label = match state {
            Some(state) => format!("{}, {}", head.title, state.label()),
            None => head.title,
        };
        let entry_id = entry.id.clone();
        let toggle = cx.listener(
            clone_move!(key => move |this: &mut Self, _: &gpui::ClickEvent, _, cx| {
                this.toggle_activity_expanded((turn, &entry_id), &key, expanded, cx);
            }),
        );
        let line = material::accessible_clickable(line, ss!("{key}"), Role::Button, label, cx)
            .aria_expanded(expanded)
            .dbg(key.clone())
            .rounded(material::radius_chip(cx))
            .cursor_pointer()
            .on_click(toggle);
        let agents = self.motion.fold_if(
            format!("{key}-fold"),
            expanded,
            window,
            cx,
            move |window, cx| rows.list(ss!("{key}-rows"), phase.agents, window, cx),
        );
        kids!(v_flex().full_min(), line, ..agents).into_any_element()
    }
}

struct Rows {
    store: Entity<WorkspaceStore>,
    host: Option<Entity<ChatView>>,
    motion: Owned,
    hover: ListHover,
    origins: Origins,
    indented: bool,
    compact: bool,
}

impl Rows {
    fn height(&self) -> f32 {
        if self.compact {
            material::selectable_row_two_line_height(true)
        } else {
            material::bar_height(material::Bar::Section, false)
        }
    }

    fn list(
        self,
        id: SharedString,
        agents: Vec<RunAgent>,
        window: &mut Window,
        cx: &mut App,
    ) -> AnyElement {
        if agents.len() <= SHOWN_WHOLE {
            return v_flex()
                .full_min()
                .children(agents.iter().map(|agent| self.row(agent, window, cx)))
                .into_any_element();
        }
        let height = self.height() * (SHOWN_WHOLE as f32 + 0.5);
        VirtualList::uniform(id, agents.len(), move |range, window, cx| {
            range
                .map(|index| self.row(&agents[index], window, cx))
                .collect()
        })
        .scrollbar()
        .w_full()
        .h(px(height))
        .into_any_element()
    }

    fn row(&self, agent: &RunAgent, window: &mut Window, cx: &mut App) -> AnyElement {
        let key = ss!("run-agent-{}", agent.key);
        let compact = self.compact;
        let radius = material::radius_chip(cx);
        let ran = elapsed(
            ss!("{key}-elapsed"),
            agent.since(),
            agent.ran(),
            &self.store,
            cx,
        );
        let detail = detail(agent).map(|text| {
            let color = match agent.state {
                _ if agent.reused => cx.theme().muted_foreground,
                SubThreadState::Failed => cx.theme().danger_foreground,
                _ if agent.asks() => StatusTone::Warning.foreground(cx),
                _ => cx.theme().muted_foreground,
            };
            div()
                .min_w_0()
                .overflow_hidden()
                .text_secondary(false, cx)
                .text_color(color)
                .child(fade_text(crate::chat::model::one_line(&text)))
        });
        let label = div()
            .min_w_0()
            .overflow_hidden()
            .text_body(compact, cx)
            .fg(cx)
            .child(fade_text(agent.label.clone()));
        let words = if compact {
            kids!(v_flex().grow_min(), label, ..detail)
        } else {
            kids!(
                h_flex().grow_min().gap_2().items_center(),
                label.flex_none().max_w(relative(0.6)),
                ..detail.map(|detail| detail.flex_1())
            )
        };
        let line = kids!(
            h_flex()
                .full_min()
                .relative()
                .h(px(self.height()))
                .px_1()
                .when(self.indented, |line| line.pl(px(MARK + 12.)))
                .gap_2()
                .items_center(),
            if agent.open.is_some() => self.hover.layer(key.clone(), cx.theme().accent, radius),
            mark(&self.motion, &key, Some(agent.state), window, cx),
            words,
            ..ran.map(|ran| div()
                .flex_none()
                .whitespace_nowrap()
                .text_secondary(false, cx)
                .child(ran))
        );
        let Some(thread) = agent.open.clone() else {
            return line.dbg(key.to_string()).into_any_element();
        };
        let (store, host) = (self.store.clone(), self.host.clone());
        let row = material::accessible_clickable(
            line,
            key.clone(),
            Role::Button,
            format!("{}, {}", agent.label, agent.state.label()),
            cx,
        )
        .dbg(key.to_string())
        .rounded(radius)
        .cursor_pointer()
        .on_click(clone_move!(key => move |_, window, cx| {
            crate::agents_panel::open_agent(
                &store,
                thread.clone(),
                host.clone(),
                Some(key.clone()),
                window,
                cx,
            );
        }));
        self.origins.mark(key, radius, row)
    }
}

fn mark(
    motion: &Owned,
    key: &str,
    state: Option<SubThreadState>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    h_flex()
        .flex_none()
        .size(px(MARK))
        .items_center()
        .justify_center()
        .child(status_mark(Clock::Owned(motion), key, state, window, cx))
        .into_any_element()
}

fn detail(agent: &RunAgent) -> Option<String> {
    if agent.reused {
        return Some(tr_s!("workflow.reused"));
    }
    let state = || agent.state.label().to_string();
    match agent.state {
        SubThreadState::Queued => Some(state()),
        _ if agent.asks() => Some(state()),
        running if running.running() => agent.activity.as_ref().map(activity_label),
        SubThreadState::Completed => agent.said.clone(),
        _ => Some(agent.said.clone().unwrap_or_else(state)),
    }
}

#[cfg(test)]
mod tests {
    use agent::{
        AgentEvent, ItemStatus, RunPlace, ThreadItem,
        test_support::{ev, item},
    };
    use gpui::{TestAppContext, VisualTestContext, px, size};

    use crate::chat::tests::*;
    use crate::test_frames::{click, draw_settled};

    fn of_run(index: u64, status: ItemStatus, place: RunPlace) -> ThreadItem {
        item::run_agent("run", index, &format!("shelf {index}"), status, place)
    }

    fn launched(agents: impl IntoIterator<Item = ThreadItem>) -> Vec<AgentEvent> {
        let mut events = vec![
            ev::turn_started("t1"),
            user_event("u1", "Sweep the shelves."),
            ev::started(item::workflow_run(
                "run",
                &["Dust", "Polish"],
                ItemStatus::InProgress,
            )),
        ];
        events.extend(agents.into_iter().map(AgentEvent::ItemUpdated));
        events
    }

    fn drawn(cx: &mut VisualTestContext, agent: &str) -> bool {
        cx.debug_bounds(format!("run-agent-{agent}").leak())
            .is_some()
    }

    #[gpui::test]
    fn one_press_on_a_runs_agent_opens_the_thread_that_did_its_work(cx: &mut TestAppContext) {
        let (mut live, lead, (_commands, provider)) = live_turn(cx);
        let store = live.store.clone();
        let done = ItemStatus::Completed;
        let working = ItemStatus::InProgress;
        let reuses = RunPlace {
            cached_from: Some("earlier:1".into()),
            ..Default::default()
        };
        let queued = RunPlace {
            queued: true,
            ..Default::default()
        };
        for event in [
            ev::turn_started("t1"),
            ev::started(item::workflow_run("earlier", &[], working)),
            ev::started(item::run_agent(
                "earlier",
                1,
                "shelf 1",
                working,
                RunPlace::default(),
            )),
            ev::completed(item::run_agent(
                "earlier",
                1,
                "shelf 1",
                done,
                RunPlace::default(),
            )),
            ev::completed(item::workflow_run("earlier", &[], done)),
            ev::started(item::workflow_run("run", &[], working)),
            ev::started(of_run(1, done, reuses)),
            ev::started(of_run(2, working, RunPlace::default())),
            ev::started(of_run(3, working, queued)),
        ] {
            provider.try_send(event).unwrap();
        }
        let (chat, cx) = open_shown(&live.store, &lead, size(px(1_600.), px(900.)), cx);
        let thread_of = |item: &str, cx: &mut VisualTestContext| {
            store.read_with(cx, |store, _| {
                let mut threads = store.sidebar_sessions().iter();
                threads
                    .find(|meta| meta.native_subagent.as_deref() == Some(item))
                    .map(|meta| meta.id.clone())
            })
        };
        live.driver.settle_until(cx, "the queued agent", |cx| {
            drawn(cx, "run:3") && thread_of("run:2", cx).is_some()
        });
        for (pressed, worker) in [
            ("run-agent-run:2", "run:2"),
            ("run-agent-run:1", "earlier:1"),
            ("run-agent-run:3", "earlier:1"),
        ] {
            click(cx, pressed);
            let shown = thread_of(worker, cx);
            assert!(shown.is_some(), "{worker} has a thread");
            chat.read_with(cx, |chat, _| {
                assert_eq!(chat.side_session_id(), shown.as_deref(), "{pressed}");
            });
        }

        provider
            .try_send(ev::updated(of_run(3, working, RunPlace::default())))
            .unwrap();
        live.driver.settle_until(cx, "the started agent", |cx| {
            thread_of("run:3", cx).is_some()
        });
        click(cx, "run-agent-run:3");
        let started = thread_of("run:3", cx);
        chat.read_with(cx, |chat, _| {
            assert_eq!(chat.side_session_id(), started.as_deref());
        });
    }

    #[gpui::test]
    fn a_large_run_opens_the_phases_at_work_until_the_reader_chooses(cx: &mut TestAppContext) {
        let in_phase = |phase| RunPlace {
            phase: Some(phase),
            ..Default::default()
        };
        let dusted = (1..=8).map(|index| of_run(index, ItemStatus::Completed, in_phase(1)));
        let polishing = of_run(9, ItemStatus::InProgress, in_phase(2));
        let mut thread = ScriptedThread::new(cx, launched(dusted.chain([polishing])), 0, true);
        let (_chat, cx) = thread.open(cx);
        cx.update(|_, cx| cx.set_reduce_motion(true));
        thread.deliver(cx);
        draw_settled(cx);
        assert!(!drawn(cx, "run:1") && drawn(cx, "run:9"));

        click(cx, "run-phase-run-1");
        click(cx, "run-phase-run-2");
        thread.stream(vec![ev::started(of_run(
            10,
            ItemStatus::InProgress,
            in_phase(2),
        ))]);
        thread.deliver(cx);
        draw_settled(cx);
        assert!(drawn(cx, "run:1"), "opened by the reader");
        assert!(
            !drawn(cx, "run:9") && !drawn(cx, "run:10"),
            "folded by the reader, whatever starts in it"
        );
    }

    #[gpui::test]
    fn an_agent_that_asks_comes_before_those_that_do_not(cx: &mut TestAppContext) {
        let (mut live, lead, (_commands, provider)) = live_turn(cx);
        let queued = RunPlace {
            queued: true,
            ..Default::default()
        };
        let AgentEvent::ApprovalRequested(mut request) = ev::approval("copy", "cp a b", &[]) else {
            unreachable!()
        };
        request.parent_item_id = Some("run:4".into());
        for event in [
            ev::turn_started("t1"),
            ev::started(item::workflow_run("run", &[], ItemStatus::InProgress)),
            ev::started(of_run(1, ItemStatus::Completed, RunPlace::default())),
            ev::started(of_run(2, ItemStatus::InProgress, queued)),
            ev::started(of_run(3, ItemStatus::InProgress, RunPlace::default())),
            ev::started(of_run(4, ItemStatus::InProgress, RunPlace::default())),
            AgentEvent::ApprovalRequested(request),
        ] {
            provider.try_send(event).unwrap();
        }
        let (_chat, cx) = open_shown(&live.store, &lead, size(px(1_024.), px(900.)), cx);
        let store = live.store.clone();
        live.driver.settle_until(cx, "the request", |cx| {
            store.read_with(cx, |store, _| !store.asking(&lead).is_empty()) && drawn(cx, "run:4")
        });
        let mut listed: Vec<_> = (1..=4)
            .map(|index| {
                let selector = format!("run-agent-run:{index}").leak();
                (cx.debug_bounds(selector).expect(selector).top(), index)
            })
            .collect();
        listed.sort_by_key(|(top, _)| *top);
        let order: Vec<_> = listed.into_iter().map(|(_, index)| index).collect();
        assert_eq!(order, [4, 3, 2, 1]);
    }
}
