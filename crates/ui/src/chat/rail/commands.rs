use crate::ui_prelude::*;
use std::cell::RefCell;
use std::rc::Rc;

use agent::{BackgroundKind, ItemContent, ItemStatus, ScheduledWake};
use gpui::Role;
use tcode_core::session::{EntryContent, Timeline};
use tcode_protocol::{BackgroundTaskStatus, WorkflowRunStatus};

use super::RailView;
use super::stack::{Fit, Fitted};
use crate::chat::background::{Background, Place, Standing};
use crate::chat::model::{one_line, one_line_with_break_markers};
use crate::chat::tools::shell;
use crate::material::CARD_INSET;
use crate::widgets::spinner::Spinner;
use crate::widgets::tooltip::TooltipTrigger as _;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Mark {
    Running,
    Passed(Option<i32>),
    Failed(Option<i32>),
    Interrupted,
    Declined,
    Background,
}

impl Mark {
    fn of(status: ItemStatus, exit_code: Option<i32>) -> Self {
        match status {
            ItemStatus::InProgress => Self::Running,
            ItemStatus::Completed => Self::Passed(exit_code.filter(|code| *code != 0)),
            ItemStatus::Failed => Self::Failed(exit_code),
            ItemStatus::Interrupted => Self::Interrupted,
            ItemStatus::Declined => Self::Declined,
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
struct Line {
    key: String,
    call: Option<(usize, String)>,
    command: String,
    mono: bool,
    mark: Mark,
    started_ms: Option<u64>,
    background: Option<BackgroundTaskStatus>,
}

#[derive(Clone, Debug, PartialEq)]
enum Listed {
    Ran(Line),
    Wake(ScheduledWake),
}

impl Listed {
    fn key(&self) -> SharedString {
        match self {
            Self::Ran(line) => line.key.clone().into(),
            Self::Wake(wake) => ss!("rail-wake-{}", wake.id),
        }
    }
}

#[derive(Default)]
pub(in crate::chat) struct Commands {
    lines: Rc<[Listed]>,
    wakes: usize,
    total: usize,
    running: usize,
    failed: usize,
    background: usize,
}

impl Commands {
    pub(in crate::chat) fn sync(
        &mut self,
        timeline: &Timeline,
        tasks: &[BackgroundTaskStatus],
        wakes: &[ScheduledWake],
        runs: &[WorkflowRunStatus],
    ) {
        let mut background = Vec::new();
        for row in tasks.iter().rev() {
            let task = &row.task;
            if row.terminal.is_some()
                || task.kind == BackgroundKind::Agent
                || runs
                    .iter()
                    .any(|run| task.item_id.as_ref() == Some(&run.item_id))
            {
                continue;
            }
            let entry = task
                .item_id
                .as_deref()
                .and_then(|item| timeline.entries.iter().find(|entry| entry.id == item));
            if entry.is_some_and(|entry| {
                matches!(
                    entry.content,
                    EntryContent::Item(ItemContent::Subagent { .. })
                )
            }) {
                continue;
            }
            let ran = entry.and_then(|entry| shell::ran(entry));
            background.push(Line {
                key: task.item_id.clone().unwrap_or_else(|| task.id.clone()),
                call: entry.map(|entry| (entry.turn, entry.id.clone())),
                mono: ran.is_some() || task.kind == BackgroundKind::Command,
                command: match ran {
                    Some(ran) => one_line_with_break_markers(&ran.command).0,
                    None => one_line(&task.name),
                },
                mark: Mark::Background,
                started_ms: Some(task.started_at),
                background: Some(row.clone()),
            });
        }
        let mut running = Vec::new();
        let mut settled = Vec::new();
        let start = timeline
            .turns
            .len()
            .checked_sub(1)
            .map_or(timeline.entries.len(), |latest| {
                timeline
                    .entries
                    .partition_point(|entry| entry.turn < latest)
            });
        let turn_ended = timeline
            .turns
            .last()
            .is_some_and(|turn| turn.status.is_some());
        for entry in &timeline.entries[start..] {
            let Some(ran) = shell::ran(entry) else {
                continue;
            };
            if background.iter().any(|line| line.key == entry.id) {
                continue;
            }
            let line = Line {
                key: entry.id.clone(),
                call: Some((entry.turn, entry.id.clone())),
                command: one_line_with_break_markers(&ran.command).0,
                mono: true,
                mark: match Mark::of(ran.status, ran.exit_code) {
                    Mark::Running if turn_ended => Mark::Interrupted,
                    mark => mark,
                },
                started_ms: entry.ts,
                background: None,
            };
            if line.mark == Mark::Running {
                running.push(line);
            } else {
                settled.push(line);
            }
        }
        self.total = running.len() + settled.len();
        self.running = running.len();
        self.failed = settled
            .iter()
            .filter(|line| matches!(line.mark, Mark::Failed(_)))
            .count();
        self.background = background
            .iter()
            .filter(|line| line.background.as_ref().is_some_and(|row| !row.ended))
            .count();
        self.wakes = wakes.len();
        self.lines = background
            .into_iter()
            .map(Listed::Ran)
            .chain(wakes.iter().cloned().map(Listed::Wake))
            .chain(running.into_iter().rev().map(Listed::Ran))
            .chain(settled.into_iter().rev().map(Listed::Ran))
            .collect();
    }
}

pub(super) fn present(rail: &RailView, _cx: &App) -> bool {
    !rail.commands.lines.is_empty()
}

pub(super) fn only_wakes(rail: &RailView) -> bool {
    let commands = &rail.commands;
    commands.wakes > 0 && commands.lines.len() == commands.wakes
}

pub(super) fn title(rail: &RailView) -> Option<SharedString> {
    only_wakes(rail).then(|| tr_s!("background.scheduled_title").into())
}

pub(super) fn summary(rail: &RailView, _cx: &App) -> Option<SharedString> {
    let commands = &rail.commands;
    let mut parts = Vec::new();
    match (commands.running, commands.total) {
        (0, 0) => {}
        (0, 1) => parts.push(tr_s!("rail.commands_one")),
        (0, total) => parts.push(tr_s!("rail.commands", count = total)),
        (running, _) => parts.push(tr_s!("rail.commands_running", count = running)),
    }
    if commands.background > 0 {
        parts.push(tr_s!(
            "rail.commands_background",
            count = commands.background
        ));
    }
    if commands.failed > 0 {
        parts.push(tr_s!("rail.commands_failed", count = commands.failed));
    }
    parts.extend(crate::chat::background::scheduled(commands.wakes));
    (!parts.is_empty()).then(|| parts.join(" · ").into())
}

fn listed(rail: &RailView) -> Rc<[Listed]> {
    rail.motion
        .keep_last(
            "rail-commands-lines",
            (!rail.commands.lines.is_empty()).then(|| rail.commands.lines.clone()),
        )
        .unwrap_or_default()
}

fn fitted(rail: &RailView) -> Rc<RefCell<Fitted>> {
    rail.motion.keep("rail-commands-fitted")
}

pub(super) fn fit(rail: &RailView, cx: &App) -> Fit {
    let rows: Vec<SharedString> = listed(rail).iter().map(Listed::key).collect();
    let fitted = fitted(rail);
    fitted.borrow_mut().rows.retain(|key, _| rows.contains(key));
    Fit {
        rows,
        edge: f32::from(cx.theme().tokens.spacing.sm),
        fitted,
    }
}

pub(super) fn body(
    rail: &RailView,
    window: &mut Window,
    cx: &mut Context<RailView>,
) -> Option<AnyElement> {
    let lines = listed(rail);
    if lines.is_empty() {
        return None;
    }
    let fitted = fitted(rail);
    let shown = fitted
        .borrow()
        .shown
        .unwrap_or(lines.len())
        .min(lines.len());
    let more = lines.len() - shown;
    let place = rail.background_place(cx);
    let background = rail.background(cx).zip(place.clone());
    let highlight = rail.background_highlight.clone();
    let store = rail.workspace_store.clone();
    let rows = lines[..shown].iter().map(|line| (line.key(), line.clone()));
    let rows = crate::motion::keyed(
        "rail-commands",
        rows,
        window,
        cx,
        |key, line, window, cx| {
            let (fitted, noted) = (fitted.clone(), key.clone());
            let row = match line {
                Listed::Ran(line) => row(
                    key,
                    line,
                    &store,
                    background
                        .as_ref()
                        .map(|(background, place)| (background, place)),
                    highlight.as_deref() == Some(line.key.as_str()),
                    window,
                    cx,
                ),
                Listed::Wake(wake) => match &place {
                    Some(place) => crate::chat::background::wake_row(key, wake, place, window, cx),
                    None => crate::empty(),
                },
            };
            div()
                .w_full()
                .on_children_prepainted(move |bounds, _, _| {
                    if let Some(row) = bounds.first() {
                        fitted
                            .borrow_mut()
                            .rows
                            .insert(noted.clone(), f32::from(row.size.height));
                    }
                })
                .child(row)
                .into_any_element()
        },
    )
    .render(v_flex().full_min());
    let more = crate::motion::shown("rail-commands-more", (more > 0).then_some(more), window, cx)
        .map(|shown| {
            let count = shown.value;
            let fitted = fitted.clone();
            shown.fold(
                div()
                    .w_full()
                    .on_children_prepainted(move |bounds, _, _| {
                        if let Some(more) = bounds.first() {
                            fitted.borrow_mut().more = Some(f32::from(more.size.height));
                        }
                    })
                    .child(
                        div()
                            .dbg("rail-commands-more")
                            .w_full()
                            .px_1()
                            .pt_1()
                            .text_secondary(false, cx)
                            .child(fade_text(tr!("rail.commands_more", count = count))),
                    ),
            )
        });
    Some(
        kids!(
            v_flex()
                .full_min()
                .px(px(CARD_INSET))
                .pb(cx.theme().tokens.spacing.sm),
            rows,
            ..more
        )
        .into_any_element(),
    )
}

fn row(
    key: &SharedString,
    line: &Line,
    store: &gpui::Entity<crate::store::WorkspaceStore>,
    background: Option<(&Background, &Place)>,
    highlighted: bool,
    window: &mut Window,
    cx: &mut Context<RailView>,
) -> AnyElement {
    let theme = cx.theme();
    let (muted, danger, warning) = (
        theme.muted_foreground,
        theme.danger_foreground,
        theme.warning_foreground,
    );
    let standing = line.background.as_ref().map(|row| {
        let waited = background.and_then(|(background, _)| background.waited(row, cx));
        Standing::of(row, waited)
    });
    let ended = standing == Some(Standing::Ended);
    let mark = mark(key, line.mark, ended, window, cx);
    let trailing = match line.mark {
        Mark::Background => {
            line.background
                .as_ref()
                .zip(background)
                .map(|(row, (background, place))| {
                    crate::chat::background::controls(
                        background,
                        row,
                        place,
                        &format!("rail-command-bg-{key}"),
                        true,
                        window,
                        cx,
                    )
                })
        }
        Mark::Running => line.started_ms.map(|since| {
            crate::widgets::clock::Clock::since(
                ss!("rail-command-elapsed-{key}"),
                store.read(cx).host_moment_here(since),
                |elapsed| crate::chat::model::format_elapsed_seconds(elapsed).into(),
            )
            .into_any_element()
        }),
        Mark::Failed(Some(code)) => Some(
            div()
                .text_color(danger)
                .child(fade_text(tr!("tools.exit_code", code = code)))
                .into_any_element(),
        ),
        Mark::Passed(Some(code)) => Some(
            div()
                .text_color(muted)
                .child(fade_text(tr!("tools.exit_code", code = code)))
                .into_any_element(),
        ),
        Mark::Interrupted => Some(
            div()
                .text_color(warning)
                .child(fade_text(tr!("tools.status.interrupted")))
                .into_any_element(),
        ),
        Mark::Declined => Some(
            div()
                .text_color(muted)
                .child(fade_text(tr!("tools.status.declined")))
                .into_any_element(),
        ),
        Mark::Passed(None) | Mark::Failed(None) => None,
    };
    let radius = crate::material::radius_card(cx);
    let wash =
        crate::chat::background::wash(&format!("rail-command-{key}"), highlighted, window, cx);
    let label = if line.mark == Mark::Background {
        format!("{} · {}", line.command, tr!("tools.status.background"))
    } else {
        line.command.clone()
    };
    let call = line.call.clone();
    let selector = key.clone();
    kids!(
        crate::material::accessible_clickable(
            h_flex(),
            ss!("rail-command-{key}"),
            Role::Button,
            label,
            cx,
        )
        .dbg(format!("rail-command-{selector}"))
        .relative()
        .full_min()
        .px_1()
        .py_1()
        .gap_2()
        .items_center()
        .rounded(radius)
        .when_some(wash, |row, wash| row.bg(wash))
        .when(ended, |row| row.opacity(0.6)),
        crate::material::row_hover(radius, cx),
        div()
            .grow_clip()
            .map(|command| {
                if line.mono {
                    command.text_meta_mono(false, cx)
                } else {
                    command.text_body(false, cx)
                }
            })
            .when(ended, |command| command.text_color(muted))
            .child(fade_text(line.command.clone())),
        kids!(
            h_flex()
                .flex_none()
                .gap_1()
                .items_center()
                .whitespace_nowrap()
                .text_secondary(false, cx),
            ..trailing,
            mark
        )
    )
    .map(|row| match call {
        Some((_turn, entry_id)) => {
            row.cursor_pointer()
                .on_click(cx.listener(move |rail, _, _, cx| {
                    rail.timeline
                        .update(cx, |timeline, cx| timeline.locate(&entry_id, cx));
                }))
        }
        None => row,
    })
    .into_any_element()
}

#[derive(Clone, Copy, PartialEq)]
enum Glyph {
    Spinner,
    Breathing,
    Settled,
}

fn mark(
    key: &SharedString,
    mark: Mark,
    ended: bool,
    window: &mut Window,
    cx: &mut App,
) -> AnyElement {
    let id = ss!("rail-command-mark-{key}");
    let glyph = match mark {
        Mark::Running => Glyph::Spinner,
        Mark::Background if !ended => Glyph::Breathing,
        _ => Glyph::Settled,
    };
    crate::motion::cross_fade_part(id.clone(), glyph, window, cx, move |glyph, window, cx| {
        let theme = cx.theme();
        match glyph {
            Glyph::Spinner => return Spinner::new().color(theme.primary).into_any_element(),
            Glyph::Breathing => {
                return div()
                    .id(ss!("{id}-background"))
                    .flex_none()
                    .child(crate::widgets::breathing::BreathingDot::new(theme.primary))
                    .with_text_tooltip(tr!("tools.status.background"))
                    .into_any_element();
            }
            Glyph::Settled => {}
        }
        let (icon, color) = match mark {
            Mark::Running | Mark::Passed(_) => (IconName::CircleCheck, theme.success_foreground),
            Mark::Failed(_) => (IconName::CircleX, theme.danger_foreground),
            Mark::Interrupted => (IconName::CircleAlert, theme.warning_foreground),
            Mark::Declined => (IconName::Ban, theme.muted_foreground),
            Mark::Background => (IconName::CircleQuestionMark, theme.muted_foreground),
        };
        crate::motion::status_icon(ss!("{id}-icon"), icon, color, window, cx)
    })
}

#[cfg(test)]
mod tests {
    use agent::{AgentEvent, ThreadItem};

    use super::*;

    #[test]
    fn a_command_stands_as_its_harness_reported_it() {
        let command = |id: &str, exit_code, status| {
            AgentEvent::ItemCompleted(ThreadItem {
                id: id.into(),
                parent_item_id: None,
                content: ItemContent::CommandExecution {
                    command: "grep -q missing notes.txt".into(),
                    input: Vec::new(),
                    output: String::new(),
                    exit_code,
                    status,
                },
            })
        };
        let timeline = Timeline::fold_events([
            AgentEvent::TurnStarted {
                turn_id: "turn".into(),
            },
            command("done", Some(1), ItemStatus::Completed),
            command("failed", Some(2), ItemStatus::Failed),
            command("cut off", None, ItemStatus::InProgress),
            AgentEvent::TurnCompleted {
                turn_id: "turn".into(),
                status: agent::TurnStatus::Interrupted,
                usage: None,
            },
        ]);
        let mut commands = Commands::default();
        commands.sync(&timeline, &[], &[], &[]);
        let marks: Vec<_> = commands
            .lines
            .iter()
            .filter_map(|line| match line {
                Listed::Ran(line) => Some((line.key.as_str(), line.mark)),
                Listed::Wake(_) => None,
            })
            .collect();
        assert!(
            marks.contains(&("done", Mark::Passed(Some(1)))),
            "{marks:?}"
        );
        assert!(
            marks.contains(&("failed", Mark::Failed(Some(2)))),
            "{marks:?}"
        );
        assert!(marks.contains(&("cut off", Mark::Interrupted)), "{marks:?}");
        assert_eq!((commands.failed, commands.running), (1, 0));
    }

    #[test]
    fn an_agent_in_the_background_is_not_a_command() {
        let task = |id: &str, kind, item_id: Option<&str>| BackgroundTaskStatus {
            task: agent::BackgroundTask {
                id: id.into(),
                name: id.into(),
                kind,
                item_id: item_id.map(str::to_owned),
                started_at: 1,
                started_reported: false,
            },
            listed: true,
            stopping_since: None,
            ended: false,
            terminal: None,
            label: None,
        };
        let mut commands = Commands::default();
        commands.sync(
            &Timeline::default(),
            &[
                task("a-unnamed", BackgroundKind::Agent, None),
                task("a-nested", BackgroundKind::Agent, Some("toolu_nested")),
                task("b-dev", BackgroundKind::Command, None),
            ],
            &[],
            &[],
        );
        let keys: Vec<_> = commands.lines.iter().map(|line| line.key()).collect();
        assert_eq!(keys, ["b-dev"]);
        assert_eq!(commands.background, 1);
    }
}
