use crate::motion::STEP;
use crate::ui_prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

use gpui::{Role, WeakEntity};
use gpui_base::StyledExt as _;
use tcode_core::control::RemoteChildOp;
use tcode_protocol::BackgroundTaskStatus;

use super::RailView;
use crate::agents_panel::{AgentLine, Agents, Listed, RunHead, Settle};
use crate::chat::ChatView;
use crate::chat::background::{Background, Place};
use crate::material::CARD_INSET;
use crate::scroll::{LeftRows, VirtualList, row_key};
use crate::store::SubThreadState;

fn agents(rail: &RailView, cx: &App) -> Option<Agents> {
    let lead = rail.session_id.as_deref()?;
    let store = rail.workspace_store.read(cx);
    if store.native_subagent_readonly_for(Some(lead), cx) {
        return None;
    }
    Some(Agents::of(store, lead, cx)).filter(Agents::any_listed)
}

pub(super) fn present(rail: &RailView, cx: &App) -> bool {
    agents(rail, cx).is_some()
}

pub(super) fn title(rail: &RailView, cx: &App) -> Option<SharedString> {
    agents(rail, cx)
        .filter(Agents::native_only)
        .map(|_| tr_s!("agents.native_heading").into())
}

pub(super) fn summary(rail: &RailView, cx: &App) -> Option<SharedString> {
    let agents = agents(rail, cx)?;
    if agents.native_only() {
        let count = tr_s!("agents.native_count", count = agents.count());
        let named: Vec<_> = agents.running_runs().chain([count]).collect();
        return Some(named.join(" · ").into());
    }
    Some(
        agents
            .summary()
            .unwrap_or_else(|| match agents.count() {
                1 => tr_s!("agents.pill_one"),
                count => tr_s!("agents.pill", count = count),
            })
            .into(),
    )
}

pub(super) fn body(
    rail: &RailView,
    _: &mut Window,
    cx: &mut Context<RailView>,
) -> Option<AnyElement> {
    let lines = rail
        .motion
        .keep_last(
            "rail-agents-lines",
            rail.session_id
                .as_deref()
                .zip(agents(rail, cx))
                .map(|(lead, agents)| {
                    let store = rail.workspace_store.read(cx);
                    Rc::<[Listed<AgentLine>]>::from(
                        agents
                            .with_results(store, lead, cx)
                            .grouped(&rail.run_folds),
                    )
                }),
        )
        .unwrap_or_default();
    if lines.is_empty() {
        return None;
    }
    let left = rail
        .motion
        .keep::<Rc<RefCell<Option<LeftRows<Listed<AgentLine>>>>>>("rail-agents-left");
    let keys: Rc<[u64]> = lines.iter().map(|line| row_key(key(line))).collect();
    left.borrow_mut()
        .get_or_insert_with(|| LeftRows::over(STEP))
        .update(keys.iter().copied().zip(lines.iter().cloned()), cx);
    let store = rail.workspace_store.clone();
    let lead = rail.session_id.clone();
    let host = rail.agent_host(cx);
    let origins = rail.origins.clone();
    let background = rail.background(cx).zip(rail.background_place(cx));
    let highlight = rail.background_highlight.clone();
    let reveal = highlight
        .as_ref()
        .and_then(|item| lines.iter().position(|line| key(line) == item));
    let rail = cx.weak_entity();
    let draw = move |line: &Listed<AgentLine>, window: &mut Window, cx: &mut App| {
        let background = background.as_ref().and_then(|(background, place)| {
            let task = background.task_for(key(line))?;
            Some((background, task, place))
        });
        let highlighted = highlight.as_deref() == Some(key(line));
        let indent = line.indent();
        let line = match line {
            Listed::Agent(line, _) => row(
                line,
                &store,
                lead.as_deref(),
                host.clone(),
                &origins,
                (background, highlighted),
                window,
                cx,
            ),
            Listed::Run(run, open) => run_row(
                run,
                *open,
                &rail,
                &store,
                (background, highlighted),
                window,
                cx,
            ),
            Listed::Phase(phase, open) => {
                let open = *open;
                let toggle = clone_move!(rail, key = phase.key => move |cx: &mut App| {
                    let _ = rail.update(cx, |rail, cx| {
                        rail.run_folds.set(key.clone(), !open);
                        cx.notify();
                    });
                });
                let line = h_flex().px_1().py_0p5();
                crate::agents_panel::phase_line("rail-run", line, phase, open, toggle, cx)
            }
        };
        div().w_full().pl(indent).child(line).into_any_element()
    };
    let leaving = clone_move!(draw => move |key: u64, window: &mut Window, cx: &mut App| {
        let line = left.borrow().as_ref()?.get(key)?.clone();
        Some(draw(&line, window, cx))
    });
    Some(
        VirtualList::measured("rail-agents", lines.len(), move |index, window, cx| {
            draw(&lines[index], window, cx)
        })
        .keyed_live(keys, STEP, leaving)
        .measure_all()
        .reveal(reveal)
        .scrollbar()
        .size_full()
        .px(px(CARD_INSET))
        .pb(cx.theme().tokens.spacing.sm)
        .into_any_element(),
    )
}

fn key(line: &Listed<AgentLine>) -> &str {
    match line {
        Listed::Agent(line, _) => &line.key,
        Listed::Run(run, _) => &run.key,
        Listed::Phase(phase, _) => &phase.key,
    }
}

fn run_row(
    run: &RunHead,
    open: bool,
    rail: &WeakEntity<RailView>,
    store: &Entity<crate::store::WorkspaceStore>,
    (background, highlighted): BackgroundOf<'_>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let key = &run.key;
    let radius = crate::material::radius_card(cx);
    let elapsed =
        crate::workflow_run::elapsed(ss!("rail-run-elapsed-{key}"), run.since, run.ran, store, cx);
    let title = kids!(
        h_flex()
            .full_min()
            .gap_1p5()
            .items_center()
            .text_body(false, cx),
        crate::widgets::Chevron::new(ss!("rail-run-chevron-{key}"), open)
            .text_color(cx.theme().muted_foreground),
        div()
            .flex()
            .grow_min()
            .font_medium()
            .fg(cx)
            .child(fade_flex(run.title.clone())),
        ..elapsed.map(|elapsed| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_secondary(false, cx)
                .child(elapsed)
        }),
        ..background.map(|(background, task, place)| {
            crate::chat::background::controls(
                background,
                task,
                place,
                &format!("rail-run-bg-{key}"),
                false,
                window,
                cx,
            )
        })
    );
    let state = crate::motion::cross_fade_part(
        ss!("rail-run-state-{key}"),
        run.state,
        window,
        cx,
        |state: &SubThreadState, _, cx| state.chip(cx).into_any_element(),
    );
    let progress = kids!(
        h_flex()
            .full_min()
            .gap_1p5()
            .pt_0p5()
            .items_center()
            .text_secondary(false, cx),
        div().flex_none().child(state),
        format!("{} / {}", run.done, run.total)
    );
    let wash = crate::chat::background::wash(&format!("rail-run-{key}"), highlighted, window, cx);
    kids!(
        crate::material::accessible_clickable(
            v_flex(),
            ss!("rail-run-{key}"),
            Role::Button,
            format!("{} · {}", run.title, run.state.label()),
            cx,
        )
        .aria_expanded(open)
        .dbg(format!("rail-run-{key}"))
        .relative()
        .full_min()
        .px_1()
        .py_1()
        .rounded(radius)
        .cursor_pointer()
        .when_some(wash, |row, wash| row.bg(wash)),
        crate::material::row_hover(radius, cx),
        title,
        progress
    )
    .on_click(clone_move!(rail, key => move |_, _, cx| {
        let _ = rail.update(cx, |rail, cx| {
            rail.run_folds.set(key.clone(), !open);
            cx.notify();
        });
    }))
    .into_any_element()
}

type BackgroundOf<'a> = (
    Option<(&'a Background, &'a BackgroundTaskStatus, &'a Place)>,
    bool,
);

#[allow(clippy::too_many_arguments)]
fn row(
    line: &AgentLine,
    store: &Entity<crate::store::WorkspaceStore>,
    lead: Option<&str>,
    host: Option<Entity<ChatView>>,
    origins: &crate::motion::expand::Origins,
    (background, highlighted): BackgroundOf<'_>,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let title = if line.title.trim().is_empty() {
        tr_s!("agents.untitled")
    } else {
        line.title.clone()
    };
    let radius = crate::material::radius_card(cx);
    let label = format!("{title} · {}", line.state.label());
    let elapsed = match (line.running_since, &line.elapsed) {
        (Some(since), _) => Some(
            crate::widgets::clock::Clock::since(
                ss!("rail-agent-elapsed-{}", line.key),
                store.read(cx).host_moment_here(since),
                |elapsed| crate::chat::model::format_elapsed_seconds(elapsed).into(),
            )
            .into_any_element(),
        ),
        (None, Some(elapsed)) => Some(fade_text(elapsed.clone()).into_any_element()),
        (None, None) => None,
    };
    let settle = line
        .settle
        .clone()
        .filter(|_| !store.read(cx).view_only())
        .map(|settle| settle_button(&line.key, settle, store, lead, cx));
    let title_line = kids!(
        h_flex()
            .full_min()
            .gap_2()
            .items_center()
            .text_body(false, cx),
        div()
            .flex()
            .grow_min()
            .font_medium()
            .text_color(cx.theme().foreground)
            .child(fade_flex(title)),
        ..elapsed.map(|elapsed| {
            div()
                .flex_none()
                .whitespace_nowrap()
                .text_secondary(false, cx)
                .child(elapsed)
        }),
        ..settle,
        ..background.map(|(background, task, place)| {
            crate::chat::background::controls(
                background,
                task,
                place,
                &format!("rail-agent-bg-{}", line.key),
                false,
                window,
                cx,
            )
        })
    );
    let facts: Vec<String> = [
        line.progress.clone(),
        line.model.clone(),
        line.effort.clone(),
    ]
    .into_iter()
    .flatten()
    .chain(line.branch.as_ref().map(|branch| format!("↳ {branch}")))
    .collect();
    let facts = facts.join(" · ");
    let word = crate::motion::cross_fade_part(
        ss!("rail-agent-state-{}", line.key),
        line.state,
        window,
        cx,
        |state: &SubThreadState, _, cx| state.chip(cx).into_any_element(),
    );
    let about = kids!(
        h_flex()
            .full_min()
            .gap_1p5()
            .pt_0p5()
            .items_center()
            .text_secondary(false, cx)
            .muted_fg(cx),
        div().flex_none().child(word),
        if !facts.is_empty() => fade_flex(facts)
    );
    let activity = crate::agents_panel::activity_line(
        "rail-agent",
        &line.key,
        line.activity.clone(),
        window,
        cx,
    );
    let failed = line.state == SubThreadState::Failed;
    let result = crate::motion::fold_opt(
        ss!("rail-agent-result-{}", line.key),
        line.preview.clone(),
        window,
        cx,
        |preview, _, cx| {
            div()
                .w_full()
                .pt_0p5()
                .text_secondary(false, cx)
                .line_clamp(2)
                .overflow_hidden()
                .text_color(if failed {
                    cx.theme().danger_foreground
                } else {
                    cx.theme().muted_foreground
                })
                .child(fade_text(preview.clone()))
        },
    );
    let origin = ss!("rail-agent-{}", line.key);
    let wash = crate::chat::background::wash(&origin, highlighted, window, cx);
    let opens = line.open.is_some() || line.elsewhere.is_some();
    let row = kids!(
        v_flex()
            .relative()
            .full_min()
            .px_1()
            .py_1()
            .rounded(radius)
            .when_some(wash, |row, wash| row.bg(wash)),
        if opens => crate::material::row_hover(radius, cx),
        title_line,
        about,
        ..activity,
        ..result
    );
    if !opens {
        return row.dbg(origin.to_string()).into_any_element();
    }
    let row = crate::material::accessible_clickable(row, origin.clone(), Role::Button, label, cx)
        .dbg(origin.to_string())
        .when_some(line.open.clone(), |row, id| {
            let store = store.clone();
            let origin = origin.clone();
            row.cursor_pointer().on_click(move |_, window, cx| {
                crate::agents_panel::open_agent(
                    &store,
                    id.clone(),
                    host.clone(),
                    Some(origin.clone()),
                    window,
                    cx,
                );
            })
        })
        .when_some(line.elsewhere.clone(), |row, (machine, thread)| {
            row.cursor_pointer().on_click(move |_, window, cx| {
                crate::machines::open_thread(&machine, &thread, None, window, cx);
            })
        });
    origins.mark(origin, radius, row).into_any_element()
}

fn settle_button(
    key: &str,
    settle: Settle,
    store: &Entity<crate::store::WorkspaceStore>,
    lead: Option<&str>,
    cx: &App,
) -> AnyElement {
    let store = store.clone();
    let lead = lead.map(str::to_owned);
    Button::new(ss!("rail-agent-settle-{key}"))
        .ghost_xs()
        .label(tr!("sidebar.settle"))
        .aria_label(tr!("agents.settle"))
        .text_color(cx.theme().muted_foreground)
        .on_click(move |_, _, cx| {
            cx.stop_propagation();
            store.update(cx, |store, _| match settle.clone() {
                Settle::Here(id) => store.settle_session(id),
                Settle::Elsewhere { machine, thread_id } => {
                    if let Some(lead) = lead.clone() {
                        store.control_remote_child(lead, machine, thread_id, RemoteChildOp::Settle);
                    }
                }
            });
        })
        .into_any_element()
}
