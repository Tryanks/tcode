use super::*;
use agent::DeltaKind;
use std::borrow::Cow;
use std::ops::Range;
use std::sync::LazyLock;
use tcode_core::session::{
    ItemStreams, SupersededStream, TurnSnapshots, TurnStarts, drop_turn_diffs,
};
use tcode_protocol::{
    CommandResponse, HostMessage, OUTPUT_PREVIEW_BYTES, SESSION_HISTORY_RECORDS,
    SESSION_WINDOW_BYTES, Subscription,
};
use tcode_services::store::{EventLog, LogRead, TurnIndex};

struct ByteCount(usize);

impl std::io::Write for ByteCount {
    fn write(&mut self, bytes: &[u8]) -> std::io::Result<usize> {
        self.0 += bytes.len();
        Ok(bytes.len())
    }

    fn flush(&mut self) -> std::io::Result<()> {
        Ok(())
    }
}

fn wire_len(value: &impl serde::Serialize) -> usize {
    let mut count = ByteCount(0);
    serde_json::to_writer(&mut count, value).expect("serializable value");
    count.0
}

fn output_tail(text: &str) -> &str {
    &text[text.ceil_char_boundary(text.len().saturating_sub(OUTPUT_PREVIEW_BYTES))..]
}

fn oversized_output(event: &AgentEvent) -> bool {
    match event {
        AgentEvent::ItemStarted(item)
        | AgentEvent::ItemUpdated(item)
        | AgentEvent::ItemCompleted(item) => match &item.content {
            ItemContent::ToolCall {
                output,
                image_reads,
                ..
            } => {
                image_reads
                    .iter()
                    .any(|image| !image.data_base64.is_empty())
                    || output
                        .as_ref()
                        .is_some_and(|output| output.len() > OUTPUT_PREVIEW_BYTES)
            }
            ItemContent::ImageRead {
                image: Some(image), ..
            } => !image.data_base64.is_empty(),
            ItemContent::CommandExecution { output, .. } => output.len() > OUTPUT_PREVIEW_BYTES,
            _ => false,
        },
        AgentEvent::Delta {
            kind: DeltaKind::CommandOutput,
            text,
            ..
        } => text.len() > OUTPUT_PREVIEW_BYTES,
        AgentEvent::ProviderRelay {
            prompt: Some(prompt),
            dual: Some(_),
            ..
        } => prompt.len() > OUTPUT_PREVIEW_BYTES,
        _ => false,
    }
}

const HISTORY_PREVIEW_POLICY: u32 = 3;
static HISTORY_PREVIEW_VERSION: LazyLock<String> =
    LazyLock::new(|| format!("history-preview-{HISTORY_PREVIEW_POLICY}-{OUTPUT_PREVIEW_BYTES}"));
const HISTORY_PREVIEW_CACHE_BYTES: usize = 16 * 1024;

pub(super) fn wire_record(record: &StoredEvent) -> Cow<'_, StoredEvent> {
    let Some((event, elided)) = wire_event(&record.event) else {
        return Cow::Borrowed(record);
    };
    Cow::Owned(StoredEvent {
        origin: record.origin,
        author: record.author.clone(),
        sender: record.sender.clone(),
        delivery: record.delivery.clone(),
        ts: record.ts,
        event,
        elided,
    })
}

fn wire_event(event: &AgentEvent) -> Option<(AgentEvent, Option<u64>)> {
    if !oversized_output(event) {
        return None;
    }
    if let AgentEvent::Delta {
        item_id,
        kind: DeltaKind::CommandOutput,
        text,
    } = event
    {
        return Some((
            AgentEvent::Delta {
                item_id: item_id.clone(),
                kind: DeltaKind::CommandOutput,
                text: output_tail(text).to_owned(),
            },
            Some(text.len() as u64),
        ));
    }
    if let AgentEvent::ProviderRelay { prompt, .. } = event {
        let full = prompt.as_ref().map(|prompt| prompt.len() as u64);
        let mut preview = event.clone();
        if let AgentEvent::ProviderRelay {
            prompt: Some(prompt),
            ..
        } = &mut preview
        {
            let shown = prompt.floor_char_boundary(OUTPUT_PREVIEW_BYTES);
            let left_out = prompt.len() - shown;
            prompt.truncate(shown);
            prompt.push_str(&format!("\n[… {left_out} more bytes]"));
        }
        return Some((preview, full));
    }
    let item = match event {
        AgentEvent::ItemStarted(item)
        | AgentEvent::ItemUpdated(item)
        | AgentEvent::ItemCompleted(item) => item,
        _ => return None,
    };
    let (content, elided) = match &item.content {
        ItemContent::CommandExecution {
            command,
            input,
            output,
            exit_code,
            status,
        } => (
            ItemContent::CommandExecution {
                command: command.clone(),
                input: input.clone(),
                output: output_tail(output).to_owned(),
                exit_code: *exit_code,
                status: *status,
            },
            Some(output.len() as u64),
        ),
        ItemContent::ToolCall {
            image_reads,
            name,
            input,
            output,
            status,
            family,
            workflow,
        } => {
            let full = output.as_ref().map(|output| output.len() as u64);
            let mut preview = output.as_deref().map(Cow::Borrowed);
            let mut removed = false;
            for image in image_reads {
                if !image.data_base64.is_empty()
                    && let Some(text) = &mut preview
                {
                    let replaced = text.replace(image.data_base64.as_str(), "[image]");
                    if replaced.len() != text.len() {
                        removed = true;
                        *text = Cow::Owned(replaced);
                    }
                }
            }
            let mut elided = if removed { full } else { None };
            let output = preview.map(|text| {
                if text.len() > OUTPUT_PREVIEW_BYTES {
                    elided = full;
                    text[..text.floor_char_boundary(OUTPUT_PREVIEW_BYTES)].to_owned()
                } else {
                    text.into_owned()
                }
            });
            (
                ItemContent::ToolCall {
                    image_reads: image_reads.iter().map(wire_image).collect(),
                    name: name.clone(),
                    input: input.clone(),
                    output,
                    status: *status,
                    family: family.clone(),
                    workflow: workflow.clone(),
                },
                elided,
            )
        }
        ItemContent::ImageRead {
            path,
            image: Some(image),
        } => (
            ItemContent::ImageRead {
                path: path.clone(),
                image: Some(wire_image(image)),
            },
            None,
        ),
        _ => return None,
    };
    let preview = agent::ThreadItem {
        id: item.id.clone(),
        parent_item_id: item.parent_item_id.clone(),
        content,
    };
    let event = match event {
        AgentEvent::ItemStarted(_) => AgentEvent::ItemStarted(preview),
        AgentEvent::ItemUpdated(_) => AgentEvent::ItemUpdated(preview),
        _ => AgentEvent::ItemCompleted(preview),
    };
    Some((event, elided))
}

pub(super) fn append_projection(bytes: usize, record: &StoredEvent) -> Option<(String, Vec<u8>)> {
    if bytes < HISTORY_PREVIEW_CACHE_BYTES || !oversized_output(&record.event) {
        return None;
    }
    let Cow::Owned(preview) = wire_record(record) else {
        return None;
    };
    match serde_json::to_vec(&preview) {
        Ok(body) if body.len() < HISTORY_PREVIEW_CACHE_BYTES => {
            Some((HISTORY_PREVIEW_VERSION.to_string(), body))
        }
        Ok(_) => None,
        Err(error) => {
            log::warn!("could not encode appended history preview: {error}");
            None
        }
    }
}

fn wire_image(image: &agent::Attachment) -> agent::Attachment {
    agent::Attachment {
        media_type: image.media_type.clone(),
        data_base64: String::new(),
        source_path: image.source_path.clone(),
    }
}

struct Window {
    range: Range<usize>,
    records: Vec<StoredEvent>,
}

fn wire_window(
    records: &[StoredEvent],
    rows: &[u64],
    requested: Range<usize>,
    backwards: bool,
    overhead: usize,
    line_limit: Option<usize>,
) -> Window {
    let budget = SESSION_WINDOW_BYTES.saturating_sub(overhead);
    let mut used = 0;
    let mut count = 0;
    let mut withheld = std::collections::HashMap::new();
    for offset in 0..requested.len() {
        let index = if backwards {
            requested.end - 1 - offset
        } else {
            requested.start + offset
        };
        let mut size = wire_len(&wire_record(&records[index])) + 1;
        if line_limit.is_some_and(|line_limit| overhead + size > line_limit) {
            let placeholder = records[index].withheld(size as u64 - 1, Some(rows[index]));
            size = wire_len(&placeholder) + 1;
            withheld.insert(index, placeholder);
        }
        if count > 0 && used + size > budget {
            break;
        }
        used += size;
        count += 1;
    }
    let range = if backwards {
        requested.end - count..requested.end
    } else {
        requested.start..requested.start + count
    };
    let mut merged: Vec<StoredEvent> = Vec::with_capacity(range.len());
    for index in range.clone() {
        if let Some(placeholder) = withheld.remove(&index) {
            merged.push(placeholder);
            continue;
        }
        let record = &records[index];
        if let AgentEvent::Delta {
            item_id,
            kind,
            text,
        } = &record.event
            && index > range.start
            && let Some(last) = merged.last_mut()
            && let AgentEvent::Delta {
                item_id: last_id,
                kind: last_kind,
                text: last_text,
            } = &mut last.event
            && matches!(&records[index - 1].event, AgentEvent::Delta { .. })
            && last_id == item_id
            && last_kind == kind
        {
            if *kind == DeltaKind::CommandOutput {
                let full = last.elided.unwrap_or(last_text.len() as u64)
                    + record.elided.unwrap_or(text.len() as u64);
                if record.elided.unwrap_or(text.len() as u64) >= OUTPUT_PREVIEW_BYTES as u64 {
                    last_text.clear();
                    last_text.push_str(output_tail(text));
                } else {
                    last_text.push_str(text);
                    let start = last_text.len() - output_tail(last_text).len();
                    last_text.drain(..start);
                }
                last.elided = (full > OUTPUT_PREVIEW_BYTES as u64).then_some(full);
            } else {
                last_text.push_str(text);
            }
            continue;
        }
        merged.push(wire_record(record).into_owned());
    }
    Window {
        range,
        records: merged,
    }
}

struct LogView<'a> {
    records: &'a [StoredEvent],
    from: u64,
    rows: &'a [u64],
    end: u64,
    covered_end: u64,
    turn_starts: &'a [u64],
    turns: u64,
}

impl LogView<'_> {
    fn turn_aligned_start(&self, start: u64) -> u64 {
        let opened_before = self.turn_starts.partition_point(|&row| row <= start);
        opened_before
            .checked_sub(1)
            .map_or(start, |last| self.turn_starts[last])
    }

    fn index(&self, position: u64) -> usize {
        self.rows.partition_point(|row| *row < position)
    }

    fn start(&self, index: usize, first: usize, requested: u64) -> u64 {
        if index == first {
            requested.max(self.from)
        } else {
            self.rows[index]
        }
    }

    fn events_window(&self, subscription: &Subscription, line_limit: Option<usize>) -> ServerEvent {
        let continuation = subscription
            .after
            .filter(|after| *after <= self.end)
            .map(|after| self.window(&subscription.topic, Some(after), line_limit));
        match continuation {
            Some(ServerEvent::SessionSnapshot { end, total, .. }) if end < total => {
                self.window(&subscription.topic, None, line_limit)
            }
            Some(window) => window,
            None => self.window(&subscription.topic, None, line_limit),
        }
    }

    fn window(&self, topic: &Topic, after: Option<u64>, line_limit: Option<usize>) -> ServerEvent {
        let empty = HostMessage::Event(EventEnvelope {
            request_id: Some(u64::MAX),
            topic: topic.clone(),
            event: ServerEvent::SessionSnapshot {
                from: u64::MAX,
                end: u64::MAX,
                records: vec![],
                total: u64::MAX,
                total_turns: u64::MAX,
                truncated: false,
            },
        });
        let total = self.end;
        let from = after
            .unwrap_or_else(|| self.turn_aligned_start(total.saturating_sub(BASELINE_RECORDS)));
        let first = self.index(from);
        let window = wire_window(
            self.records,
            self.rows,
            first..self.records.len(),
            after.is_none(),
            wire_overhead(&empty),
            line_limit,
        );
        let start = self.start(window.range.start, first, from);
        let end = if window.range.end == self.records.len() {
            self.covered_end
        } else {
            self.rows[window.range.end]
        };
        ServerEvent::SessionSnapshot {
            from: start,
            end,
            truncated: start > from || end < total,
            records: window.records,
            total,
            total_turns: self.turns,
        }
    }

    fn page_start(&self, end: u64, limit: u32) -> u64 {
        let count = (limit as u64).clamp(1, SESSION_HISTORY_RECORDS as u64);
        self.turn_aligned_start(end.saturating_sub(count))
    }

    fn history_page(&self, before: u64, limit: u32, line_limit: Option<usize>) -> QueryResponse {
        let end = before.min(self.end);
        let start = self.page_start(end, limit);
        let requested = self.index(start)..self.index(end);
        let empty = HostMessage::QueryResult {
            id: u64::MAX,
            result: Ok(QueryResponse::SessionHistoryPage {
                records: vec![],
                from: u64::MAX,
                end: u64::MAX,
                truncated: false,
            }),
        };
        let window = wire_window(
            self.records,
            self.rows,
            requested.clone(),
            true,
            wire_overhead(&empty),
            line_limit,
        );
        QueryResponse::SessionHistoryPage {
            from: self.start(window.range.start, requested.start, start),
            end,
            truncated: self.from > start || window.range.len() < requested.len(),
            records: window.records,
        }
    }
}

fn wire_overhead(empty: &HostMessage) -> usize {
    serde_json::to_vec(empty).expect("serializable reply").len() + 1
}

const BASELINE_RECORDS: u64 = 400;

#[derive(Clone)]
pub(super) struct SessionLog {
    records: Vec<StoredEvent>,
    retained_bytes: usize,
    rows: Vec<u64>,
    turn_starts: TurnStarts,
    fold: Timeline,
    snapshots: TurnSnapshots<usize>,
    streams: ItemStreams<u64>,
    next_row: u64,
    release_barrier: Option<u64>,
}

impl SessionLog {
    pub(super) fn new(log: EventLog) -> Self {
        let mut session_log = Self {
            records: Vec::new(),
            retained_bytes: 0,
            rows: Vec::new(),
            turn_starts: TurnStarts::default(),
            fold: Timeline::default(),
            snapshots: TurnSnapshots::default(),
            streams: ItemStreams::default(),
            next_row: log.next_row,
            release_barrier: None,
        };
        for (record, row) in log.records.into_iter().zip(log.rows) {
            session_log.push_at(record, row);
        }
        session_log
    }

    pub(super) fn push(&mut self, record: StoredEvent) -> Option<SupersededStream<u64>> {
        let row = self.next_row;
        self.next_row += 1;
        self.push_at(record, row)
    }

    fn push_at(&mut self, record: StoredEvent, row: u64) -> Option<SupersededStream<u64>> {
        let index = self.records.len();
        let (change, superseded) =
            self.snapshots
                .apply_at(&mut self.fold, record.ts, &record.event, index);
        let stream = self
            .streams
            .follow(&mut self.fold, record.ts, &record.event, row);
        self.turn_starts.apply(&change, row);
        self.retained_bytes += wire_len(&record) + 1;
        self.records.push(record);
        self.rows.push(row);
        if let Some(earlier) = superseded {
            self.retained_bytes -= wire_len(&self.records[earlier]);
            drop_turn_diffs(&mut self.records[earlier].event);
            self.retained_bytes += wire_len(&self.records[earlier]);
        }
        stream
    }

    pub(super) fn retained_bytes(&self) -> usize {
        self.retained_bytes
    }

    pub(super) fn records(&self) -> &[StoredEvent] {
        &self.records
    }

    pub(super) fn records_from(&self, position: u64) -> &[StoredEvent] {
        &self.records[self.rows.partition_point(|row| *row < position)..]
    }

    pub(super) fn fold(&self) -> &Timeline {
        &self.fold
    }

    pub(super) fn event_log(&self) -> EventLog {
        EventLog {
            records: self.records.clone(),
            rows: self.rows.clone(),
            next_row: self.next_row,
        }
    }

    pub(super) fn end(&self) -> u64 {
        self.next_row
    }

    fn view(&self) -> LogView<'_> {
        LogView {
            records: &self.records,
            from: 0,
            rows: &self.rows,
            end: self.next_row,
            covered_end: self.next_row,
            turn_starts: self.turn_starts.rows(),
            turns: self.fold.turns.len() as u64,
        }
    }

    pub(super) fn events_window(
        &self,
        subscription: &Subscription,
        line_limit: Option<usize>,
    ) -> ServerEvent {
        self.view().events_window(subscription, line_limit)
    }

    pub(super) fn history_page(
        &self,
        before: u64,
        limit: u32,
        line_limit: Option<usize>,
    ) -> QueryResponse {
        self.view().history_page(before, limit, line_limit)
    }

    fn image_attachment(
        &self,
        item_id: &str,
        image_index: usize,
    ) -> Result<&agent::Attachment, ProtocolError> {
        self.fold
            .entries
            .iter()
            .rev()
            .find(|entry| entry.id == item_id)
            .and_then(|entry| match &entry.content {
                EntryContent::Item(ItemContent::ToolCall { image_reads, .. }) => {
                    image_reads.get(image_index)
                }
                EntryContent::Item(ItemContent::ImageRead { image, .. }) if image_index == 0 => {
                    image.as_ref()
                }
                _ => None,
            })
            .ok_or_else(|| ProtocolError::out_of_scope("image is outside this item"))
    }

    pub(super) fn record(&self, row: u64) -> Result<StoredEvent, ProtocolError> {
        let index = self.rows.binary_search(&row).map_err(|_| ProtocolError {
            code: "not_found".into(),
            message: format!("the thread's log holds no record in row {row}"),
        })?;
        Ok(wire_record(&self.records[index]).into_owned())
    }

    pub(super) fn original_image(
        &self,
        item_id: &str,
        image_index: usize,
    ) -> Result<(u64, &agent::Attachment), ProtocolError> {
        let image = self.image_attachment(item_id, image_index)?;
        let row = self
            .records
            .iter()
            .zip(&self.rows)
            .rev()
            .find_map(|(record, row)| match &record.event {
                AgentEvent::ItemStarted(item)
                | AgentEvent::ItemUpdated(item)
                | AgentEvent::ItemCompleted(item)
                    if item.id == item_id =>
                {
                    Some(*row)
                }
                _ => None,
            })
            .ok_or_else(|| ProtocolError::out_of_scope("image has no stored item"))?;
        Ok((row, image))
    }

    pub(super) fn item_image(
        &self,
        item_id: &str,
        image_index: usize,
        max_bytes: Option<u64>,
    ) -> Result<tcode_services::image_bytes::ImageRead, ProtocolError> {
        let image = self.image_attachment(item_id, image_index)?;
        tcode_services::image_bytes::ImageRead::complete(&image.data_base64, max_bytes)
            .map_err(image_read_error)
    }

    pub(super) fn item_output(
        &self,
        session_id: &str,
        item_id: &str,
    ) -> Result<QueryResponse, tcode_protocol::ProtocolError> {
        let output = self
            .fold
            .entries
            .iter()
            .rev()
            .find(|entry| entry.id == item_id)
            .and_then(|entry| match &entry.content {
                EntryContent::Item(ItemContent::ToolCall { output, .. }) => output.clone(),
                EntryContent::Item(ItemContent::CommandExecution { output, .. }) => {
                    Some(output.clone())
                }
                EntryContent::ProviderRelay { prompt, .. } => prompt.clone(),
                _ => None,
            })
            .ok_or_else(|| tcode_protocol::ProtocolError {
                code: "unknown_item_output".into(),
                message: format!("no output for item {item_id} in {session_id}"),
            })?;
        Ok(QueryResponse::ItemOutput(output))
    }
}

fn whole_output_reply(
    response: QueryResponse,
    line_limit: Option<usize>,
) -> Result<QueryResponse, ProtocolError> {
    let Some(line_limit) = line_limit else {
        return Ok(response);
    };
    let envelope = HostMessage::QueryResult {
        id: u64::MAX,
        result: Ok(QueryResponse::ItemOutput(String::new())),
    };
    let reply = wire_overhead(&envelope) - wire_len(&QueryResponse::ItemOutput(String::new()))
        + wire_len(&response);
    if reply > line_limit {
        return Err(ProtocolError {
            code: "item_output_too_large".into(),
            message: format!(
                "The output takes {reply} bytes to send, more than the {line_limit} bytes one reply \
                 to this device can carry."
            ),
        });
    }
    Ok(response)
}

pub(super) struct Tail {
    records: Vec<StoredEvent>,
    rows: Vec<u64>,
    from: u64,
    end: u64,
    covered_end: u64,
    index: TurnIndex,
}

impl Tail {
    fn read_cut(
        read: &LogRead,
        after: Option<u64>,
        page: Option<(u64, u32)>,
    ) -> std::io::Result<Option<Self>> {
        let Some(index) = read.index.clone() else {
            return Ok(None);
        };
        let end = page.map_or(read.end, |(before, _)| before.min(read.end));
        let after = after.filter(|after| *after <= end);
        let mut tail = Self {
            records: Vec::new(),
            rows: Vec::new(),
            from: 0,
            end: read.end,
            covered_end: end,
            index,
        };
        let start = after.unwrap_or_else(|| match page {
            Some((_, count)) => tail.view().page_start(end, count),
            None => tail
                .view()
                .turn_aligned_start(end.saturating_sub(BASELINE_RECORDS)),
        });
        tail.from = start;
        let mut bytes = 0;
        read.visit_projected_rows(
            start..end,
            after.is_none(),
            &HISTORY_PREVIEW_VERSION,
            HISTORY_PREVIEW_CACHE_BYTES,
            wire_record,
            |row, record| {
                bytes += wire_len(&record) + 1;
                tail.records.push(record);
                tail.rows.push(row);
                if bytes > SESSION_WINDOW_BYTES {
                    tail.from = row;
                    return false;
                }
                true
            },
        )?;
        if after.is_some() && bytes > SESSION_WINDOW_BYTES {
            return Self::read_cut(read, None, page);
        }
        if after.is_none() {
            tail.records.reverse();
            tail.rows.reverse();
        }
        Ok(Some(tail))
    }

    fn view(&self) -> LogView<'_> {
        LogView {
            records: &self.records,
            from: self.from,
            rows: &self.rows,
            end: self.end,
            covered_end: self.covered_end,
            turn_starts: &self.index.starts,
            turns: self.index.turns,
        }
    }
}

pub(super) struct Hydration {
    live: bool,
    pending: Vec<StoredEvent>,
    replies: Vec<(Option<u64>, Subscription, Option<usize>)>,
    queries: Vec<LogQuery>,
    timeline: Option<(TimelineLoad, usize)>,
}

type LogQuery = Box<dyn FnOnce(Result<&SessionLog, &str>) + Send>;

type ItemQuery<T> = Box<dyn FnOnce(&SessionLog) -> Result<T, ProtocolError> + Send>;

struct LogAnswer<T> {
    query: std::sync::Mutex<Option<ItemQuery<T>>>,
    sender: smol::channel::Sender<Result<T, ProtocolError>>,
}

impl<T> LogAnswer<T> {
    fn answer_log(&self, log: Result<&SessionLog, ProtocolError>) {
        if let Some(query) = self.query.lock().unwrap().take() {
            let _ = self.sender.try_send(log.and_then(query));
        }
    }

    fn complete(&self, result: Result<T, ProtocolError>) {
        if self.query.lock().unwrap().take().is_some() {
            let _ = self.sender.try_send(result);
        }
    }
}

impl AppState {
    pub(super) fn hydrate_log(
        &mut self,
        session_id: &str,
        timeline: Option<TimelineLoad>,
        cx: &mut HostCx,
    ) -> &mut Hydration {
        if !self.log_hydrations.contains_key(session_id) {
            let (snapshot, taken) = smol::channel::bounded(1);
            self.enqueue_store_write(
                StoreWrite::SnapshotLog {
                    id: session_id.to_string(),
                    end: snapshot,
                },
                cx,
            );
            let store = self.store.clone();
            let read_id = session_id.to_string();
            let host_cx = cx.clone();
            HostCx::spawn_detached(cx, async move {
                let read = match taken.recv().await {
                    Ok(Ok(read)) => read,
                    Ok(Err(error)) => {
                        host_cx.enqueue(move |state, cx| {
                            state.finish_hydration(read_id, Err(error), false, cx)
                        });
                        return;
                    }
                    Err(_) => {
                        host_cx.enqueue(move |state, cx| {
                            state.finish_hydration(
                                read_id,
                                Err("the session store writer has stopped".into()),
                                false,
                                cx,
                            )
                        });
                        return;
                    }
                };
                let full_id = read_id.clone();
                let (log, indexed) = host_cx
                    .unblock(move || {
                        let (end, indexed) = (read.end, read.index.is_some());
                        drop(read);
                        let log = store
                            .read_log_until(&full_id, end)
                            .map(SessionLog::new)
                            .map_err(|error| error.to_string());
                        (log, indexed)
                    })
                    .await;
                host_cx.enqueue(move |state, cx| state.finish_hydration(read_id, log, indexed, cx));
            });
            self.log_hydrations.insert(
                session_id.to_string(),
                Hydration {
                    live: false,
                    pending: Vec::new(),
                    replies: Vec::new(),
                    queries: Vec::new(),
                    timeline: None,
                },
            );
        }
        let hydration = self
            .log_hydrations
            .get_mut(session_id)
            .expect("inserted above");
        if let Some(load) = timeline {
            hydration.timeline = Some((load, hydration.pending.len()));
        }
        hydration
    }

    fn finish_hydration(
        &mut self,
        session_id: String,
        log: Result<SessionLog, String>,
        indexed: bool,
        cx: &mut HostCx,
    ) {
        let Some(hydration) = self.log_hydrations.remove(&session_id) else {
            return;
        };
        let mut log = match log {
            Ok(log) => log,
            Err(error) => {
                log::error!("could not read the log of {session_id}: {error}");
                if hydration.timeline.is_some() {
                    self.timeline_loads.remove(&session_id);
                }
                let failure = ServerEvent::SessionHistoryError(tcode_protocol::ProtocolError {
                    code: "history_unavailable".into(),
                    message: format!("could not read the history of {session_id}: {error}"),
                });
                for (request_id, subscription, _) in &hydration.replies {
                    self.reply_with(failure.clone(), *request_id, subscription, cx);
                }
                for query in hydration.queries {
                    query(Err(&error));
                }
                let handoff_waits = self
                    .resident(&session_id)
                    .and_then(|active| active.handoff_message(cx.clock().wall()))
                    .is_some();
                if hydration.timeline.is_some() || handoff_waits {
                    self.report_error(
                        RuntimeError::External(format!(
                            "could not load thread {session_id}: {error}"
                        )),
                        cx,
                    );
                }
                return;
            }
        };
        let retained = self.resident(&session_id).is_some();
        let topic = Topic::SessionEvents {
            session_id: session_id.clone(),
        };
        let live = hydration.live || (indexed && !hydration.replies.is_empty());
        if !live {
            self.reply_from_log(&log, &hydration.replies, cx);
        }
        let timeline = hydration.timeline.filter(|_| retained);
        let fold_at = timeline.as_ref().map(|(_, accepted)| *accepted);
        let mut folded = None;
        for (index, record) in hydration.pending.into_iter().enumerate() {
            if fold_at == Some(index) {
                folded = Some((log.end(), log.fold().clone()));
            }
            if !live {
                self.emit_domain(
                    topic.clone(),
                    ServerEvent::SessionEvent(wire_record(&record).into_owned()),
                    cx,
                );
            }
            log.push(record);
        }
        if live {
            self.reply_from_log(&log, &hydration.replies, cx);
        }
        for query in hydration.queries {
            query(Ok(&log));
        }
        if !retained {
            return;
        }
        let folded = timeline.map(|(load, _)| {
            let (cursor, fold) = folded.unwrap_or_else(|| (log.end(), log.fold().clone()));
            (load, cursor, fold)
        });
        self.event_records.insert(session_id.clone(), log);
        if let Some((load, cursor, fold)) = folded {
            self.fold_timeline(session_id.clone(), load, cursor, fold, cx);
        }
        if self
            .resident(&session_id)
            .and_then(|active| active.handoff_message(cx.clock().wall()))
            .is_some()
            && self.dispatch_next_queued(&session_id, cx).is_err()
        {
            self.report_error(RuntimeError::ProcessGone, cx);
        }
    }

    fn reply_from_log(
        &self,
        log: &SessionLog,
        replies: &[(Option<u64>, Subscription, Option<usize>)],
        cx: &mut HostCx,
    ) {
        for (request_id, subscription, line_limit) in replies {
            self.reply_with(
                log.events_window(subscription, *line_limit),
                *request_id,
                subscription,
                cx,
            );
        }
    }

    fn reply_with(
        &self,
        window: ServerEvent,
        request_id: Option<u64>,
        subscription: &Subscription,
        cx: &mut HostCx,
    ) {
        if self.subscriptions.contains(&subscription.topic) {
            cx.emit(HostEvent::Domain(EventEnvelope {
                request_id,
                topic: subscription.topic.clone(),
                event: window,
            }));
        }
        if let Some(id) = request_id {
            cx.send_message(HostMessage::Ack {
                id,
                result: Ok(CommandResponse::Unit),
            });
        }
    }

    fn read_bounded<T: Send + 'static>(
        &mut self,
        session_id: &str,
        read: impl FnOnce(&LogRead) -> std::io::Result<Option<T>> + Send + 'static,
        finish: impl FnOnce(&mut Self, &mut HostCx, Option<T>, usize) + Send + 'static,
        cx: &mut HostCx,
    ) {
        let accepted = self.hydrate_log(session_id, None, cx).pending.len();
        let (snapshot, taken) = smol::channel::bounded(1);
        self.enqueue_store_write(
            StoreWrite::SnapshotLog {
                id: session_id.to_owned(),
                end: snapshot,
            },
            cx,
        );
        let host_cx = cx.clone();
        HostCx::spawn_detached(cx, async move {
            let (result, publication) = host_cx
                .unblock(move || {
                    let read_cut = taken.recv_blocking().ok().and_then(Result::ok)?;
                    let result = read(&read_cut)
                        .inspect_err(|error| log::warn!("bounded history read: {error}"))
                        .ok()
                        .flatten();
                    Some((result, read_cut.take_publication()))
                })
                .await
                .map_or((None, None), |(result, publication)| {
                    (result, Some(publication))
                });
            host_cx.enqueue(move |state, cx| finish(state, cx, result, accepted));
            if let Some(publication) = publication {
                host_cx
                    .unblock(move || {
                        if let Err(error) = publication.publish() {
                            log::warn!("could not publish history previews: {error}");
                        }
                    })
                    .await;
            }
        });
    }

    pub(crate) fn reply_to_subscription(
        &mut self,
        request_id: Option<u64>,
        subscription: Subscription,
        line_limit: Option<usize>,
        cx: &mut HostCx,
    ) {
        if let Topic::CommandOutput { .. } = &subscription.topic {
            self.reply_command_output(request_id, subscription.topic, cx);
            return;
        }
        if let Topic::SessionEvents { session_id } = &subscription.topic {
            if let Some(log) = self.event_records.get(session_id) {
                self.reply_with(
                    log.events_window(&subscription, line_limit),
                    request_id,
                    &subscription,
                    cx,
                );
                return;
            }
            let session_id = session_id.clone();
            let after = subscription.after;
            self.hydrate_log(&session_id, None, cx).replies.push((
                request_id,
                subscription.clone(),
                line_limit,
            ));
            let read_id = session_id.clone();
            self.read_bounded(
                &read_id,
                move |read| Tail::read_cut(read, after, None),
                move |state, cx, tail, _| {
                    let Some(hydration) = state.log_hydrations.get_mut(&session_id) else {
                        return;
                    };
                    if !hydration
                        .replies
                        .iter()
                        .any(|reply| reply.0 == request_id && reply.1 == subscription)
                    {
                        return;
                    }
                    if let Some(tail) = tail {
                        if !hydration.pending.is_empty() {
                            hydration.live = true;
                            return;
                        }
                        if let Some(position) = hydration
                            .replies
                            .iter()
                            .position(|reply| reply.0 == request_id && reply.1 == subscription)
                        {
                            hydration.replies.remove(position);
                            hydration.live = true;
                            log::debug!(
                                "bounded history for {session_id}: {} records in rows {}..{} of {}, before hydration",
                                tail.records.len(), tail.from, tail.covered_end, tail.end,
                            );
                            state.reply_with(
                                tail.view().events_window(&subscription, line_limit),
                                request_id,
                                &subscription,
                                cx,
                            );
                        }
                    }
                },
                cx,
            );
            return;
        }
        let now_ms = cx.clock().unix_millis();
        if let Some(mut snapshot) = self.subscription_snapshot(&subscription, &cx.principal, now_ms)
        {
            snapshot.request_id = request_id;
            cx.emit(HostEvent::Domain(snapshot));
        }
        if let Some(id) = request_id {
            cx.send_message(HostMessage::Ack {
                id,
                result: Ok(CommandResponse::Unit),
            });
        }
    }

    pub(super) fn hold_record(&mut self, session_id: &str, record: StoredEvent, cx: &mut HostCx) {
        let hydration = self.hydrate_log(session_id, None, cx);
        let live = hydration.live;
        let wire = live.then(|| wire_record(&record).into_owned());
        hydration.pending.push(record);
        if let Some(wire) = wire {
            self.emit_domain(
                Topic::SessionEvents {
                    session_id: session_id.to_string(),
                },
                ServerEvent::SessionEvent(wire),
                cx,
            );
        }
    }

    fn query_session_log<T: Send + 'static>(
        &mut self,
        session_id: &str,
        query: impl FnOnce(&SessionLog) -> Result<T, ProtocolError> + Send + 'static,
        cx: &mut HostCx,
    ) -> (
        std::sync::Arc<LogAnswer<T>>,
        HostTask<Result<T, ProtocolError>>,
    ) {
        let (sender, answered) = smol::channel::bounded(1);
        let answer = std::sync::Arc::new(LogAnswer {
            query: std::sync::Mutex::new(Some(Box::new(query))),
            sender,
        });
        if let Some(log) = self.event_records.get(session_id) {
            answer.answer_log(Ok(log));
        } else {
            let pending = answer.clone();
            let read_id = session_id.to_owned();
            self.hydrate_log(session_id, None, cx)
                .queries
                .push(Box::new(move |log| {
                    pending.answer_log(log.map_err(|error| ProtocolError {
                        code: "history_unavailable".into(),
                        message: format!("could not read the history of {read_id}: {error}"),
                    }));
                }));
        }
        let task = cx.spawn_background(async move {
            answered.recv().await.unwrap_or_else(|_| {
                Err(ProtocolError::new(
                    "host_stopped",
                    "host stopped during history read",
                ))
            })
        });
        (answer, task)
    }

    pub(crate) fn thread_messages(
        &mut self,
        session_id: &str,
        query: String,
        cx: &mut HostCx,
    ) -> HostTask<Result<QueryResponse, ProtocolError>> {
        use tcode_core::session::{MessageOrigin, SteeringStatus, user_content};

        let legacy = MessageOrigin::legacy(
            self.find_meta(session_id)
                .is_some_and(|meta| meta.parent_session_id.is_some()),
        );
        let (_, task) = self.query_session_log(
            session_id,
            move |log| {
                let mut origins = HashMap::new();
                for record in log.records() {
                    if let Some(origin) = record.origin
                        && let Some(id) = record.user_entry_id()
                    {
                        origins.entry(id).or_insert(origin);
                    }
                }
                Ok(log
                    .fold()
                    .entries
                    .iter()
                    .filter(|entry| {
                        let Some((_, steering, _)) = user_content(&entry.content) else {
                            return false;
                        };
                        steering != Some(SteeringStatus::Pending)
                            && (matches!(
                                entry.content,
                                tcode_core::session::EntryContent::Feedback { .. }
                            ) || origins.get(entry.id.as_str()).copied().unwrap_or(legacy)
                                == MessageOrigin::Human)
                    })
                    .cloned()
                    .collect::<Vec<_>>())
            },
            cx,
        );
        cx.spawn_background(async move {
            let query = query.trim();
            let messages = task
                .await?
                .iter()
                .filter_map(|entry| {
                    let (text, _, files) = user_content(&entry.content)?;
                    tcode_core::notice::host_notice(text)
                        .is_none()
                        .then_some((entry, text, files))
                })
                .enumerate()
                .filter_map(|(i, (entry, text, files))| {
                    let text = if query.is_empty() {
                        tcode_core::turn_marks::message_preview(text)
                    } else {
                        tcode_services::session_search::match_snippet(text, query, 32)?
                    };
                    Some(tcode_protocol::MessageMark {
                        number: i + 1,
                        turn: entry.turn,
                        entry_id: entry.id.clone(),
                        ts: entry.ts,
                        text,
                        attachments: files.len(),
                    })
                })
                .collect();
            Ok(QueryResponse::ThreadMessages(messages))
        })
    }

    pub(crate) fn session_history_page(
        &mut self,
        session_id: &str,
        before: u64,
        limit: u32,
        line_limit: Option<usize>,
        cx: &mut HostCx,
    ) -> HostTask<Result<QueryResponse, tcode_protocol::ProtocolError>> {
        let resident = self.event_records.contains_key(session_id);
        let (answer, task) = self.query_session_log(
            session_id,
            move |log| Ok(log.history_page(before, limit, line_limit)),
            cx,
        );
        if resident {
            return task;
        }
        self.read_bounded(
            session_id,
            move |read| Tail::read_cut(read, None, Some((before, limit))),
            move |_, _, tail, _| {
                if let Some(tail) = tail.filter(|tail| before <= tail.end) {
                    answer.complete(Ok(tail.view().history_page(before, limit, line_limit)));
                }
            },
            cx,
        );
        task
    }

    pub(super) fn session_record(
        &mut self,
        session_id: &str,
        row: u64,
        cx: &mut HostCx,
    ) -> HostTask<Result<StoredEvent, ProtocolError>> {
        self.query_session_log(session_id, move |log| log.record(row), cx)
            .1
    }

    pub(super) fn query_item<T: Send + 'static>(
        &mut self,
        session_id: &str,
        item_id: String,
        query: impl FnOnce(&SessionLog) -> Result<T, ProtocolError> + Send + 'static,
        cx: &mut HostCx,
    ) -> HostTask<Result<T, ProtocolError>> {
        let resident = self.event_records.contains_key(session_id);
        let (answer, task) = self.query_session_log(session_id, query, cx);
        if resident {
            return task;
        }
        let read_id = session_id.to_owned();
        let addressed_id = item_id.clone();
        self.read_bounded(
            session_id,
            move |read| read.read_item(&item_id).map(|log| log.map(SessionLog::new)),
            move |state, _, log, accepted| {
                if accepted > 0 {
                    return;
                }
                let suffix = state
                    .log_hydrations
                    .get(&read_id)
                    .map(|hydration| &hydration.pending[accepted..])
                    .unwrap_or_default();
                if suffix.iter().any(|record| {
                    record.item_id() == Some(addressed_id.as_str())
                        || matches!(record.event, AgentEvent::RewindCompleted { .. })
                }) {
                    return;
                }
                if let Some(log) = log {
                    answer.answer_log(Ok(&log));
                }
            },
            cx,
        );
        task
    }

    pub(crate) fn item_image(
        &mut self,
        session_id: &str,
        item_id: String,
        image_index: usize,
        max_bytes: Option<u64>,
        cx: &mut HostCx,
    ) -> HostTask<Result<QueryResponse, ProtocolError>> {
        let read = self.query_item(
            session_id,
            item_id.clone(),
            move |log| log.item_image(&item_id, image_index, max_bytes),
            cx,
        );
        decode_image_read(read, cx)
    }

    pub(crate) fn image_preview(
        &self,
        path: std::path::PathBuf,
        pixels: u32,
        cover: bool,
        cx: &HostCx,
    ) -> HostTask<Result<QueryResponse, ProtocolError>> {
        let data_dir = self.store.root().clone();
        let task = cx
            .unblock(move || tcode_services::image_previews::read(&path, pixels, cover, &data_dir));
        cx.spawn_background(async move {
            task.await
                .map(QueryResponse::FileBytes)
                .map_err(|error| ProtocolError::new("preview_unavailable", error.to_string()))
        })
    }

    pub(crate) fn item_image_preview(
        &mut self,
        session_id: &str,
        item_id: String,
        image_index: usize,
        width: u32,
        height: u32,
        cx: &mut HostCx,
    ) -> HostTask<Result<QueryResponse, ProtocolError>> {
        let data_dir = self.store.root().clone();
        let read = self.query_item(
            session_id,
            item_id.clone(),
            move |log| {
                let image = log.image_attachment(&item_id, image_index)?;
                tcode_services::image_bytes::ImageRead::preview(
                    &image.data_base64,
                    width,
                    height,
                    &data_dir,
                )
                .map_err(image_read_error)
            },
            cx,
        );
        decode_image_read(read, cx)
    }

    pub(crate) fn item_output(
        &mut self,
        session_id: &str,
        item_id: String,
        line_limit: Option<usize>,
        cx: &mut HostCx,
    ) -> HostTask<Result<QueryResponse, tcode_protocol::ProtocolError>> {
        let read_id = session_id.to_string();
        let scoped = matches!(cx.principal, tcode_protocol::Principal::Space { .. });
        self.query_item(
            session_id,
            item_id.clone(),
            move |log| {
                log.item_output(&read_id, &item_id)
                    .map_err(|error| {
                        if scoped && error.code == "unknown_item_output" {
                            ProtocolError::out_of_scope("item is outside this session")
                        } else {
                            error
                        }
                    })
                    .and_then(|response| whole_output_reply(response, line_limit))
            },
            cx,
        )
    }

    pub(crate) fn stored_command_output(
        &mut self,
        session_id: &str,
        item_id: String,
        cx: &mut HostCx,
    ) -> HostTask<Result<String, ProtocolError>> {
        let scoped = matches!(cx.principal, tcode_protocol::Principal::Space { .. });
        let read_id = session_id.to_owned();
        self.query_item(
            session_id,
            item_id.clone(),
            move |log| {
                log.fold
                    .entries
                    .iter()
                    .rev()
                    .find(|entry| entry.id == item_id)
                    .and_then(|entry| match &entry.content {
                        EntryContent::Item(ItemContent::CommandExecution { output, .. }) => {
                            Some(output.clone())
                        }
                        _ => None,
                    })
                    .ok_or_else(|| {
                        if scoped {
                            ProtocolError::out_of_scope("item is outside this session")
                        } else {
                            ProtocolError {
                                code: "unknown_stored_output".into(),
                                message: format!("no stored command output {item_id} in {read_id}"),
                            }
                        }
                    })
            },
            cx,
        )
    }

    pub(super) fn release_stale_session_logs(&mut self, cx: &mut HostCx) {
        let stale: Vec<(String, u64)> = self
            .event_records
            .iter()
            .filter(|(id, log)| log.release_barrier.is_none() && self.resident(id).is_none())
            .map(|(id, log)| (id.clone(), log.end()))
            .collect();
        for (session_id, flushed) in stale {
            self.event_records
                .get_mut(&session_id)
                .expect("stale log collected above")
                .release_barrier = Some(flushed);
            let (completion, completed) = smol::channel::bounded(1);
            self.enqueue_store_write(StoreWrite::Flush(completion), cx);
            let host_cx = cx.clone();
            HostCx::spawn_detached(cx, async move {
                let flushed_ok =
                    crate::host::await_barrier(completed, "the session store writer has stopped")
                        .await;
                host_cx.enqueue(move |state, cx| {
                    let Some(log) = state.event_records.get_mut(&session_id) else {
                        return;
                    };
                    if let Err(error) = flushed_ok {
                        log::warn!("keeping the in-memory history of {session_id}: {error}");
                        return;
                    }
                    log.release_barrier = None;
                    let appended_since = log.end() != flushed;
                    if state.resident(&session_id).is_some() {
                        return;
                    }
                    if appended_since {
                        state.release_stale_session_logs(cx);
                    } else {
                        state.event_records.remove(&session_id);
                    }
                });
            });
        }
    }
}

fn image_read_error(error: std::io::Error) -> ProtocolError {
    ProtocolError {
        code: if error.kind() == std::io::ErrorKind::FileTooLarge {
            "file_too_large"
        } else {
            "invalid_image"
        }
        .into(),
        message: error.to_string(),
    }
}

fn decode_image_read(
    read: HostTask<Result<tcode_services::image_bytes::ImageRead, ProtocolError>>,
    cx: &mut HostCx,
) -> HostTask<Result<QueryResponse, ProtocolError>> {
    let host_cx = cx.clone();
    cx.spawn_background(async move {
        let read = read.await?;
        host_cx
            .unblock(move || read.read())
            .await
            .map_err(image_read_error)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_cursor_whose_rest_overflows_a_reply_gets_the_tail_cold_or_resident() {
        let root = std::env::temp_dir().join(format!("cold-cursor-{}", uuid::Uuid::new_v4()));
        let store = SessionStore::open_at(root.clone()).unwrap();
        let oversized = serde_json::to_string(&AgentEvent::Warning {
            message: "x".repeat(SESSION_WINDOW_BYTES + 1),
        })
        .unwrap();
        let fixture = format!(
            "{oversized}\n\n{{\"type\":\"delta\",\"item_id\":\"answer\",\"kind\":\"assistant_text\",\"text\":\"a\"}}\n{{\"type\":\"delta\",\"item_id\":\"answer\",\"kind\":\"assistant_text\",\"text\":\"b\"}}\n{{\"type\":\"warning\",\"message\":\"last\"}}\n"
        );
        store
            .apply(&[tcode_services::store::Mutation::replace_event_log(
                "thread",
                fixture.into_bytes(),
            )])
            .unwrap();
        let mut meta = SessionMeta::new(ProviderKind::Codex, root.clone(), None);
        meta.id = "thread".into();
        store.upsert_meta(&meta).unwrap();
        store.backfill_thread_activity(&["thread".into()]).unwrap();
        let cut = store.snapshot_log("thread").unwrap();
        let mut subscription = Subscription {
            topic: Topic::SessionEvents {
                session_id: "thread".into(),
            },
            after: Some(0),
            known_index: None,
        };
        let resident = SessionLog::new(store.read_log("thread").unwrap());
        let cold = Tail::read_cut(&cut, subscription.after, None)
            .unwrap()
            .unwrap()
            .view()
            .events_window(&subscription, None);
        assert_eq!(cold, resident.events_window(&subscription, None));
        let ServerEvent::SessionSnapshot {
            from,
            end,
            total,
            total_turns,
            records,
            ..
        } = cold
        else {
            panic!("snapshot");
        };
        assert!(from > 0, "the tail, not the continuation");
        assert_eq!(end, total);
        assert_eq!(records.len(), 2);
        assert!(matches!(&records[0].event, AgentEvent::Delta { text, .. } if text == "ab"));
        assert!(matches!(&records[1].event, AgentEvent::Warning { message } if message == "last"));
        subscription.after = Some(from);
        assert_eq!(
            resident.events_window(&subscription, None),
            ServerEvent::SessionSnapshot {
                from,
                end,
                records,
                total,
                total_turns,
                truncated: false,
            },
            "a cursor whose rest fits one reply continues"
        );
        drop(cut);
        store.close().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }
}
