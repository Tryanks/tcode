use crate::ui_prelude::*;
use std::borrow::Cow;
use std::collections::HashSet;
use std::ops::Range;
use std::path::Path;
use std::sync::Arc;

use agent::{DualRelay, DualRole, FileChange, ItemContent, ItemStatus, TurnStatus};
use tcode_core::control::action::is_receipt;
use tcode_core::notice::{HostNotice, host_notice};
use tcode_core::session::{
    EntryContent, FirstRequest, SteeringStatus, TimelineEntry, TurnMeta, TurnTiming,
};

use super::components::notices::MessageTag;
use super::timeline::rows::TimelineRow;

crate::tr_scope!("chat.");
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
    Card(&'static str, &'a TimelineEntry),
    PullRequest(&'a TimelineEntry),
    ThreadCard(&'a TimelineEntry),
    WorkflowRun(&'a TimelineEntry),
    Outbound(Vec<&'a TimelineEntry>),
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
            tr!("errors.provider_start", harness = harness, error = error)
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
        if let Some(plugin) = super::tcode_plugins::card_of(entry) {
            single(&mut segments, &mut ranges, Segment::Card(plugin, entry));
            continue;
        }
        match &entry.content {
            EntryContent::Item(ItemContent::ToolCall {
                workflow: Some(_), ..
            }) => {
                single(&mut segments, &mut ranges, Segment::WorkflowRun(entry));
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
            EntryContent::Item(ItemContent::ToolCall { .. })
                if super::tools::threads::outbound(entry).is_some() =>
            {
                if continues_outbound_run(&segments, &ranges, entries, index) {
                    let Some(Segment::Outbound(run)) = segments.last_mut() else {
                        unreachable!("an outbound run continues the last segment");
                    };
                    run.push(entry);
                    ranges.last_mut().expect("an outbound run has a range").end = index + 1;
                } else {
                    single(&mut segments, &mut ranges, Segment::Outbound(vec![entry]));
                }
            }
            EntryContent::Item(item)
                if matches!(item, ItemContent::ImageRead { .. })
                    || matches!(item, ItemContent::ToolCall { image_reads, status: ItemStatus::Completed, .. } if !image_reads.is_empty())
                        && super::tools::run::kind(entry).is_none() =>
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
            EntryContent::Item(ItemContent::UserMessage { text, .. })
                if told_by_relay(&segments, &ranges, index, text) =>
            {
                ranges.last_mut().expect("a relay segment has a range").end = index + 1;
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
                if crate::control::changes_only_the_thread(&action.action)
                    || is_receipt(&action.action) => {}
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

fn told_by_relay(
    segments: &[Segment<'_>],
    ranges: &[Range<usize>],
    index: usize,
    text: &str,
) -> bool {
    let (Some(Segment::Relay(relay)), Some(range)) = (segments.last(), ranges.last()) else {
        return false;
    };
    range.end == index
        && matches!(
            relay.content,
            EntryContent::ProviderRelay { dual: Some(_), .. }
        )
        && tcode_core::dual::parse_hand_over(text).is_some()
}

fn continues_outbound_run(
    segments: &[Segment<'_>],
    ranges: &[Range<usize>],
    entries: &[Arc<TimelineEntry>],
    index: usize,
) -> bool {
    let (Some(Segment::Outbound(_)), Some(range)) = (segments.last(), ranges.last()) else {
        return false;
    };
    entries[range.end..index].iter().all(|between| {
        matches!(&between.content, EntryContent::ControlAction(skipped)
            if is_receipt(&skipped.action) || crate::control::changes_only_the_thread(&skipped.action))
    })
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
    first.terminal.is_none()
        && action.terminal.is_none()
        && first.actor_thread_id == action.actor_thread_id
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
    pub(crate) preview: usize,
    pub(crate) tools: usize,
}

pub(crate) fn work_log_counts(entries: &[&TimelineEntry]) -> WorkLogCounts {
    use super::tools::{Family, run};
    let mut counts = WorkLogCounts::default();
    let mut files = HashSet::new();
    for entry in entries {
        match super::tools::family(entry) {
            Some(Family::Command) => counts.commands += 1,
            Some(Family::Edit(paths)) => files.extend(paths),
            Some(Family::Read) => counts.reads += 1,
            Some(Family::Search) => counts.searches += 1,
            Some(Family::Action(run::Kind::Computer)) => counts.computer += 1,
            Some(Family::Action(run::Kind::Preview)) => counts.preview += 1,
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
            ts!("work_log_tool_one")
        } else {
            ts!("work_log_tools", count = counts.tools)
        });
    }
    for (count, key) in [
        (counts.computer, "chat.work_log_computer"),
        (counts.preview, "chat.work_log_preview"),
    ] {
        if count > 0 {
            clauses.push(super::tools::counted(key, count));
        }
    }
    if counts.files > 0 {
        clauses.push(if counts.files == 1 {
            ts!("work_log_edit_one")
        } else {
            ts!("work_log_edits", count = counts.files)
        });
    }
    if counts.commands > 0 {
        clauses.push(if counts.commands == 1 {
            ts!("work_log_command_one")
        } else {
            ts!("work_log_commands", count = counts.commands)
        });
    }
    if counts.reads > 0 {
        clauses.push(if counts.reads == 1 {
            ts!("work_log_read_one")
        } else {
            ts!("work_log_reads", count = counts.reads)
        });
    }
    if counts.searches > 0 {
        clauses.push(if counts.searches == 1 {
            ts!("work_log_search_one")
        } else {
            ts!("work_log_searches", count = counts.searches)
        });
    }
    if clauses.is_empty() && activity_count > 0 {
        clauses.push(if activity_count == 1 {
            ts!("work_log_activity_one")
        } else {
            ts!("work_log_activities", count = activity_count)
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

const REREAD_SLACK: u64 = 1_000;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct CacheLine {
    pub(crate) text: String,
    pub(crate) missed: bool,
}

pub(crate) fn cache_line(relay: &DualRelay, first: FirstRequest) -> CacheLine {
    let tokens = |count| crate::context_meter::format_tokens(Some(count));
    let written = tokens(first.prompt_tokens.saturating_sub(first.cached_tokens));
    let Some(known) = relay.known_tokens else {
        let opening = relay.whole.then(|| {
            if relay.restarted {
                ts!("dual.restarted")
            } else {
                ts!("dual.joined")
            }
        });
        let clauses = opening
            .into_iter()
            .chain([ts!("dual.written", tokens = written)]);
        return CacheLine {
            text: clauses.collect::<Vec<_>>().join(" · "),
            missed: false,
        };
    };
    let kept = first.cached_tokens.min(known);
    let missed = known - kept > REREAD_SLACK;
    let clauses = if missed {
        let idle = relay.idle_ms.map(|idle| {
            ts!(
                "dual.idle",
                span = crate::time::format_span(idle.div_ceil(1_000))
            )
        });
        [
            Some(ts!("dual.reread", tokens = tokens(known - kept))),
            idle,
        ]
    } else {
        let hit = crate::context_meter::format_percentage(Some(kept as f32 / known as f32 * 100.));
        [
            hit.map(|hit| ts!("dual.cache_hit", percent = hit)),
            Some(ts!("dual.newly_written", tokens = written)),
        ]
    };
    CacheLine {
        text: clauses
            .into_iter()
            .flatten()
            .collect::<Vec<_>>()
            .join(" · "),
        missed,
    }
}

pub(crate) fn dual_role_name(role: DualRole) -> String {
    match role {
        DualRole::Lead => ts!("dual.lead"),
        DualRole::Executor => ts!("dual.executor"),
    }
}

const MINUTE: u64 = 60;

pub(crate) fn format_elapsed(elapsed_ms: u64) -> String {
    const HOUR: u64 = 60 * MINUTE;
    const DAY: u64 = 24 * HOUR;
    let secs = elapsed_ms / 1000;
    if secs < MINUTE {
        let tenths = elapsed_ms / 100;
        tr_s!(
            "time.duration_seconds",
            seconds = format!("{}.{}", tenths / 10, tenths % 10)
        )
    } else if secs < HOUR {
        tr_s!(
            "time.duration_minutes",
            minutes = secs / MINUTE,
            seconds = format!("{:02}", secs % MINUTE)
        )
    } else if secs < DAY {
        tr_s!(
            "time.duration_hours",
            hours = secs / HOUR,
            minutes = format!("{:02}", (secs % HOUR) / MINUTE),
            seconds = format!("{:02}", secs % MINUTE)
        )
    } else {
        tr_s!(
            "time.duration_days",
            days = secs / DAY,
            hours = format!("{:02}", (secs % DAY) / HOUR),
            minutes = format!("{:02}", (secs % HOUR) / MINUTE)
        )
    }
}

pub(crate) fn format_elapsed_seconds(elapsed_ms: u64) -> String {
    let secs = elapsed_ms / 1000;
    if secs < MINUTE {
        tr_s!("time.duration_seconds", seconds = secs)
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
        ts!("turn_ai", duration = format_elapsed(ai)),
        ts!("turn_tools", duration = format_elapsed(timing.tool_ms)),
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
        (self.uncounted > 0).then(|| ts!("changed_files_uncounted", count = self.uncounted))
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

fn push_escaped_title(markdown: &mut String, text: &str) {
    use std::fmt::Write as _;
    for ch in text.chars() {
        if ch.is_ascii_punctuation() || ch.is_whitespace() || ch.is_control() {
            let _ = write!(markdown, "&#{};", ch as u32);
        } else {
            markdown.push(ch);
        }
    }
}

fn push_escaped_inline(markdown: &mut String, text: &str) {
    use std::fmt::Write as _;
    for ch in text.chars() {
        if ch.is_ascii_punctuation() {
            let _ = write!(markdown, "&#{};", ch as u32);
        } else {
            markdown.push(ch);
        }
    }
}

pub(crate) fn plain_text_as_markdown(text: &str) -> String {
    let mut markdown = String::with_capacity(text.len());
    let mut index = 0;
    let mut at_line_start = true;
    let mut line_is_empty = true;
    let mentions = tcode_core::mention::mentions(text);
    let mut next_mention = 0;
    let mut quotes = tcode_core::quote::quotes(text).into_iter().peekable();

    while let Some(ch) = text[index..].chars().next() {
        if let Some(quote) = quotes.next_if(|quote| quote.range.start == index) {
            markdown.push('[');
            push_escaped_inline(&mut markdown, &tcode_core::quote::excerpt(&quote.text));
            markdown.push_str("](");
            markdown.push_str(&quote.source.url());
            markdown.push_str(" \"");
            push_escaped_title(&mut markdown, &quote.text);
            markdown.push_str("\")");
            index = quote.range.end;
            at_line_start = false;
            line_is_empty = false;
            continue;
        }
        if ch == '\n' {
            let mut newline_count = 0;
            while text[index..].starts_with('\n') {
                newline_count += 1;
                index += 1;
            }

            if newline_count == 1 && !line_is_empty && index < text.len() {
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
                    index += 1;
                    continue;
                }
                '\t' => {
                    markdown.push_str("&#9;");
                    index += 1;
                    continue;
                }
                _ => at_line_start = false,
            }
        }

        while mentions
            .get(next_mention)
            .is_some_and(|mention| mention.range.start < index)
        {
            next_mention += 1;
        }
        if let Some(mention) = mentions
            .get(next_mention)
            .filter(|mention| mention.range.start == index)
        {
            markdown.push_str("[@");
            push_escaped_inline(&mut markdown, &mention.label);
            markdown.push_str("](");
            markdown.push_str(&mention.target.url());
            markdown.push(')');
            index = mention.range.end;
            next_mention += 1;
            continue;
        }

        if ch.is_ascii_punctuation() {
            use std::fmt::Write as _;
            let _ = write!(markdown, "&#{};", ch as u32);
        } else {
            markdown.push(ch);
        }
        index += ch.len_utf8();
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
    let mut keys: Vec<String> = match notice {
        HostNotice::Orchestrate(callbacks) => (0..callbacks.len())
            .map(|index| format!("orchestrate-callback-{entry_id}-{index}"))
            .collect(),
        HostNotice::PullRequest { .. } => vec![format!("pull-request-update-{entry_id}")],
        HostNotice::Control(messages) => (0..messages.len())
            .map(|index| format!("control-wake-{entry_id}-{index}"))
            .collect(),
        HostNotice::ReportReminder => vec![format!("report-reminder-{entry_id}")],
        HostNotice::HandOver { .. } => vec![hand_over_key(entry_id)],
    };
    keys.extend(keys.last().map(|last| received_key(last)));
    keys
}

pub(crate) fn hand_over_key(entry_id: &str) -> String {
    format!("hand-over-{entry_id}")
}

pub(crate) fn received_key(key: &str) -> String {
    format!("received-{key}")
}

pub(crate) struct ControlWake<'a> {
    pub(crate) thread_id: &'a str,
    pub(crate) machine: Option<&'a str>,
    pub(crate) title: String,
    pub(crate) event: Option<tcode_core::control::WatchEvent>,
    pub(crate) event_name: &'a str,
    pub(crate) detail: Option<&'a str>,
}

pub(crate) fn control_wake(message: &str) -> Option<ControlWake<'_>> {
    let thread = tcode_core::notice::control_thread(message)?;
    let header =
        tcode_core::notice::control_header(thread.thread_id, thread.machine, &thread.title);
    let rest = message.strip_prefix(header.as_str())?.trim_start();
    let (event_name, detail) = match rest.split_once(':') {
        Some((name, detail)) if !name.contains(char::is_whitespace) => (
            name,
            Some(detail.trim()).filter(|detail| !detail.is_empty()),
        ),
        _ => (rest.trim(), None),
    };
    let event = serde_json::from_value(serde_json::Value::String(event_name.to_owned())).ok();
    Some(ControlWake {
        thread_id: thread.thread_id,
        machine: thread.machine,
        title: thread.title,
        event,
        event_name,
        detail,
    })
}

impl ControlWake<'_> {
    pub(crate) fn sentence(&self, actor: &str) -> String {
        use tcode_core::control::WatchEvent;
        match self.event {
            Some(WatchEvent::TurnCompleted) => tr_s!("chat.woke.turn_completed", actor = actor),
            Some(WatchEvent::Idle) => tr_s!("chat.woke.idle", actor = actor),
            Some(WatchEvent::NeedsInput) => tr_s!("chat.woke.needs_input", actor = actor),
            Some(WatchEvent::NeedsApproval) => tr_s!("chat.woke.needs_approval", actor = actor),
            Some(WatchEvent::Settled) => tr_s!("chat.woke.settled", actor = actor),
            Some(WatchEvent::PrChanged) => tr_s!("chat.woke.pr_changed", actor = actor),
            None => format!("{actor} {}", self.event_name),
        }
    }

    pub(crate) fn label(&self) -> String {
        self.sentence(&one_line(&self.title))
    }

    pub(crate) fn request_detail(&self) -> Option<String> {
        let detail = self.detail?;
        let detail = match detail.rfind(" (request_id: ") {
            Some(at) => &detail[..at],
            None => detail,
        };
        let detail = serde_json::from_str::<String>(detail).unwrap_or_else(|_| detail.to_owned());
        Some(detail).filter(|detail| !detail.trim().is_empty())
    }
}

pub(crate) fn disclosure_keys(content: &EntryContent, entry_id: &str) -> Vec<String> {
    if matches!(content, EntryContent::ProviderRelay { dual: Some(_), .. }) {
        let key = hand_over_key(entry_id);
        return vec![received_key(&key), key];
    }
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
    use tcode_core::session::{EntryContent, SteeringStatus, TimelineEntry};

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
            agents: Vec::new(),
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

    fn tool_call(
        id: &str,
        name: &str,
        input: serde_json::Value,
        status: ItemStatus,
        output: Option<&str>,
        image_reads: Vec<agent::Attachment>,
    ) -> Arc<TimelineEntry> {
        entry(
            id,
            EntryContent::Item(ItemContent::ToolCall {
                name: name.into(),
                input,
                output: output.map(str::to_owned),
                status,
                image_reads,
                family: None,
                workflow: None,
            }),
        )
    }

    fn entry_ids<T: std::ops::Deref<Target = TimelineEntry>>(entries: &[T]) -> Vec<&str> {
        entries.iter().map(|entry| entry.id.as_str()).collect()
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
        for (locale, expected) in [
            (
                crate::LANGUAGE_ENGLISH,
                "Failed to start Codex: spawn failed",
            ),
            (
                crate::LANGUAGE_SIMPLIFIED_CHINESE,
                "无法启动 Codex：spawn failed",
            ),
        ] {
            crate::set_locale(locale);
            assert_eq!(
                displayed_error_text(&generic, "Codex").as_bytes(),
                b"generic\0\xe5\x8e\x9f\xe6\xa0\xb7"
            );
            assert_eq!(displayed_error_text(&provider_start, "Codex"), expected);
        }
        crate::set_locale(crate::LANGUAGE_ENGLISH);
    }

    #[test]
    fn started_agents_and_threads_stand_as_cards_told_once() {
        let start = |id: &str, status, output: Option<&str>| {
            tool_call(
                id,
                "mcp__tcode_control__start_thread",
                serde_json::json!({
                    "provider": "codex",
                    "title": "Migrate the keys",
                    "message": "Migrate the keys.",
                    "request_id": id,
                }),
                status,
                output,
                vec![],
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
                    message_id: None,
                    due: None,
                    delivery: None,
                    terminal: None,
                    text: None,
                    command: None,
                    cut: None,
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
                    in_run: None,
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
                && (agent.id.as_str(), started.id.as_str(), starting.id.as_str()) == ("agent", "started", "starting")
                && entry_ids(second) == ["refused", "cmd-2"]
                && entry_ids(actions) == ["in-child", "interrupted"]
        ));
        assert_eq!(segmented.ranges, vec![0..1, 1..2, 2..3, 3..4, 4..7, 7..10]);
    }

    #[test]
    fn thread_writes_stand_as_outbound_rows_and_receipts_are_not_drawn() {
        let control = |id: &str, tool: &str, input: serde_json::Value| {
            tool_call(
                id,
                &format!("mcp__tcode_control__{tool}"),
                input,
                ItemStatus::Completed,
                Some(r#"{"results":[]}"#),
                vec![],
            )
        };
        let receipt = |id: &str, action: &str| {
            entry(
                id,
                EntryContent::ControlAction(agent::ControlAction {
                    actor_thread_id: "peer".into(),
                    actor_title: "Peer".into(),
                    actor_machine: None,
                    action: action.into(),
                    detail: None,
                    message_id: Some("m1".into()),
                    due: None,
                    delivery: None,
                    terminal: None,
                    text: None,
                    command: None,
                    cut: None,
                }),
            )
        };
        let entries = [
            control(
                "send",
                "send_message",
                serde_json::json!({"thread_ids": ["peer"], "text": "hi"}),
            ),
            receipt("delivered", tcode_core::control::action::MESSAGE_DELIVERED),
            control(
                "watch",
                "notify_when",
                serde_json::json!({"thread_ids": ["peer"], "events": ["turn_completed"]}),
            ),
            control(
                "stop",
                "control_thread",
                serde_json::json!({"changes": [{"thread_id": "peer", "op": "interrupt"}]}),
            ),
            control(
                "squash",
                "control_thread",
                serde_json::json!({"changes": [{"thread_id": "peer", "op": "compact"}]}),
            ),
            receipt("dropped", tcode_core::control::action::MESSAGE_DROPPED),
            control(
                "again",
                "send_message",
                serde_json::json!({"thread_ids": ["peer"], "text": "again"}),
            ),
        ];
        let segmented = segment_entries(&entries, false);
        assert!(
            matches!(
                segmented.flow.as_slice(),
                [
                    Segment::Outbound(promoted),
                    Segment::ActivityRun(folded),
                    Segment::Outbound(last),
                ] if entry_ids(promoted) == ["send", "watch", "stop"]
                    && entry_ids(folded) == ["squash"]
                    && entry_ids(last) == ["again"]
            ),
            "{:?}",
            segmented
                .flow
                .iter()
                .map(std::mem::discriminant)
                .collect::<Vec<_>>()
        );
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
                if entry_ids(run) == ["cmd-1", "cmd-2"] && refused.id == "refused"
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
        assert!(matches!(
            segments.as_slice(),
            [
                Segment::User(u),
                Segment::ActivityRun(r1),
                Segment::Assistant(a1),
                Segment::ActivityRun(r2),
                Segment::Assistant(a2),
                Segment::Error(err),
            ] if (u.id.as_str(), a1.id.as_str(), a2.id.as_str(), err.id.as_str())
                == ("user", "assistant-1", "assistant-2", "error")
                && entry_ids(r1) == ["cmd-1", "cmd-2"]
                && entry_ids(r2) == ["cmd-3"]
        ));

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
        assert!(matches!(
            segment_entries(&plan_flow, false).flow.as_slice(),
            [
                Segment::ActivityRun(b),
                Segment::Plan(plan),
                Segment::ActivityRun(d),
                Segment::PlanModeEntered(entered),
                Segment::ActivityRun(a),
            ] if entry_ids(b) == ["plan-read"]
                && (plan.id.as_str(), entered.id.as_str()) == ("exit-plan", "enter-plan")
                && entry_ids(d) == ["exec-edit"]
                && entry_ids(a) == ["review-read"]
        ));
        assert_eq!(
            disclosure_keys(&plan_flow[3].content, "enter-plan"),
            vec!["plan-mode-entered-enter-plan"]
        );

        let ctx_only = [
            command("cmd"),
            entry(
                "window",
                EntryContent::ContextWindowChanged { window: 500_000 },
            ),
        ];
        assert!(matches!(
            segment_entries(&ctx_only, false).flow.as_slice(),
            [Segment::ActivityRun(a), Segment::ContextWindowChanged(w)] if a.len() == 1 && w.id == "window"
        ));

        let tagged = [
            entry("user", user_item("go")),
            entry("kept", EntryContent::SettingsKept),
            entry(
                "window",
                EntryContent::ContextWindowChanged { window: 1_000_000 },
            ),
            command("cmd"),
        ];
        let segmented = segment_entries(&tagged, false);
        assert!(
            matches!(segmented.flow.as_slice(), [Segment::User(u), Segment::ActivityRun(_)] if u.id == "user")
        );
        assert_eq!(segmented.ranges, vec![0..3, 3..4]);
        assert_eq!(
            message_tags(&tagged[0..3]),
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
                [Segment::Warnings(w1), Segment::RequestRetry(r), Segment::ActivityRun(run), Segment::Warnings(w2), Segment::Assistant(_)]
                    if entry_ids(w1) == ["first", "with-it"]
                        && r.id == "retry"
                        && entry_ids(run) == ["cmd"]
                        && entry_ids(w2) == ["second"]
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
            tool_call(
                "two",
                "Read",
                serde_json::json!({"file_path":"two.png"}),
                ItemStatus::Completed,
                None,
                vec![agent::Attachment {
                    media_type: "image/png".into(),
                    data_base64: String::new(),
                    source_path: None,
                }],
            ),
            command("cmd"),
            image("three"),
            entry("reply", assistant("done")),
        ];
        let segmented = segment_entries(&entries, false);
        assert!(matches!(
            segmented.flow.as_slice(),
            [Segment::Images(first), Segment::ActivityRun(_), Segment::Images(second), Segment::Assistant(_)]
                if entry_ids(first) == ["one", "two"] && second[0].id == "three"
        ));
        assert_eq!(segmented.ranges, vec![0..2, 2..3, 3..4, 4..5]);

        let visualize = |id: &str, name: &str, status| {
            tool_call(
                id,
                name,
                serde_json::json!({ "title": "Latency", "html": "<div><strong>42ms</strong></div>" }),
                status,
                None,
                vec![],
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
            [Segment::ActivityRun(run), Segment::Card("visualize", drawn), Segment::Card("visualize", drawing), Segment::Assistant(_)]
                if entry_ids(run) == ["cmd", "refused", "foreign"] && drawn.id == "drawn" && drawing.id == "drawing"
        ));
        assert_eq!(segmented.ranges, vec![0..3, 3..4, 4..5, 5..6]);
        let empty = segment_entries(&[], false);
        assert!(empty.flow.is_empty() && empty.pending_steers.is_empty());

        let with_edit = [command("cmd-1"), file_change("edit", &[]), command("cmd-2")];
        assert!(matches!(
            segment_entries(&with_edit, false).flow.as_slice(),
            [Segment::ActivityRun(run)] if entry_ids(run) == ["cmd-1", "edit", "cmd-2"]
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
        for (cp, undo, expected) in [
            ("c-1", false, Some(mode)),
            ("c-1", true, None),
            ("c-0", true, Some(None)),
            ("c-2", false, None),
        ] {
            assert_eq!(standing(&entries, cp, undo), expected);
        }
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
        assert!(matches!(
            live.flow.as_slice(),
            [Segment::Assistant(a), Segment::ActivityRun(r), Segment::Assistant(b)]
                if a.id == "assistant-a" && entry_ids(r) == ["command"] && b.id == "assistant-b"
        ));
        assert_eq!(entry_ids(&live.pending_steers), ["steer-a", "steer-b"]);

        let idle = segment_entries(&entries, false);
        assert!(idle.pending_steers.is_empty());
        assert!(matches!(
            idle.flow.as_slice(),
            [Segment::Assistant(_), Segment::User(u1), Segment::ActivityRun(_), Segment::User(u2), Segment::Assistant(_)]
                if u1.id == "steer-a" && u2.id == "steer-b"
        ));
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
                assert!(
                    matches!(segments.as_slice(), [Segment::ActivityRun(run)] if entry_ids(run) == expected)
                );
            }
            let entries = [
                entry("reason", reasoning("thinking")),
                entry("assistant", assistant("answer")),
            ];
            assert!(matches!(
                segment_entries(&entries, running).flow.as_slice(),
                [Segment::ActivityRun(run), Segment::Assistant(a)] if entry_ids(run) == ["reason"] && a.id == "assistant"
            ));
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
        let changes: Vec<_> = cases
            .iter()
            .map(|(path, diff, _, _)| FileChange {
                path: (*path).into(),
                kind: FileChangeKind::Modify,
                diff: diff.map(str::to_owned),
            })
            .collect();
        let expected: Vec<_> = cases
            .iter()
            .map(|(_, diff, path, counts)| LiveEditRow {
                path: (*path).into(),
                kind: FileChangeKind::Modify,
                counts: *counts,
                diff: diff.map(str::to_owned),
            })
            .collect();
        assert_eq!(live_edit_rows(&changes, Path::new("/work/repo")), expected);
    }
}
