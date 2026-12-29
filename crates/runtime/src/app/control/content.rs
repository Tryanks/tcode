use super::*;
use control_mcp::{FileHistoryParams, OutlineParams, ReadParams, SearchInItemParams, parse_anchor};
use serde::Serialize;
use tcode_services::store::EventLog;
use tcode_services::thread_index::{self, IndexedLog, OutlineLevel, ReadSelection};

const READ_DEFAULT_BYTES: usize = 32 * 1024;
const CONTEXT_LINES_DEFAULT: usize = 2;
const CONTEXT_LINES_MAX: usize = 10;
const HIT_LINE_BYTES: usize = 1024;

fn anchor(thread_id: &str, position: u64) -> String {
    format!("{thread_id}#{position}")
}

fn fit<T: Serialize>(cap: usize, budget: usize, mut build: impl FnMut(usize) -> T) -> T {
    let mut budget = budget.min(cap);
    let mut answer = build(budget);
    for _ in 0..4 {
        let size = json_len(&answer);
        if size <= cap {
            break;
        }
        budget = budget.saturating_sub(size - cap + 512).max(512);
        answer = build(budget);
    }
    answer
}

fn join_notes(notes: Vec<String>) -> Option<String> {
    (!notes.is_empty()).then(|| notes.join("; "))
}

control_dtos! {
    struct ThreadOutline<'a> {
        thread_id: &'a str, title: &'a str, cwd: &'a Path,
        #[serde(flatten)] outline: thread_index::Outline,
        ~lifecycle: &'a [LifecycleMarker], ?lineage: &'a Lineage,
    }
    struct LifecycleMarker { kind: &'static str, at: u64, ?after: String }
    struct Lineage { ?parent: String, *children: String, !fork_pending_start: bool, ?forked_from: String, ?started_by: String }
    struct ReadAnswer { as_of: Vec<AsOf>, entries: Vec<ReadEntry>, %redacted: usize, ?omitted: String }
    struct AsOf { thread_id: String, position: u64 }
    struct ReadEntry { anchor: String, turn: usize, kind: &'static str, ?ts: u64, text: String, ?truncated: Truncation }
    struct Truncation { total_bytes: usize, ?cursor: String }
    struct SearchInItemAnswer { total_lines: usize, hits: Vec<LineHit>, %redacted: usize, ?omitted: String }
    struct LineHit { ?part: &'static str, line_no: usize, excerpt: String }
    struct FileHistoryAnswer {
        ?project_root: PathBuf, cwd: PathBuf,
        as_of_position: u64, edits: Vec<FileEdit>, %redacted: usize, ?omitted: String,
    }
    struct FileEdit { anchor: String, turn: usize, path: String, kind: agent::FileChangeKind, status: agent::ItemStatus, ?ts: u64, ?diff_head: String }
}

struct ThreadSelection {
    thread_id: String,
    selection: ReadSelection,
}

fn invalid_anchor(text: &str) -> String {
    format!("invalid anchor {text:?}: expected <thread_id>#<position>")
}

fn read_selections(params: &ReadParams) -> Result<Vec<ThreadSelection>, String> {
    let given = [
        params.anchors.is_some(),
        params.from.is_some() || params.to.is_some(),
        params.cursor.is_some(),
    ];
    if given.iter().filter(|given| **given).count() != 1 {
        return Err("give exactly one of anchors, from (with an optional to), or cursor".into());
    }
    if let Some(anchors) = &params.anchors {
        let mut selections: Vec<ThreadSelection> = Vec::new();
        for text in anchors {
            let (thread_id, position) = parse_anchor(text).ok_or_else(|| invalid_anchor(text))?;
            match selections
                .iter_mut()
                .find(|selection| selection.thread_id == thread_id)
            {
                Some(ThreadSelection {
                    selection: ReadSelection::Anchors(positions),
                    ..
                }) => positions.push(position),
                _ => selections.push(ThreadSelection {
                    thread_id: thread_id.to_owned(),
                    selection: ReadSelection::Anchors(vec![position]),
                }),
            }
        }
        if selections.is_empty() {
            return Err("anchors is empty".into());
        }
        return Ok(selections);
    }
    if let Some(cursor) = &params.cursor {
        let (thread_id, rest) = cursor
            .rsplit_once('#')
            .filter(|(thread_id, _)| !thread_id.is_empty())
            .ok_or_else(|| {
                format!(
                    "invalid cursor {cursor:?}: pass the cursor of a truncated entry, \
                     <thread_id>#<position>@<offset>"
                )
            })?;
        return Ok(vec![ThreadSelection {
            thread_id: thread_id.to_owned(),
            selection: ReadSelection::Cursor(rest.to_owned()),
        }]);
    }
    let from = params
        .from
        .as_deref()
        .ok_or("a range needs from; to is optional")?;
    let (thread_id, start) = parse_anchor(from).ok_or_else(|| invalid_anchor(from))?;
    let end = match params.to.as_deref() {
        Some(to) => {
            let (to_thread, end) = parse_anchor(to).ok_or_else(|| invalid_anchor(to))?;
            if to_thread != thread_id {
                return Err("from and to must be anchors in the same thread".into());
            }
            end
        }
        None => u64::MAX,
    };
    if end < start {
        return Err("to is before from".into());
    }
    Ok(vec![ThreadSelection {
        thread_id: thread_id.to_owned(),
        selection: ReadSelection::Range {
            from: start,
            to: end,
        },
    }])
}

struct SearchedPart<'a> {
    name: Option<&'static str>,
    text: std::borrow::Cow<'a, str>,
}

fn searched_parts(log: &IndexedLog, position: u64) -> Option<Vec<SearchedPart<'_>>> {
    let (_, entry) = log.entries().find(|(at, _)| *at == position)?;
    let whole = |text| SearchedPart { name: None, text };
    Some(match &entry.content {
        EntryContent::Item(ItemContent::CommandExecution {
            command, output, ..
        }) => vec![
            SearchedPart {
                name: Some("command"),
                text: command.into(),
            },
            whole(output.into()),
        ],
        EntryContent::Item(ItemContent::ToolCall {
            output: Some(output),
            ..
        }) => vec![whole(output.into())],
        _ => vec![whole(thread_index::entry_text(entry).1.into())],
    })
}

fn cut_line(line: &str) -> String {
    if line.len() <= HIT_LINE_BYTES {
        return line.to_owned();
    }
    let end = line.floor_char_boundary(HIT_LINE_BYTES);
    format!("{} [… {} bytes]", &line[..end], line.len() - end)
}

fn qualify_outline(value: &mut serde_json::Value, thread_id: &str, cwd: &str) {
    match value {
        serde_json::Value::Object(map) => {
            for (key, value) in map.iter_mut() {
                match value {
                    serde_json::Value::Number(position)
                        if matches!(
                            key.as_str(),
                            "start_anchor" | "end_anchor" | "reply_anchor"
                        ) =>
                    {
                        if let Some(position) = position.as_u64() {
                            *value = anchor(thread_id, position).into();
                        }
                    }
                    serde_json::Value::Array(files) if key == "files" => {
                        for file in files {
                            let inside = file
                                .as_str()
                                .and_then(|path| path.strip_prefix(cwd))
                                .and_then(|path| path.strip_prefix(['/', '\\']))
                                .map(str::to_owned);
                            if let Some(inside) = inside {
                                *file = inside.into();
                            }
                        }
                    }
                    _ => qualify_outline(value, thread_id, cwd),
                }
            }
        }
        serde_json::Value::Array(items) => {
            for item in items {
                qualify_outline(item, thread_id, cwd);
            }
        }
        _ => {}
    }
}

enum Logs {
    Ready(Vec<IndexedLog>),
    Reading(HostTask<Result<Vec<IndexedLog>, String>>),
}

impl Logs {
    fn answer(
        self,
        cx: &HostCx,
        build: impl FnOnce(&[IndexedLog]) -> Result<serde_json::Value, String> + Send + 'static,
    ) -> Answer {
        match self {
            Self::Ready(logs) => Answer::Now(build(&logs)),
            Self::Reading(task) => {
                Answer::Later(cx.spawn_background(async move { build(&task.await?) }))
            }
        }
    }
}

impl AppState {
    fn indexed_logs(&mut self, thread_ids: &[&str], cx: &mut HostCx) -> Logs {
        let resident: Vec<Option<EventLog>> = thread_ids
            .iter()
            .map(|id| self.event_records.get(*id).map(|log| log.event_log()))
            .collect();
        if resident.iter().all(Option::is_some) {
            return Logs::Ready(resident.iter().flatten().map(IndexedLog::build).collect());
        }
        let thread_ids: Vec<String> = thread_ids.iter().map(|id| (*id).to_owned()).collect();
        let barrier = self.store_write_barrier(cx);
        let store = self.store.clone();
        let host_cx = cx.clone();
        Logs::Reading(cx.spawn_background(async move {
            crate::host::await_barrier(barrier, "the session store writer has stopped").await?;
            host_cx
                .unblock(move || {
                    thread_ids
                        .iter()
                        .zip(resident)
                        .map(|(thread_id, resident)| {
                            let log = match resident {
                                Some(log) => log,
                                None => store.read_log(thread_id).map_err(|error| {
                                    format!("could not read thread {thread_id}: {error}")
                                })?,
                            };
                            Ok(IndexedLog::build(&log))
                        })
                        .collect()
                })
                .await
        }))
    }

    fn read_indexed_turn_query(
        &mut self,
        thread_id: &str,
        error_code: &'static str,
        cx: &mut HostCx,
        map: impl FnOnce(&IndexedLog) -> tcode_protocol::QueryResponse + Send + 'static,
    ) -> HostTask<Result<tcode_protocol::QueryResponse, tcode_protocol::ProtocolError>> {
        let logs = self.indexed_logs(&[thread_id], cx);
        cx.spawn_background(async move {
            match logs {
                Logs::Ready(logs) => Ok(map(&logs[0])),
                Logs::Reading(task) => task.await.map(|logs| map(&logs[0])).map_err(|message| {
                    tcode_protocol::ProtocolError {
                        code: error_code.into(),
                        message,
                    }
                }),
            }
        })
    }

    pub(crate) fn thread_anchor_turn(
        &mut self,
        thread_id: &str,
        position: u64,
        cx: &mut HostCx,
    ) -> HostTask<Result<tcode_protocol::QueryResponse, tcode_protocol::ProtocolError>> {
        self.read_indexed_turn_query(thread_id, "thread_anchor_unreadable", cx, move |log| {
            tcode_protocol::QueryResponse::ThreadAnchorTurn(
                log.entries()
                    .filter(|(at, _)| *at <= position)
                    .max_by_key(|(at, _)| *at)
                    .map(|(_, entry)| entry.turn),
            )
        })
    }

    pub(crate) fn thread_turn_marks(
        &mut self,
        thread_id: &str,
        cx: &mut HostCx,
    ) -> HostTask<Result<tcode_protocol::QueryResponse, tcode_protocol::ProtocolError>> {
        self.read_indexed_turn_query(thread_id, "thread_turn_marks_unreadable", cx, |log| {
            tcode_protocol::QueryResponse::ThreadTurnMarks(tcode_core::turn_marks::turn_marks(
                log.timeline(),
            ))
        })
    }

    fn content_meta(&self, thread_id: &str) -> Result<SessionMeta, String> {
        self.find_meta(thread_id)
            .ok_or_else(|| format!("unknown thread: {thread_id}"))
    }

    pub(super) fn op_outline(
        &mut self,
        caller: &Caller,
        params: OutlineParams,
        cx: &mut HostCx,
    ) -> Answer {
        let meta = match self.content_meta(&params.thread_id) {
            Ok(meta) => meta,
            Err(error) => return Answer::Now(Err(error)),
        };
        let level = match params.level.unwrap_or(control_mcp::OutlineLevel::Turns) {
            control_mcp::OutlineLevel::Coarse => OutlineLevel::Coarse,
            control_mcp::OutlineLevel::Turns => OutlineLevel::Turns,
            control_mcp::OutlineLevel::Segments => OutlineLevel::Segments,
        };
        let range = match params.range {
            Some(range) if range.to <= range.from => {
                return Answer::Now(Err(
                    "range is empty: to is exclusive and must exceed from".into()
                ));
            }
            Some(range) => Some(range.from..=range.to - 1),
            None => None,
        };
        let lineage = Lineage {
            parent: meta.parent_session_id.clone(),
            children: self
                .child_session_ids(&meta.id)
                .into_iter()
                .filter(|child| self.reaches_thread(caller, child))
                .collect(),
            fork_pending_start: meta.pending_fork.is_some(),
            forked_from: meta
                .fork_origin
                .as_ref()
                .map(|origin| origin.thread_id.clone()),
            started_by: meta
                .started_by
                .as_ref()
                .map(|started_by| started_by.thread_id.clone()),
        };
        self.indexed_logs(&[meta.id.as_str()], cx)
            .answer(cx, move |logs| {
                let log = &logs[0];
                let after = |at: u64| {
                    log.entries()
                        .filter(|(_, entry)| entry.ts.is_some_and(|ts| ts <= at))
                        .last()
                        .map(|(position, _)| anchor(&meta.id, position))
                };
                let lifecycle: Vec<LifecycleMarker> = [
                    ("settled", meta.settled_at),
                    ("unsettled", meta.unsettled_at),
                ]
                .into_iter()
                .filter_map(|(kind, seconds)| {
                    let at = seconds?.saturating_mul(1000);
                    Some(LifecycleMarker {
                        kind,
                        at,
                        after: after(at),
                    })
                })
                .collect();
                let cwd = meta.cwd.to_string_lossy();
                let related = lineage.parent.is_some()
                    || !lineage.children.is_empty()
                    || lineage.fork_pending_start
                    || lineage.forked_from.is_some()
                    || lineage.started_by.is_some();
                fit(RESPONSE_CAP, RESPONSE_CAP, |budget| {
                    let mut answer = to_json(&ThreadOutline {
                        thread_id: &meta.id,
                        title: &meta.title,
                        cwd: &meta.cwd,
                        outline: thread_index::outline(log, level, range.clone(), budget),
                        lifecycle: &lifecycle,
                        lineage: related.then_some(&lineage),
                    });
                    if let Ok(answer) = &mut answer {
                        qualify_outline(answer, &meta.id, &cwd);
                    }
                    answer
                })
            })
    }

    pub(super) fn op_read(
        &mut self,
        _caller: &Caller,
        params: ReadParams,
        cx: &mut HostCx,
    ) -> Answer {
        let selections = match read_selections(&params) {
            Ok(selections) => selections,
            Err(error) => return Answer::Now(Err(error)),
        };
        let asked = params.max_bytes.unwrap_or(READ_DEFAULT_BYTES as u64);
        for selection in &selections {
            if let Err(error) = self.content_meta(&selection.thread_id) {
                return Answer::Now(Err(error));
            }
        }
        let thread_ids: Vec<&str> = selections
            .iter()
            .map(|selection| selection.thread_id.as_str())
            .collect();
        self.indexed_logs(&thread_ids, cx).answer(cx, move |logs| {
            to_json(&read_answer(&selections, logs, asked))
        })
    }

    pub(super) fn op_search_in_item(
        &mut self,
        _caller: &Caller,
        params: SearchInItemParams,
        cx: &mut HostCx,
    ) -> Answer {
        let Some((thread_id, position)) = parse_anchor(&params.anchor) else {
            return Answer::Now(Err(invalid_anchor(&params.anchor)));
        };
        let meta = match self.content_meta(thread_id) {
            Ok(meta) => meta,
            Err(error) => return Answer::Now(Err(error)),
        };
        self.indexed_logs(&[meta.id.as_str()], cx)
            .answer(cx, move |logs| search_in_item(&logs[0], position, &params))
    }

    pub(super) fn op_file_history(
        &mut self,
        _caller: &Caller,
        params: FileHistoryParams,
        cx: &mut HostCx,
    ) -> Answer {
        let meta = match self.content_meta(&params.thread_id) {
            Ok(meta) => meta,
            Err(error) => return Answer::Now(Err(error)),
        };
        let project_root = meta.project_id.as_deref().and_then(|project_id| {
            self.projects
                .iter()
                .find(|project| project.id == project_id)
                .map(|project| project.root.clone())
        });
        self.indexed_logs(&[meta.id.as_str()], cx)
            .answer(cx, move |logs| {
                file_history(&logs[0], &meta, project_root, params.path)
            })
    }
}

fn read_answer(selections: &[ThreadSelection], logs: &[IndexedLog], asked: u64) -> ReadAnswer {
    let max_bytes = usize::try_from(asked)
        .unwrap_or(RESPONSE_CAP)
        .clamp(1024, RESPONSE_CAP);
    fit(max_bytes, max_bytes, |budget| {
        let mut answer = ReadAnswer {
            as_of: Vec::new(),
            entries: Vec::new(),
            redacted: 0,
            omitted: None,
        };
        let mut notes = Vec::new();
        let mut remaining = budget;
        let mut cut = false;
        for (selection, log) in selections.iter().zip(logs) {
            let thread_id = selection.thread_id.as_str();
            answer.as_of.push(AsOf {
                thread_id: thread_id.to_owned(),
                position: log.as_of_position(),
            });
            if remaining < 256 {
                cut = true;
                notes.push(format!(
                    "entries of {thread_id} omitted for the byte budget"
                ));
                continue;
            }
            let read = thread_index::read(log, selection.selection.clone(), remaining);
            answer.redacted += read.redacted;
            cut |= read.cut;
            if let Some(omitted) = read.omitted {
                notes.push(if selections.len() > 1 {
                    format!("{thread_id}: {omitted}")
                } else {
                    omitted
                });
            }
            for entry in read.entries {
                remaining = remaining.saturating_sub(entry.text.len());
                answer.entries.push(ReadEntry {
                    text: thread_index::fence(&format!("#{}", entry.position), &entry.text),
                    anchor: anchor(thread_id, entry.position),
                    turn: entry.turn,
                    kind: entry.kind,
                    ts: entry.ts,
                    truncated: entry.truncated.map(|truncated| Truncation {
                        total_bytes: truncated.total_bytes,
                        cursor: truncated
                            .cursor
                            .map(|cursor| format!("{thread_id}#{cursor}")),
                    }),
                });
            }
        }
        if cut && asked > RESPONSE_CAP as u64 {
            notes.push(format!(
                "max_bytes {asked} lowered to {RESPONSE_CAP}, the most one answer holds"
            ));
        }
        answer.omitted = join_notes(notes);
        answer
    })
}

fn search_in_item(
    log: &IndexedLog,
    position: u64,
    params: &SearchInItemParams,
) -> Result<serde_json::Value, String> {
    let parts =
        searched_parts(log, position).ok_or_else(|| format!("no entry at {}", params.anchor))?;
    let asked = params
        .context_lines
        .map_or(CONTEXT_LINES_DEFAULT, |lines| lines as usize);
    let context = asked.min(CONTEXT_LINES_MAX);
    let (mut found, mut total_lines, mut redacted) = (Vec::new(), 0, 0);
    for part in parts {
        let (text, count) = thread_index::redact(&part.text);
        redacted += count;
        if part.name.is_none() {
            total_lines = text.lines().count();
        }
        found.extend(
            thread_index::search_in_item(&text, &params.query, context)
                .into_iter()
                .map(|hit| (part.name, hit)),
        );
    }
    let mut notes = Vec::new();
    if asked > context {
        notes.push(format!(
            "context_lines {asked} cut to {CONTEXT_LINES_MAX}, the most a match is shown with"
        ));
    }
    let mut hits = Vec::new();
    let mut used = 0;
    for (index, (part, hit)) in found.iter().enumerate() {
        let first = hit.line_no - hit.before.len();
        let last = hit.line_no + hit.after.len();
        let body = hit
            .before
            .iter()
            .chain(std::iter::once(&hit.line))
            .chain(&hit.after)
            .map(|line| cut_line(line))
            .collect::<Vec<_>>()
            .join("\n");
        let excerpt = thread_index::fence(&format!("lines {first}-{last}"), &body);
        let hit = LineHit {
            part: *part,
            line_no: hit.line_no,
            excerpt,
        };
        used += json_len(&hit);
        if used > RESPONSE_CAP && index > 0 {
            notes.push(format!(
                "{} matches omitted for the byte budget, from line {}",
                found.len() - index,
                hit.line_no
            ));
            break;
        }
        hits.push(hit);
    }
    to_json(&SearchInItemAnswer {
        total_lines,
        hits,
        redacted,
        omitted: join_notes(notes),
    })
}

fn file_history(
    log: &IndexedLog,
    meta: &SessionMeta,
    project_root: Option<PathBuf>,
    path: String,
) -> Result<serde_json::Value, String> {
    let found = thread_index::file_history(log, &path);
    let redacted = found.iter().map(|edit| edit.redacted).sum();
    let mut edits: Vec<FileEdit> = found
        .into_iter()
        .map(|edit| FileEdit {
            diff_head: edit
                .diff_head
                .map(|diff| thread_index::fence(&format!("#{}", edit.position), &diff)),
            anchor: anchor(&meta.id, edit.position),
            turn: edit.turn,
            path: edit.path,
            kind: edit.kind,
            status: edit.status,
            ts: edit.ts,
        })
        .collect();
    let mut size: usize = edits.iter().map(|edit| json_len(edit) + 1).sum();
    let (mut dropped_diffs, mut dropped_edits) = (0, 0);
    for edit in &mut edits {
        if size <= RESPONSE_CAP {
            break;
        }
        if let Some(diff) = edit.diff_head.take() {
            size -= json_len(&diff);
            dropped_diffs += 1;
        }
    }
    while size > RESPONSE_CAP && !edits.is_empty() {
        size -= json_len(&edits.remove(0)) + 1;
        dropped_edits += 1;
    }
    let mut notes = Vec::new();
    if dropped_diffs > 0 {
        notes.push(format!(
            "diff heads of the {dropped_diffs} oldest edits omitted; read their anchors"
        ));
    }
    if dropped_edits > 0 {
        notes.push(format!("the {dropped_edits} oldest edits omitted"));
    }
    to_json(&FileHistoryAnswer {
        project_root,
        cwd: meta.cwd.clone(),
        as_of_position: log.as_of_position(),
        edits,
        redacted,
        omitted: join_notes(notes),
    })
}

#[cfg(test)]
#[path = "content_tests.rs"]
mod tests;
