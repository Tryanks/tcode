use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use agent::{FileChange, ItemContent, ItemStatus, TurnStatus};
use tcode_core::notice::{HostNotice, host_notice};
use tcode_core::session::{EntryContent, SteeringStatus, TimelineEntry, TurnMeta, TurnTiming};

use super::components::notices::MessageTag;
use super::timeline::rows::TimelineRow;

pub(crate) type RowRenderArgs<'a> = (
    &'a TimelineRow,
    &'a TurnMeta,
    &'a Path,
    &'a [Arc<TimelineEntry>],
    &'a [Arc<TimelineEntry>],
    f32,
    (Option<&'a str>, Option<&'a str>),
);

#[derive(Debug)]
pub(crate) enum Segment<'a> {
    ActivityRun(Vec<&'a TimelineEntry>),
    Images(Vec<&'a TimelineEntry>),
    Relay(&'a TimelineEntry),
    ModelChange(&'a TimelineEntry),
    ContextCompacted(&'a TimelineEntry),
    ContextWindowChanged(&'a TimelineEntry),
    SettingsKept(&'a TimelineEntry),
    SessionMoved(&'a TimelineEntry),
    ThreadMoved(&'a TimelineEntry),
    Worktree(&'a TimelineEntry),
    ControlAction(Vec<&'a TimelineEntry>),
    Rewind(&'a TimelineEntry),
    User(&'a TimelineEntry),
    Assistant(&'a TimelineEntry),
    Plan(&'a TimelineEntry),
    PlanModeEntered(&'a TimelineEntry),
    Visualize(&'a TimelineEntry),
    PullRequest(&'a TimelineEntry),
    ThreadCard(&'a TimelineEntry),
    Error(&'a TimelineEntry),
    RequestRetry(&'a TimelineEntry),
    Warnings(Vec<&'a TimelineEntry>),
    Withheld(&'a TimelineEntry),
}

#[derive(Debug)]
pub(crate) struct SegmentedEntries<'a> {
    pub(crate) flow: Vec<Segment<'a>>,
    pub(crate) ranges: Vec<Range<usize>>,
    pub(crate) pending_steers: Vec<&'a TimelineEntry>,
}

pub(crate) fn displayed_error_text<'a>(content: &'a EntryContent, harness: &str) -> Cow<'a, str> {
    match content {
        EntryContent::Error { message, .. } => Cow::Borrowed(message),
        EntryContent::ProviderStartError { error } => {
            crate::tr!("errors.provider_start", harness = harness, error = error)
        }
        _ => unreachable!("displayed_error_text requires error timeline content"),
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum LimitResumeAction {
    Scheduled { queued_id: u64 },
    Schedule,
    None,
}

pub(crate) fn limit_resume_action(
    queued_id: Option<u64>,
    ends_thread: bool,
    queue_empty: bool,
) -> LimitResumeAction {
    match queued_id {
        Some(queued_id) => LimitResumeAction::Scheduled { queued_id },
        None if ends_thread && queue_empty => LimitResumeAction::Schedule,
        None => LimitResumeAction::None,
    }
}

pub(crate) type UserContent<'a> = (&'a str, Option<SteeringStatus>, &'a [String]);

pub(crate) fn user_content(content: &EntryContent) -> Option<UserContent<'_>> {
    match content {
        EntryContent::Item(ItemContent::UserMessage { text, attachments }) => {
            Some((text, None, attachments))
        }
        EntryContent::Steer {
            text,
            status,
            attachments,
        } => Some((text, Some(*status), attachments)),
        EntryContent::Feedback { text } => Some((text, None, &[])),
        _ => None,
    }
}

pub(crate) fn latest_message_ids(
    entries: &[Arc<TimelineEntry>],
) -> (Option<String>, Option<String>) {
    let mut last_user_id = None;
    let mut last_assistant_id = None;
    for entry in entries.iter().rev() {
        if last_user_id.is_none()
            && matches!(
                entry.content,
                EntryContent::Item(ItemContent::UserMessage { .. }) | EntryContent::Steer { .. }
            )
        {
            last_user_id = Some(entry.id.clone());
        }
        if last_assistant_id.is_none()
            && matches!(
                entry.content,
                EntryContent::Item(ItemContent::AssistantMessage { .. })
            )
        {
            last_assistant_id = Some(entry.id.clone());
        }
        if last_user_id.is_some() && last_assistant_id.is_some() {
            break;
        }
    }
    (last_user_id, last_assistant_id)
}

pub(crate) fn segment_entries<'a>(
    entries: &'a [Arc<TimelineEntry>],
    turn_running: bool,
) -> SegmentedEntries<'a> {
    let mut segments = Vec::new();
    let mut ranges = Vec::new();
    let mut activities = Vec::new();
    let mut run_start = None;
    let mut pending_steers = Vec::new();
    let flush_activities = |segments: &mut Vec<Segment<'a>>,
                            ranges: &mut Vec<Range<usize>>,
                            activities: &mut Vec<&'a TimelineEntry>,
                            run_start: &mut Option<usize>,
                            end: usize| {
        if !activities.is_empty() {
            segments.push(Segment::ActivityRun(std::mem::take(activities)));
            ranges.push(run_start.take().expect("an activity run has a start")..end);
        }
        *run_start = None;
    };

    for (index, entry) in entries.iter().enumerate() {
        let entry = entry.as_ref();
        if turn_running
            && matches!(
                entry.content,
                EntryContent::Steer {
                    status: SteeringStatus::Pending,
                    ..
                }
            )
        {
            pending_steers.push(entry);
            continue;
        }
        let mut single = |segments: &mut Vec<Segment<'a>>,
                          ranges: &mut Vec<Range<usize>>,
                          segment: Segment<'a>| {
            flush_activities(segments, ranges, &mut activities, &mut run_start, index);
            segments.push(segment);
            ranges.push(index..index + 1);
        };
        match &entry.content {
            EntryContent::Item(ItemContent::ToolCall { .. })
                if super::tools::visualize::card(entry).is_some() =>
            {
                single(&mut segments, &mut ranges, Segment::Visualize(entry));
            }
            EntryContent::Item(ItemContent::ToolCall { .. })
                if super::tools::pull_request::card(entry).is_some() =>
            {
                single(&mut segments, &mut ranges, Segment::PullRequest(entry));
            }
            EntryContent::Item(ItemContent::Subagent { .. }) => {
                single(&mut segments, &mut ranges, Segment::ThreadCard(entry));
            }
            EntryContent::Item(ItemContent::ToolCall { .. })
                if super::tools::subagent::card(entry).is_some() =>
            {
                single(&mut segments, &mut ranges, Segment::ThreadCard(entry));
            }
            EntryContent::Item(item)
                if matches!(item, ItemContent::ImageRead { .. })
                    || matches!(item, ItemContent::ToolCall { image_reads, status: ItemStatus::Completed, .. } if !image_reads.is_empty())
                        && !super::tools::run::is_computer(entry) =>
            {
                flush_activities(
                    &mut segments,
                    &mut ranges,
                    &mut activities,
                    &mut run_start,
                    index,
                );
                if let Some(Segment::Images(images)) = segments.last_mut() {
                    images.push(entry);
                    ranges.last_mut().expect("an image run has a range").end = index + 1;
                } else {
                    segments.push(Segment::Images(vec![entry]));
                    ranges.push(index..index + 1);
                }
            }
            EntryContent::Item(ItemContent::ImageRead { .. })
            | EntryContent::Item(ItemContent::CommandExecution { .. })
            | EntryContent::Item(ItemContent::ToolCall { .. })
            | EntryContent::Item(ItemContent::WebSearch { .. })
            | EntryContent::Item(ItemContent::Other { .. })
            | EntryContent::Item(ItemContent::FileChange { .. }) => {
                run_start.get_or_insert(index);
                activities.push(entry);
            }
            EntryContent::Item(ItemContent::Reasoning { .. }) => {
                if activities.last().is_some_and(|previous| {
                    matches!(
                        &previous.content,
                        EntryContent::Item(ItemContent::Reasoning { text })
                            if text.trim().is_empty()
                    )
                }) {
                    activities.pop();
                }
                run_start.get_or_insert(index);
                activities.push(entry);
            }
            EntryContent::Item(ItemContent::UserMessage { .. })
            | EntryContent::Steer { .. }
            | EntryContent::Feedback { .. } => {
                single(&mut segments, &mut ranges, Segment::User(entry));
            }
            EntryContent::Item(ItemContent::Plan { .. }) => {
                single(&mut segments, &mut ranges, Segment::Plan(entry));
            }
            EntryContent::Item(ItemContent::PlanModeEntered { .. }) => {
                single(&mut segments, &mut ranges, Segment::PlanModeEntered(entry));
            }
            EntryContent::ProviderRelay { .. } => {
                single(&mut segments, &mut ranges, Segment::Relay(entry));
            }
            EntryContent::ModelChanged { .. } => {
                single(&mut segments, &mut ranges, Segment::ModelChange(entry));
            }
            EntryContent::ContextCompacted(_) => {
                single(&mut segments, &mut ranges, Segment::ContextCompacted(entry));
            }
            EntryContent::ContextWindowChanged { .. } | EntryContent::SettingsKept
                if matches!(segments.last(), Some(Segment::User(_)))
                    && ranges.last().is_some_and(|range| range.end == index) =>
            {
                ranges.last_mut().expect("a user segment has a range").end = index + 1;
            }
            EntryContent::ContextWindowChanged { .. } => {
                single(
                    &mut segments,
                    &mut ranges,
                    Segment::ContextWindowChanged(entry),
                );
            }
            EntryContent::SettingsKept => {
                single(&mut segments, &mut ranges, Segment::SettingsKept(entry));
            }
            EntryContent::SessionMoved { .. } => {
                single(&mut segments, &mut ranges, Segment::SessionMoved(entry));
            }
            EntryContent::ThreadMoved { .. } => {
                single(&mut segments, &mut ranges, Segment::ThreadMoved(entry));
            }
            EntryContent::Worktree {
                request: agent::WorktreeRequest::Create { .. },
                answer: agent::WorktreeAnswer::Ready { .. },
            } => {}
            EntryContent::Worktree { .. } => {
                single(&mut segments, &mut ranges, Segment::Worktree(entry));
            }
            EntryContent::ControlAction(action)
                if super::tools::pull_request::told_by_card(action, entries) =>
            {
                flush_activities(
                    &mut segments,
                    &mut ranges,
                    &mut activities,
                    &mut run_start,
                    index,
                );
            }
            EntryContent::ControlAction(action)
                if action.action == tcode_core::control::action::START_THREAD
                    && action.detail.is_some() => {}
            EntryContent::ControlAction(action)
                if crate::control::changes_only_the_thread(&action.action) => {}
            EntryContent::ControlAction(action)
                if continues_control_run(&segments, &ranges, entries, index, action) =>
            {
                let Some(Segment::ControlAction(run)) = segments.last_mut() else {
                    unreachable!("a control run continues the last segment");
                };
                run.push(entry);
                ranges.last_mut().expect("a control run has a range").end = index + 1;
            }
            EntryContent::ControlAction(_) => {
                single(
                    &mut segments,
                    &mut ranges,
                    Segment::ControlAction(vec![entry]),
                );
            }
            EntryContent::Rewound(_) => {
                single(&mut segments, &mut ranges, Segment::Rewind(entry));
            }
            EntryContent::RewindFailed { .. } => {}
            EntryContent::Item(ItemContent::AssistantMessage { .. }) => {
                single(&mut segments, &mut ranges, Segment::Assistant(entry));
            }
            EntryContent::Error { .. } | EntryContent::ProviderStartError { .. } => {
                single(&mut segments, &mut ranges, Segment::Error(entry));
            }
            EntryContent::Withheld { .. } => {
                single(&mut segments, &mut ranges, Segment::Withheld(entry));
            }
            EntryContent::RequestRetry { .. } => {
                single(&mut segments, &mut ranges, Segment::RequestRetry(entry));
            }
            EntryContent::Warning { .. } => {
                flush_activities(
                    &mut segments,
                    &mut ranges,
                    &mut activities,
                    &mut run_start,
                    index,
                );
                if let Some(Segment::Warnings(warnings)) = segments.last_mut() {
                    warnings.push(entry);
                    ranges
                        .last_mut()
                        .expect("a run of warnings has a range")
                        .end = index + 1;
                } else {
                    segments.push(Segment::Warnings(vec![entry]));
                    ranges.push(index..index + 1);
                }
            }
            EntryContent::Unreadable { .. } => {}
        }
    }
    flush_activities(
        &mut segments,
        &mut ranges,
        &mut activities,
        &mut run_start,
        entries.len(),
    );
    SegmentedEntries {
        flow: segments,
        ranges,
        pending_steers,
    }
}

fn continues_control_run(
    segments: &[Segment<'_>],
    ranges: &[Range<usize>],
    entries: &[Arc<TimelineEntry>],
    index: usize,
    action: &agent::ControlAction,
) -> bool {
    let (Some(Segment::ControlAction(run)), Some(range)) = (segments.last(), ranges.last()) else {
        return false;
    };
    let EntryContent::ControlAction(first) = &run[0].content else {
        return false;
    };
    first.actor_thread_id == action.actor_thread_id
        && first.actor_machine == action.actor_machine
        && entries[range.end..index].iter().all(|between| {
            matches!(&between.content, EntryContent::ControlAction(skipped)
                if !super::tools::pull_request::told_by_card(skipped, entries))
        })
}

pub(crate) fn message_tags(range: &[Arc<TimelineEntry>]) -> Vec<MessageTag> {
    range
        .iter()
        .skip(1)
        .map_while(|entry| MessageTag::of(&entry.content))
        .collect()
}

pub(crate) fn standing_rewind_failure<'a>(
    entries: &'a [Arc<TimelineEntry>],
    checkpoint_id: &str,
    undo: bool,
) -> Option<(Option<agent::RewindMode>, &'a agent::RewindFailure)> {
    for entry in entries.iter().rev() {
        match &entry.content {
            EntryContent::RewindFailed {
                checkpoint_id: failed,
                mode,
                failure,
            } if failed == checkpoint_id && mode.is_none() == undo => {
                return Some((*mode, failure));
            }
            content if user_content(content).is_some() && user_notice(content).is_none() => {
                return None;
            }
            _ => {}
        }
    }
    None
}

pub(crate) fn live_activity_segment(segments: &[Segment<'_>], turn_running: bool) -> Option<usize> {
    let last = segments
        .iter()
        .rposition(|segment| matches!(segment, Segment::ActivityRun(_)))?;
    (!turn_running || last + 1 == segments.len()).then_some(last)
}

pub(crate) fn entry_in_progress(entry: &TimelineEntry) -> bool {
    !entry.background
        && matches!(
            &entry.content,
            EntryContent::Item(
                ItemContent::CommandExecution {
                    status: ItemStatus::InProgress,
                    ..
                } | ItemContent::FileChange {
                    status: ItemStatus::InProgress,
                    ..
                } | ItemContent::ToolCall {
                    status: ItemStatus::InProgress,
                    ..
                } | ItemContent::Subagent {
                    status: ItemStatus::InProgress,
                    ..
                }
            )
        )
}

pub(crate) fn hidden_running_activities(
    entries: &[Arc<TimelineEntry>],
    turn_running: bool,
) -> Vec<&TimelineEntry> {
    if !turn_running {
        return Vec::new();
    }
    let segmented = segment_entries(entries, true);
    let live = live_activity_segment(&segmented.flow, true);
    let mut hidden = Vec::new();
    for (index, segment) in segmented.flow.iter().enumerate() {
        let Segment::ActivityRun(activities) = segment else {
            continue;
        };
        let folded = if live == Some(index) {
            partition_activity_run(activities, true).0
        } else {
            activities.as_slice()
        };
        for entry in folded {
            if entry_in_progress(entry) {
                hidden.push(*entry);
            }
        }
    }
    hidden.reverse();
    hidden
}

#[derive(Debug, Default, PartialEq, Eq)]
pub(crate) struct WorkLogCounts {
    pub(crate) commands: usize,
    pub(crate) files: usize,
    pub(crate) reads: usize,
    pub(crate) searches: usize,
    pub(crate) computer: usize,
    pub(crate) tools: usize,
}

pub(crate) fn work_log_counts(entries: &[&TimelineEntry]) -> WorkLogCounts {
    use super::tools::Family;
    let mut counts = WorkLogCounts::default();
    let mut files = HashSet::new();
    for entry in entries {
        match super::tools::family(entry) {
            Some(Family::Command) => counts.commands += 1,
            Some(Family::Edit(paths)) => files.extend(paths),
            Some(Family::Read) => counts.reads += 1,
            Some(Family::Search) => counts.searches += 1,
            Some(Family::Computer) => counts.computer += 1,
            Some(Family::Tool) => counts.tools += 1,
            None => {}
        }
    }
    counts.files = files.len();
    counts
}

pub(crate) fn work_log_capsule_label(counts: &WorkLogCounts, activity_count: usize) -> String {
    let mut clauses = Vec::new();
    if counts.tools > 0 {
        clauses.push(if counts.tools == 1 {
            crate::tr!("chat.work_log_tool_one").into_owned()
        } else {
            crate::tr!("chat.work_log_tools", count = counts.tools).into_owned()
        });
    }
    if counts.computer > 0 {
        clauses.push(if counts.computer == 1 {
            crate::tr!("chat.work_log_computer_one").into_owned()
        } else {
            crate::tr!("chat.work_log_computer", count = counts.computer).into_owned()
        });
    }
    if counts.files > 0 {
        clauses.push(if counts.files == 1 {
            crate::tr!("chat.work_log_edit_one").into_owned()
        } else {
            crate::tr!("chat.work_log_edits", count = counts.files).into_owned()
        });
    }
    if counts.commands > 0 {
        clauses.push(if counts.commands == 1 {
            crate::tr!("chat.work_log_command_one").into_owned()
        } else {
            crate::tr!("chat.work_log_commands", count = counts.commands).into_owned()
        });
    }
    if counts.reads > 0 {
        clauses.push(if counts.reads == 1 {
            crate::tr!("chat.work_log_read_one").into_owned()
        } else {
            crate::tr!("chat.work_log_reads", count = counts.reads).into_owned()
        });
    }
    if counts.searches > 0 {
        clauses.push(if counts.searches == 1 {
            crate::tr!("chat.work_log_search_one").into_owned()
        } else {
            crate::tr!("chat.work_log_searches", count = counts.searches).into_owned()
        });
    }
    if clauses.is_empty() && activity_count > 0 {
        clauses.push(if activity_count == 1 {
            crate::tr!("chat.work_log_activity_one").into_owned()
        } else {
            crate::tr!("chat.work_log_activities", count = activity_count).into_owned()
        });
    }
    clauses.join(" · ")
}

pub(crate) fn activity_run_duration_ms(activities: &[&TimelineEntry]) -> Option<u64> {
    let start = activities.iter().filter_map(|entry| entry.ts).min()?;
    let end = activities
        .iter()
        .filter_map(|entry| entry.finished_ts.or(entry.ts))
        .max()?;
    (end > start).then(|| end - start)
}

pub(crate) fn work_log_outcome(turn: &TurnMeta, is_last: bool) -> TurnStatus {
    if is_last {
        turn.status.unwrap_or(TurnStatus::Completed)
    } else {
        TurnStatus::Completed
    }
}

pub(crate) fn one_line(text: &str) -> String {
    const MAX_CHARS: usize = 600;
    text.split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .chars()
        .take(MAX_CHARS)
        .collect()
}

pub(crate) fn one_line_with_break_markers(text: &str) -> (String, Vec<Range<usize>>) {
    const MAX_CHARS: usize = 600;
    let mut out = String::new();
    let mut markers = Vec::new();
    let mut chars = 0usize;
    for line in text.lines() {
        let mut on_new_line = !out.is_empty();
        for word in line.split_whitespace() {
            if on_new_line {
                let start = out.len();
                out.push_str("\\n");
                markers.push(start..out.len());
                chars += 2;
                on_new_line = false;
            } else if !out.is_empty() {
                out.push(' ');
                chars += 1;
            }
            out.push_str(word);
            chars += word.chars().count();
            if chars >= MAX_CHARS {
                return (out, markers);
            }
        }
    }
    (out, markers)
}

const MINUTE: u64 = 60;

pub(crate) fn format_elapsed(elapsed_ms: u64) -> String {
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let secs = elapsed_ms / 1000;
    if secs < MINUTE {
        let tenths = elapsed_ms / 100;
        crate::tr!(
            "time.duration_seconds",
            seconds = format!("{}.{}", tenths / 10, tenths % 10)
        )
        .into_owned()
    } else if secs < HOUR {
        crate::tr!(
            "time.duration_minutes",
            minutes = secs / MINUTE,
            seconds = format!("{:02}", secs % MINUTE)
        )
        .into_owned()
    } else if secs < DAY {
        crate::tr!(
            "time.duration_hours",
            hours = secs / HOUR,
            minutes = format!("{:02}", (secs % HOUR) / MINUTE),
            seconds = format!("{:02}", secs % MINUTE)
        )
        .into_owned()
    } else {
        crate::tr!(
            "time.duration_days",
            days = secs / DAY,
            hours = format!("{:02}", (secs % DAY) / HOUR),
            minutes = format!("{:02}", (secs % HOUR) / MINUTE)
        )
        .into_owned()
    }
}

pub(crate) fn format_elapsed_seconds(elapsed_ms: u64) -> String {
    let secs = elapsed_ms / 1000;
    if secs < MINUTE {
        crate::tr!("time.duration_seconds", seconds = secs).into_owned()
    } else {
        format_elapsed(elapsed_ms)
    }
}

pub(crate) fn divergent_served_model<'a>(
    served_model: Option<&'a str>,
    requested_model: Option<&str>,
) -> Option<&'a str> {
    match (served_model, requested_model) {
        (Some(served), Some(requested)) if served != requested => Some(served),
        _ => None,
    }
}

pub(crate) fn format_cost_usd(cost: f64) -> String {
    if cost.abs() >= 0.01 {
        return format!("${cost:.2}");
    }

    let decimals = if (cost * 1_000.).round() != 0. { 3 } else { 4 };
    let formatted = format!("{cost:.decimals$}");
    let trimmed = formatted.trim_end_matches('0').trim_end_matches('.');
    if trimmed == "0" || trimmed == "-0" {
        "$0.0000".to_string()
    } else {
        format!("${trimmed}")
    }
}

pub(crate) fn turn_time_breakdown(timing: TurnTiming) -> String {
    let ai = timing.total_ms - timing.tool_ms;
    [
        crate::tr!("chat.turn_ai", duration = format_elapsed(ai)).into_owned(),
        crate::tr!("chat.turn_tools", duration = format_elapsed(timing.tool_ms)).into_owned(),
    ]
    .join(" · ")
}

#[derive(Clone)]
pub(crate) struct TurnTimeClause {
    pub(crate) text: String,
    pub(crate) selector: &'static str,
    pub(crate) warning: bool,
    pub(crate) tooltip: Option<String>,
}

pub(crate) fn turn_time_clauses(
    clock: Option<String>,
    timing: Option<TurnTiming>,
    cost_usd: Option<f64>,
    served_model: Option<&str>,
) -> Vec<TurnTimeClause> {
    let mut clauses = Vec::new();
    if let Some(clock) = clock {
        clauses.push(TurnTimeClause {
            text: clock,
            selector: "turn-time-clock",
            warning: false,
            tooltip: None,
        });
    }
    if let Some(timing) = timing {
        clauses.push(TurnTimeClause {
            text: format_elapsed(timing.total_ms),
            selector: "turn-time-total",
            warning: false,
            tooltip: Some(turn_time_breakdown(timing)),
        });
    }
    if let Some(cost) = cost_usd {
        clauses.push(TurnTimeClause {
            text: format_cost_usd(cost),
            selector: "turn-time-cost",
            warning: false,
            tooltip: None,
        });
    }
    if let Some(served) = served_model {
        #[cfg(target_arch = "wasm32")]
        let warning_mark = "!";
        #[cfg(not(target_arch = "wasm32"))]
        let warning_mark = "⚠";
        clauses.push(TurnTimeClause {
            text: format!("{warning_mark} {served}"),
            selector: "turn-time-model",
            warning: true,
            tooltip: None,
        });
    }
    clauses
}

fn diff_stats(diff: &str) -> (u32, u32) {
    let mut added = 0;
    let mut removed = 0;
    let mut in_hunk = false;
    for line in diff.lines() {
        if line.starts_with("@@") {
            in_hunk = true;
        }
        if !in_hunk && (line.starts_with("+++") || line.starts_with("---")) {
            continue;
        }
        match line.as_bytes().first() {
            Some(b'+') => added += 1,
            Some(b'-') => removed += 1,
            _ => {}
        }
    }
    (added, removed)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LiveEditRow {
    pub(crate) path: String,
    pub(crate) kind: agent::FileChangeKind,
    pub(crate) counts: Option<(u32, u32)>,
    pub(crate) diff: Option<String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct ChangeTotals {
    pub(crate) added: u32,
    pub(crate) deleted: u32,
    pub(crate) uncounted: usize,
}

impl ChangeTotals {
    pub(crate) fn of(changes: &[agent::FileChange]) -> Self {
        let mut totals = Self {
            added: 0,
            deleted: 0,
            uncounted: 0,
        };
        for change in changes {
            match live_edit_counts(change.diff.as_deref()) {
                Some((added, deleted)) => {
                    totals.added += added;
                    totals.deleted += deleted;
                }
                None => totals.uncounted += 1,
            }
        }
        totals
    }

    pub(crate) fn uncounted_label(&self) -> Option<String> {
        (self.uncounted > 0).then(|| {
            crate::tr!("chat.changed_files_uncounted", count = self.uncounted).into_owned()
        })
    }
}

pub(crate) fn live_edit_counts(diff: Option<&str>) -> Option<(u32, u32)> {
    let (added, deleted) = diff_stats(diff?);
    (added != 0 || deleted != 0).then_some((added, deleted))
}

pub(crate) fn live_edit_rows(changes: &[FileChange], cwd: &Path) -> Vec<LiveEditRow> {
    changes
        .iter()
        .map(|change| LiveEditRow {
            path: crate::workspace_walk::relativize_to_workspace(&change.path, cwd),
            kind: change.kind,
            counts: live_edit_counts(change.diff.as_deref()),
            diff: change.diff.clone(),
        })
        .collect()
}

pub(crate) const LIVE_ACTIVITY_WINDOW: usize = 5;

pub(crate) fn partition_activity_run<'a, 'b>(
    activities: &'b [&'a TimelineEntry],
    live: bool,
) -> (&'b [&'a TimelineEntry], &'b [&'a TimelineEntry]) {
    if !live {
        return activities.split_at(activities.len());
    }
    let windows = super::tools::run::windows(activities);
    let first_visible = windows.len().saturating_sub(LIVE_ACTIVITY_WINDOW);
    activities.split_at(windows.get(first_visible).map_or(0, |window| window.start))
}

pub(crate) fn format_local_time(unix_ms: u64) -> String {
    use chrono::{Local, TimeZone as _};

    Local
        .timestamp_millis_opt(unix_ms as i64)
        .single()
        .map(|time| time.format("%-I:%M %p").to_string())
        .unwrap_or_default()
}

const TIMELINE_OVERDRAW_VIEWPORTS: f32 = 4.;
const TIMELINE_MIN_OVERDRAW: f32 = 3072.;

pub(crate) fn timeline_overdraw(viewport_height: f32) -> f32 {
    (viewport_height.max(0.) * TIMELINE_OVERDRAW_VIEWPORTS).max(TIMELINE_MIN_OVERDRAW)
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum MdSync {
    Noop,
    Push(String),
    Reset,
}

pub(crate) fn md_sync(synced: &str, text: &str) -> MdSync {
    if synced == text {
        return MdSync::Noop;
    }
    match text.strip_prefix(synced) {
        Some(delta) if !delta.is_empty() => MdSync::Push(delta.to_string()),
        _ => MdSync::Reset,
    }
}

pub(crate) fn plain_text_as_markdown(text: &str) -> String {
    let mut markdown = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    let mut at_line_start = true;
    let mut line_is_empty = true;

    while let Some(ch) = chars.next() {
        if ch == '\n' {
            let mut newline_count = 1;
            while chars.next_if_eq(&'\n').is_some() {
                newline_count += 1;
            }

            if newline_count == 1 && !line_is_empty && chars.peek().is_some() {
                markdown.push_str("<br>");
            } else {
                markdown.extend(std::iter::repeat_n('\n', newline_count));
            }
            at_line_start = true;
            line_is_empty = true;
            continue;
        }

        line_is_empty = false;
        if at_line_start {
            match ch {
                ' ' => {
                    markdown.push_str("&#32;");
                    continue;
                }
                '\t' => {
                    markdown.push_str("&#9;");
                    continue;
                }
                _ => at_line_start = false,
            }
        }

        if ch.is_ascii_punctuation() {
            markdown.push_str(&format!("&#{};", ch as u32));
        } else {
            markdown.push(ch);
        }
    }

    markdown
}

pub(crate) fn work_log_key(segment_id: &str) -> String {
    format!("worklog-{segment_id}")
}

pub(crate) fn user_notice(content: &EntryContent) -> Option<HostNotice> {
    let (text, _, _) = user_content(content)?;
    host_notice(text)
}

pub(crate) fn notice_keys(notice: &HostNotice, entry_id: &str) -> Vec<String> {
    match notice {
        HostNotice::Orchestrate(callbacks) => (0..callbacks.len())
            .map(|index| format!("orchestrate-callback-{entry_id}-{index}"))
            .collect(),
        HostNotice::PullRequest { .. } => vec![format!("pull-request-update-{entry_id}")],
        HostNotice::ReportReminder | HostNotice::Control(_) => Vec::new(),
    }
}

pub(crate) fn disclosure_keys(content: &EntryContent, entry_id: &str) -> Vec<String> {
    if matches!(
        content,
        EntryContent::Item(ItemContent::PlanModeEntered { reason: Some(_) })
    ) {
        return vec![format!("plan-mode-entered-{entry_id}")];
    }
    user_notice(content).map_or_else(Vec::new, |notice| notice_keys(&notice, entry_id))
}

#[cfg(test)]
pub(in crate::chat) mod tests {
    use super::*;
    use agent::{FileChange, FileChangeKind, ItemContent, ItemStatus};
    use std::path::Path;
    use std::sync::Arc;
    use tcode_core::session::{EntryContent, SteeringStatus, TimelineEntry, TurnTiming};

    pub(in crate::chat) const REAL_DIFF: &str = "--- a/src/foo.rs\n\
                             +++ b/src/foo.rs\n\
                             @@ -1,3 +1,4 @@\n\
                             \x20context\n\
                             +added one\n\
                             +added two\n\
                             -removed one\n";

    pub(in crate::chat) fn entry(id: &str, content: EntryContent) -> Arc<TimelineEntry> {
        Arc::new(TimelineEntry {
            id: id.to_string(),
            content,
            ts: None,
            finished_ts: None,
            background: false,
            turn: 0,
        })
    }

    pub(in crate::chat) fn user_item(text: &str) -> EntryContent {
        EntryContent::Item(ItemContent::UserMessage {
            text: text.into(),
            attachments: Vec::new(),
        })
    }

    pub(in crate::chat) fn assistant(text: &str) -> EntryContent {
        EntryContent::Item(ItemContent::AssistantMessage {
            text: text.into(),
            summarized: false,
        })
    }

    pub(in crate::chat) fn reasoning(text: &str) -> EntryContent {
        EntryContent::Item(ItemContent::Reasoning { text: text.into() })
    }

    #[test]
    fn provider_start_error_is_localized_only_at_render_boundary() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        let generic = EntryContent::Error {
            message: "generic\0原样".into(),
            limit_resets_at: None,
        };
        let provider_start = EntryContent::ProviderStartError {
            error: "spawn failed".into(),
        };

        crate::set_locale(crate::LANGUAGE_ENGLISH);
        assert_eq!(
            displayed_error_text(&generic, "Codex").as_bytes(),
            b"generic\0\xe5\x8e\x9f\xe6\xa0\xb7"
        );
        assert_eq!(
            displayed_error_text(&provider_start, "Codex"),
            "Failed to start Codex: spawn failed"
        );

        crate::set_locale(crate::LANGUAGE_SIMPLIFIED_CHINESE);
        assert_eq!(
            displayed_error_text(&generic, "Codex").as_bytes(),
            b"generic\0\xe5\x8e\x9f\xe6\xa0\xb7"
        );
        assert_eq!(
            displayed_error_text(&provider_start, "Codex"),
            "无法启动 Codex：spawn failed"
        );
        crate::set_locale(crate::LANGUAGE_ENGLISH);
    }

    pub(in crate::chat) fn command(id: &str) -> Arc<TimelineEntry> {
        entry(
            id,
            EntryContent::Item(ItemContent::CommandExecution {
                command: id.to_string(),
                input: Vec::new(),
                output: String::new(),
                exit_code: Some(0),
                status: ItemStatus::Completed,
            }),
        )
    }

    #[test]
    fn started_agents_and_threads_stand_as_cards_told_once() {
        let start = |id: &str, status, output: Option<&str>| {
            entry(
                id,
                EntryContent::Item(ItemContent::ToolCall {
                    name: "mcp__tcode_control__start_thread".into(),
                    input: serde_json::json!({
                        "provider": "codex",
                        "title": "Migrate the keys",
                        "message": "Migrate the keys.",
                        "request_id": id,
                    }),
                    output: output.map(str::to_owned),
                    status,
                    image_reads: vec![],
                    family: None,
                }),
            )
        };
        let record = |id: &str, action: &str, detail: Option<&str>| {
            entry(
                id,
                EntryContent::ControlAction(agent::ControlAction {
                    actor_thread_id: "lead".into(),
                    actor_title: "Lead".into(),
                    actor_machine: None,
                    action: action.into(),
                    detail: detail.map(str::to_owned),
                }),
            )
        };
        let entries = [
            command("cmd-1"),
            entry(
                "agent",
                EntryContent::Item(ItemContent::Subagent {
                    agent_type: "explore".into(),
                    description: "Survey the store".into(),
                    status: ItemStatus::InProgress,
                    summary: None,
                    model: None,
                    effort: None,
                }),
            ),
            start(
                "started",
                ItemStatus::Completed,
                Some(
                    r#"{"thread_id":"child","created":true,"title":"Migrate the keys","cwd":"/tmp"}"#,
                ),
            ),
            start("starting", ItemStatus::InProgress, None),
            start(
                "refused",
                ItemStatus::Failed,
                Some("unknown provider: gemini"),
            ),
            record("in-lead", "start_thread", Some("Migrate the keys")),
            command("cmd-2"),
            record("in-child", "start_thread", None),
            record("renamed", "rename", Some("Child — Keys")),
            record("interrupted", "interrupt", None),
        ];
        let segmented = segment_entries(&entries, false);
        assert!(matches!(
            segmented.flow.as_slice(),
            [
                Segment::ActivityRun(first),
                Segment::ThreadCard(agent),
                Segment::ThreadCard(started),
                Segment::ThreadCard(starting),
                Segment::ActivityRun(second),
                Segment::ControlAction(actions),
            ] if first.len() == 1
                && agent.id == "agent"
                && started.id == "started"
                && starting.id == "starting"
                && second.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>()
                    == ["refused", "cmd-2"]
                && actions.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>()
                    == ["in-child", "interrupted"]
        ));
        assert_eq!(segmented.ranges, vec![0..1, 1..2, 2..3, 3..4, 4..7, 7..10]);
    }

    #[test]
    fn only_a_worktree_tcode_could_not_make_stands_in_the_flow() {
        let worktree = |id: &str, answer| {
            entry(
                id,
                EntryContent::Worktree {
                    request: agent::WorktreeRequest::Create {
                        cwd: "/repo".into(),
                        name: "fix-upload".into(),
                    },
                    answer,
                },
            )
        };
        let entries = [
            command("cmd-1"),
            worktree(
                "made",
                agent::WorktreeAnswer::Ready {
                    path: "/repo/.worktrees/fix-upload".into(),
                    reused: false,
                },
            ),
            command("cmd-2"),
            worktree(
                "refused",
                agent::WorktreeAnswer::Refused {
                    error: "the branch is checked out elsewhere".into(),
                },
            ),
        ];
        let segmented = segment_entries(&entries, false);
        assert!(matches!(
            segmented.flow.as_slice(),
            [Segment::ActivityRun(run), Segment::Worktree(refused)]
                if run.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>()
                    == ["cmd-1", "cmd-2"]
                && refused.id == "refused"
        ));
    }

    #[test]
    fn segmentation_preserves_message_order_and_groups_adjacent_activities() {
        let entries = [
            entry("user", user_item("go")),
            command("cmd-1"),
            command("cmd-2"),
            entry("assistant-1", assistant("first")),
            command("cmd-3"),
            entry("assistant-2", assistant("second")),
            entry(
                "error",
                EntryContent::Error {
                    message: "boom".into(),
                    limit_resets_at: None,
                },
            ),
        ];
        let segments = segment_entries(&entries, false).flow;

        assert_eq!(segments.len(), 6);
        assert!(matches!(segments[0], Segment::User(entry) if entry.id == "user"));
        assert!(matches!(
            &segments[1],
            Segment::ActivityRun(entries)
                if entries.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>()
                    == ["cmd-1", "cmd-2"]
        ));
        assert!(matches!(segments[2], Segment::Assistant(entry) if entry.id == "assistant-1"));
        assert!(matches!(
            &segments[3],
            Segment::ActivityRun(entries)
                if entries.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>() == ["cmd-3"]
        ));
        assert!(matches!(segments[4], Segment::Assistant(entry) if entry.id == "assistant-2"));
        assert!(matches!(segments[5], Segment::Error(entry) if entry.id == "error"));

        let plan_flow = [
            command("plan-read"),
            entry(
                "exit-plan",
                EntryContent::Item(ItemContent::Plan {
                    markdown: "1. Edit\n2. Test".into(),
                }),
            ),
            command("exec-edit"),
            entry(
                "enter-plan",
                EntryContent::Item(ItemContent::PlanModeEntered {
                    reason: Some("Batch 1 complete".into()),
                }),
            ),
            command("review-read"),
        ];
        let plan_segments = segment_entries(&plan_flow, false).flow;
        assert!(matches!(
            plan_segments.as_slice(),
            [
                Segment::ActivityRun(before_plan),
                Segment::Plan(plan),
                Segment::ActivityRun(during_exec),
                Segment::PlanModeEntered(entered),
                Segment::ActivityRun(after_enter),
            ] if before_plan.len() == 1 && before_plan[0].id == "plan-read"
                && plan.id == "exit-plan"
                && during_exec.len() == 1 && during_exec[0].id == "exec-edit"
                && entered.id == "enter-plan"
                && after_enter.len() == 1 && after_enter[0].id == "review-read"
        ));
        assert_eq!(
            disclosure_keys(&plan_flow[3].content, "enter-plan"),
            vec!["plan-mode-entered-enter-plan"]
        );

        let entries = [
            command("cmd"),
            entry(
                "window",
                EntryContent::ContextWindowChanged { window: 500_000 },
            ),
        ];
        let segments = segment_entries(&entries, false).flow;

        assert!(matches!(
            segments.as_slice(),
            [Segment::ActivityRun(activities), Segment::ContextWindowChanged(entry)]
                if activities.len() == 1 && entry.id == "window"
        ));
        let entries = [
            entry("user", user_item("go")),
            entry("kept", EntryContent::SettingsKept),
            entry(
                "window",
                EntryContent::ContextWindowChanged { window: 1_000_000 },
            ),
            command("cmd"),
        ];
        let segmented = segment_entries(&entries, false);
        assert!(matches!(
            segmented.flow.as_slice(),
            [Segment::User(user), Segment::ActivityRun(_)] if user.id == "user"
        ));
        assert_eq!(segmented.ranges, vec![0..3, 3..4]);
        assert_eq!(
            message_tags(&entries[0..3]),
            [
                MessageTag::SettingsKept,
                MessageTag::ContextWindow(1_000_000)
            ]
        );
        let warning = |id: &str| entry(id, EntryContent::Warning { message: id.into() });
        let entries = [
            warning("first"),
            warning("with-it"),
            entry(
                "retry",
                EntryContent::RequestRetry {
                    message: "retry 2/10".into(),
                },
            ),
            command("cmd"),
            warning("second"),
            entry("reply", assistant("done")),
        ];
        for running in [false, true] {
            let segmented = segment_entries(&entries, running);
            assert!(matches!(
                segmented.flow.as_slice(),
                [
                    Segment::Warnings(together),
                    Segment::RequestRetry(retry),
                    Segment::ActivityRun(run),
                    Segment::Warnings(later),
                    Segment::Assistant(_)
                ] if together.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>()
                    == ["first", "with-it"]
                    && retry.id == "retry"
                    && run.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>() == ["cmd"]
                    && later.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>()
                        == ["second"]
            ));
            assert_eq!(segmented.ranges, vec![0..2, 2..3, 3..4, 4..5, 5..6]);
        }
        let image = |id: &str| {
            entry(
                id,
                EntryContent::Item(ItemContent::ImageRead {
                    path: format!("/tmp/{id}.png"),
                    image: None,
                }),
            )
        };
        let entries = [
            image("one"),
            entry(
                "two",
                EntryContent::Item(ItemContent::ToolCall {
                    name: "Read".into(),
                    input: serde_json::json!({"file_path":"two.png"}),
                    output: None,
                    status: ItemStatus::Completed,
                    image_reads: vec![agent::Attachment {
                        media_type: "image/png".into(),
                        data_base64: String::new(),
                        source_path: None,
                    }],
                    family: None,
                }),
            ),
            command("cmd"),
            image("three"),
            entry("reply", assistant("done")),
        ];
        let segmented = segment_entries(&entries, false);
        assert!(
            matches!(segmented.flow.as_slice(), [Segment::Images(first), Segment::ActivityRun(_), Segment::Images(second), Segment::Assistant(_)]
            if first.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>() == ["one", "two"] && second[0].id == "three")
        );
        assert_eq!(segmented.ranges, vec![0..2, 2..3, 3..4, 4..5]);
        let visualize = |id: &str, name: &str, status| {
            entry(
                id,
                EntryContent::Item(ItemContent::ToolCall {
                    name: name.into(),
                    input: serde_json::json!({
                        "title": "Latency",
                        "html": "<div><strong>42ms</strong></div>"
                    }),
                    output: None,
                    status,
                    image_reads: vec![],
                    family: None,
                }),
            )
        };
        let own = "mcp__tcode_visualize__visualize";
        let vis_entries = [
            command("cmd"),
            visualize("refused", own, ItemStatus::Failed),
            visualize("foreign", "mcp__charts__visualize", ItemStatus::Completed),
            visualize("drawn", own, ItemStatus::Completed),
            visualize("drawing", own, ItemStatus::InProgress),
            entry("reply", assistant("done")),
        ];
        let segmented = segment_entries(&vis_entries, false);
        assert!(matches!(
            segmented.flow.as_slice(),
            [Segment::ActivityRun(run), Segment::Visualize(drawn), Segment::Visualize(drawing), Segment::Assistant(_)]
            if run.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>() == ["cmd", "refused", "foreign"]
                && drawn.id == "drawn" && drawing.id == "drawing"
        ));
        assert_eq!(segmented.ranges, vec![0..3, 3..4, 4..5, 5..6]);
        let segmented = segment_entries(&[], false);
        assert!(segmented.flow.is_empty());
        assert!(segmented.pending_steers.is_empty());
        let entries = [
            command("cmd-1"),
            entry(
                "edit",
                EntryContent::Item(ItemContent::FileChange {
                    changes: vec![],
                    status: ItemStatus::Completed,
                    output: None,
                    command: None,
                }),
            ),
            command("cmd-2"),
        ];
        let segments = segment_entries(&entries, false).flow;

        assert!(matches!(
            segments.as_slice(),
            [Segment::ActivityRun(run)]
                if run.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>()
                    == ["cmd-1", "edit", "cmd-2"]
        ));
    }

    #[test]
    fn a_rewind_failure_stands_until_the_next_message() {
        let failed = |id: &str, checkpoint: &str, mode: Option<agent::RewindMode>| {
            entry(
                id,
                EntryContent::RewindFailed {
                    checkpoint_id: checkpoint.into(),
                    mode,
                    failure: agent::RewindFailure::new(agent::RewindFailureReason::Conflicts, None),
                },
            )
        };
        let mode = Some(agent::RewindMode::Conversation);
        let mut entries = vec![
            entry("user", user_item("go")),
            failed("rewind", "c-1", mode),
            failed("undo", "c-0", None),
        ];
        let standing = |entries: &[Arc<TimelineEntry>], checkpoint, undo| {
            standing_rewind_failure(entries, checkpoint, undo).map(|(mode, _)| mode)
        };
        assert_eq!(standing(&entries, "c-1", false), Some(mode));
        assert_eq!(standing(&entries, "c-1", true), None);
        assert_eq!(standing(&entries, "c-0", true), Some(None));
        assert_eq!(standing(&entries, "c-2", false), None);
        entries.push(entry("next", user_item("again")));
        assert_eq!(standing(&entries, "c-1", false), None);
        assert_eq!(standing(&entries, "c-0", true), None);
    }

    #[test]
    fn pending_steers_float_after_live_flow_in_fifo_order_only_while_running() {
        let pending = |id: &str| {
            entry(
                id,
                EntryContent::Steer {
                    text: id.into(),
                    status: SteeringStatus::Pending,
                    attachments: Vec::new(),
                },
            )
        };
        let entries = [
            entry("assistant-a", assistant("a")),
            pending("steer-a"),
            command("command"),
            pending("steer-b"),
            entry("assistant-b", assistant("b")),
        ];

        let live = segment_entries(&entries, true);
        assert_eq!(live.flow.len(), 3);
        assert!(matches!(live.flow[0], Segment::Assistant(entry) if entry.id == "assistant-a"));
        assert!(matches!(
            &live.flow[1],
            Segment::ActivityRun(run) if run.len() == 1 && run[0].id == "command"
        ));
        assert!(matches!(live.flow[2], Segment::Assistant(entry) if entry.id == "assistant-b"));
        assert_eq!(
            live.pending_steers
                .iter()
                .map(|entry| entry.id.as_str())
                .collect::<Vec<_>>(),
            ["steer-a", "steer-b"]
        );

        let idle = segment_entries(&entries, false);
        assert!(idle.pending_steers.is_empty());
        assert_eq!(idle.flow.len(), 5);
        assert!(matches!(idle.flow[1], Segment::User(entry) if entry.id == "steer-a"));
        assert!(matches!(idle.flow[3], Segment::User(entry) if entry.id == "steer-b"));
    }

    #[test]
    fn reasoning_preserves_nonempty_history_and_coalesces_only_adjacent_empty_placeholders() {
        for running in [true, false] {
            for (entries, expected) in [
                (
                    vec![
                        entry("first", reasoning("first")),
                        entry("latest", reasoning("latest")),
                    ],
                    vec!["first", "latest"],
                ),
                (
                    vec![
                        entry("empty-1", reasoning("")),
                        entry("empty-2", reasoning("  \n")),
                        entry("visible", reasoning("visible")),
                        command("command"),
                        entry("empty-3", reasoning("")),
                        entry("empty-4", reasoning("")),
                    ],
                    vec!["visible", "command", "empty-4"],
                ),
                (
                    vec![
                        entry("reason", reasoning("thinking")),
                        command("later-command"),
                    ],
                    vec!["reason", "later-command"],
                ),
            ] {
                let segments = segment_entries(&entries, running).flow;
                assert!(matches!(segments.as_slice(), [Segment::ActivityRun(run)]
                    if run.iter().map(|entry| entry.id.as_str()).collect::<Vec<_>>() == expected));
            }
            let entries = [
                entry("reason", reasoning("thinking")),
                entry("assistant", assistant("answer")),
            ];
            let segments = segment_entries(&entries, running).flow;
            assert!(
                matches!(segments.as_slice(), [Segment::ActivityRun(run), Segment::Assistant(entry)]
                if run.len() == 1 && run[0].id == "reason" && entry.id == "assistant")
            );
        }
    }

    pub(in crate::chat) fn file_change(id: &str, paths: &[&str]) -> Arc<TimelineEntry> {
        entry(
            id,
            EntryContent::Item(ItemContent::FileChange {
                changes: paths
                    .iter()
                    .map(|path| FileChange {
                        path: (*path).to_string(),
                        kind: FileChangeKind::Modify,
                        diff: None,
                    })
                    .collect(),
                status: ItemStatus::Completed,
                output: None,
                command: None,
            }),
        )
    }

    #[test]
    fn one_line_collapses_multiline_commands_into_a_single_spaced_line() {
        let cmd = "set pipe -e \"\n  cargo fmt --check\n  cargo clippy\n\"";
        assert_eq!(
            super::one_line(cmd),
            "set pipe -e \" cargo fmt --check cargo clippy \""
        );
    }

    #[test]
    fn break_marker_preview_marks_every_line_break_with_its_range() {
        let cmd = "set pipe -e \"\n  cargo fmt --check\n\n  cargo clippy\n\"";
        let (preview, markers) = super::one_line_with_break_markers(cmd);
        assert_eq!(
            preview,
            "set pipe -e \"\\ncargo fmt --check\\ncargo clippy\\n\""
        );
        assert_eq!(markers.len(), 3);
        for range in markers {
            assert_eq!(&preview[range], "\\n");
        }

        let (single, markers) = super::one_line_with_break_markers("cargo test");
        assert_eq!(single, "cargo test");
        assert!(markers.is_empty());
    }

    #[test]
    fn work_log_labels_localize_prioritized_counts_and_empty_fallbacks() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        let all = WorkLogCounts {
            commands: 2,
            files: 3,
            reads: 1,
            searches: 2,
            computer: 4,
            tools: 1,
        };
        let tools = WorkLogCounts {
            tools: 2,
            ..Default::default()
        };
        for (locale, full_label, tools_label, fallback) in [
            (
                crate::LANGUAGE_ENGLISH,
                "1 tool call · 4 computer actions · 3 edits · 2 commands · 1 read · 2 searches",
                "2 tool calls",
                "1 activity",
            ),
            (
                crate::LANGUAGE_SIMPLIFIED_CHINESE,
                "1 次工具调用 · 4 次电脑操作 · 3 处编辑 · 2 条命令 · 1 次读取 · 2 次搜索",
                "2 次工具调用",
                "1 项活动",
            ),
        ] {
            crate::set_locale(locale);
            assert_eq!(work_log_capsule_label(&all, 9), full_label);
            assert_eq!(work_log_capsule_label(&tools, 2), tools_label);
            assert_eq!(work_log_capsule_label(&WorkLogCounts::default(), 0), "");
            assert_eq!(
                work_log_capsule_label(&WorkLogCounts::default(), 1),
                fallback
            );
        }
    }

    #[test]
    fn live_edit_rows_preserve_external_paths_and_report_only_observed_edits() {
        let cases = [
            (
                "/work/repo/src/foo.rs",
                Some(REAL_DIFF),
                "src/foo.rs",
                Some((2, 1)),
            ),
            (
                "/work/repo/crates/ui/src/chat.rs",
                None,
                "crates/ui/src/chat.rs",
                None,
            ),
            (
                "/elsewhere/vendor/bar.rs",
                Some("+only added\n"),
                "/elsewhere/vendor/bar.rs",
                Some((1, 0)),
            ),
            (
                "removed.rs",
                Some("-only removed\n"),
                "removed.rs",
                Some((0, 1)),
            ),
            (
                "literal-signs.txt",
                Some("@@ -1,1 +1,1 @@\n---literal\n+++literal\n"),
                "literal-signs.txt",
                Some((1, 1)),
            ),
            ("empty.rs", Some(""), "empty.rs", None),
            ("blank.rs", Some("   \n\t\n \n"), "blank.rs", None),
            ("headers.rs", Some("--- a/f\n+++ b/f\n"), "headers.rs", None),
            (
                "context.rs",
                Some("--- a/f\n+++ b/f\n@@ -1 +1 @@\n unchanged\n"),
                "context.rs",
                None,
            ),
        ];
        let changes = cases
            .iter()
            .map(|(path, diff, _, _)| FileChange {
                path: (*path).into(),
                kind: FileChangeKind::Modify,
                diff: diff.map(str::to_owned),
            })
            .collect::<Vec<_>>();
        let expected = cases
            .iter()
            .map(|(_, diff, path, counts)| LiveEditRow {
                path: (*path).into(),
                kind: FileChangeKind::Modify,
                counts: *counts,
                diff: diff.map(str::to_owned),
            })
            .collect::<Vec<_>>();
        assert_eq!(live_edit_rows(&changes, Path::new("/work/repo")), expected);
        assert_eq!(diff_stats("--- a/f\n+++ b/f\n"), (0, 0));
        assert_eq!(diff_stats(REAL_DIFF), (2, 1));
    }

    #[test]
    fn finished_activity_runs_use_segment_scoped_counts() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        let entries = [
            command("command-1"),
            file_change("files-1", &["src/shared.rs", "src/shared.rs"]),
            file_change("files-2", &["src/shared.rs"]),
            entry("assistant", assistant("intermediate output")),
            command("command-2"),
            command("command-3"),
        ];
        let segments = segment_entries(&entries, false).flow;
        let activity_indexes: Vec<usize> = segments
            .iter()
            .enumerate()
            .filter_map(|(index, segment)| {
                matches!(segment, Segment::ActivityRun(_)).then_some(index)
            })
            .collect();
        assert_eq!(activity_indexes.len(), 2);

        let labels = || {
            activity_indexes
                .iter()
                .map(|index| {
                    let Segment::ActivityRun(activities) = &segments[*index] else {
                        unreachable!();
                    };
                    let segment_counts = work_log_counts(activities);
                    work_log_capsule_label(&segment_counts, activities.len())
                })
                .collect::<Vec<_>>()
        };
        crate::set_locale(crate::LANGUAGE_ENGLISH);
        assert_eq!(labels(), ["1 edit · 1 command", "2 commands"]);
        crate::set_locale(crate::LANGUAGE_SIMPLIFIED_CHINESE);
        assert_eq!(labels(), ["1 处编辑 · 1 条命令", "2 条命令"]);
    }

    #[test]
    fn finished_time_clauses_format_cost_and_name_the_served_model() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        crate::set_locale(crate::LANGUAGE_ENGLISH);

        let clauses = turn_time_clauses(
            Some("3:04 PM".into()),
            Some(TurnTiming::new(80_000, 35_000)),
            Some(0.12),
            Some("claude-opus-5"),
        );
        assert_eq!(
            clauses
                .iter()
                .map(|clause| (clause.selector, clause.text.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("turn-time-clock", "3:04 PM"),
                ("turn-time-total", "1m 20s"),
                ("turn-time-cost", "$0.12"),
                ("turn-time-model", "⚠ claude-opus-5"),
            ]
        );

        let sub_cent = turn_time_clauses(Some("3:04 PM".into()), None, Some(0.004), None);
        assert_eq!(
            sub_cent
                .iter()
                .map(|clause| (clause.selector, clause.text.as_str()))
                .collect::<Vec<_>>(),
            vec![("turn-time-clock", "3:04 PM"), ("turn-time-cost", "$0.004"),]
        );

        let unclocked = turn_time_clauses(None, None, Some(0.12), Some("claude-opus-5"));
        assert_eq!(
            unclocked
                .iter()
                .map(|clause| (clause.selector, clause.text.as_str()))
                .collect::<Vec<_>>(),
            vec![
                ("turn-time-cost", "$0.12"),
                ("turn-time-model", "⚠ claude-opus-5"),
            ]
        );
    }

    #[test]
    fn finished_time_rows_keep_totals_and_localized_breakdowns() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        for (locale, totals, normal_tooltip, ai_only_tooltip) in [
            (
                crate::LANGUAGE_ENGLISH,
                ["1m 20s", "8.0s", "10.5s", "1d 00h 00m"],
                "Model thinking & response 45.0s · Tool calls 35.0s",
                "Model thinking & response 8.0s · Tool calls 0.0s",
            ),
            (
                crate::LANGUAGE_SIMPLIFIED_CHINESE,
                ["1 分 20 秒", "8.0 秒", "10.5 秒", "1 天 00 小时 00 分"],
                "模型思考与回答 45.0 秒 · 工具调用 35.0 秒",
                "模型思考与回答 8.0 秒 · 工具调用 0.0 秒",
            ),
        ] {
            crate::set_locale(locale);
            for ((timing, tooltip), total) in [
                (TurnTiming::new(80_000, 35_000), Some(normal_tooltip)),
                (TurnTiming::new(8_000, 0), Some(ai_only_tooltip)),
                (TurnTiming::new(10_500, 3_600), None),
                (TurnTiming::new(86_459_000, 84_600_000), None),
            ]
            .into_iter()
            .zip(totals)
            {
                let clauses = turn_time_clauses(None, Some(timing), None, None);
                assert_eq!(
                    clauses
                        .iter()
                        .map(|clause| clause.text.as_str())
                        .collect::<Vec<_>>(),
                    [total]
                );
                if let Some(tooltip) = tooltip {
                    assert_eq!(clauses[0].tooltip.as_deref(), Some(tooltip));
                }
            }
        }
    }

    #[test]
    fn a_span_reads_in_one_format_from_tenths_to_days() {
        let _locale_guard = crate::settings::TestLocaleGuard::acquire();
        crate::set_locale(crate::LANGUAGE_ENGLISH);
        for (ms, text) in [
            (0, "0.0s"),
            (12_399, "12.3s"),
            (65_299, "1m 05s"),
            (3_600_000, "1h 00m 00s"),
            (90_061_000, "1d 01h 01m"),
            (7_323_276_000, "84d 18h 14m"),
        ] {
            assert_eq!(format_elapsed(ms), text, "{ms}");
        }
        for (ms, text) in [(15_900, "15s"), (59_999, "59s"), (65_299, "1m 05s")] {
            assert_eq!(format_elapsed_seconds(ms), text, "{ms}");
        }
    }
}
