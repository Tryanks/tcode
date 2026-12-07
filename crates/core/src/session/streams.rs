use std::collections::HashMap;

use agent::{AgentEvent, ItemContent};

use super::{EntryContent, Timeline};

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SupersededStream<K> {
    pub delete: Vec<K>,
    pub empty: Option<K>,
}

#[derive(Debug, Clone)]
pub struct ItemStreams<K> {
    turn: (usize, Option<usize>),
    entries: usize,
    items: HashMap<String, Stream<K>>,
    last_delta: Option<(String, u64)>,
}

impl<K> Default for ItemStreams<K> {
    fn default() -> Self {
        Self {
            turn: (0, None),
            entries: 0,
            items: HashMap::new(),
            last_delta: None,
        }
    }
}

#[derive(Debug, Clone)]
enum Stream<K> {
    Following(Box<Following<K>>),
    Settled,
}

#[derive(Debug, Clone)]
struct Following<K> {
    with: Timeline,
    without: Timeline,
    deltas: Vec<K>,
    creator: Option<K>,
    clock_moved: bool,
}

impl<K> ItemStreams<K> {
    pub fn follow(
        &mut self,
        fold: &mut Timeline,
        ts: Option<u64>,
        event: &AgentEvent,
        key: K,
    ) -> Option<SupersededStream<K>> {
        let created = fold.entries.len() == self.entries + 1;
        self.entries = fold.entries.len();
        let turn = (fold.turns.len(), fold.boundaries.current());
        if turn != self.turn {
            self.turn = turn;
            self.items.clear();
        }
        if let Some((item, delta_ts)) = self.last_delta.take()
            && (ts.is_none_or(|ts| ts < delta_ts)
                || matches!(event, AgentEvent::TurnCompleted { .. }))
            && let Some(Stream::Following(stream)) = self.items.get_mut(&item)
        {
            stream.clock_moved = true;
        }
        let item = match event {
            AgentEvent::ItemStarted(item)
            | AgentEvent::ItemUpdated(item)
            | AgentEvent::ItemCompleted(item)
                if item.parent_item_id.is_none() =>
            {
                &item.id
            }
            AgentEvent::Delta { item_id, .. } | AgentEvent::ItemBackgrounded { item_id, .. } => {
                item_id
            }
            _ => return None,
        };
        if let AgentEvent::Delta { .. } = event
            && let Some(ts) = ts
        {
            self.last_delta = Some((item.clone(), ts));
        }
        let stream = match self.items.get_mut(item) {
            Some(Stream::Settled) => return None,
            Some(Stream::Following(stream)) => stream,
            None => {
                let creates = created
                    && fold.first_entry(item) == Some(fold.entries.len() - 1)
                    && !matches!(event, AgentEvent::ItemCompleted(_));
                if !creates {
                    if fold.first_entry(item).is_some() {
                        self.items.insert(item.clone(), Stream::Settled);
                    }
                    return None;
                }
                let mut stream = Following {
                    with: Timeline::default(),
                    without: Timeline::default(),
                    deltas: Vec::new(),
                    creator: None,
                    clock_moved: false,
                };
                stream.with.apply_at(ts, event);
                match event {
                    AgentEvent::Delta { item_id, kind, .. } => {
                        stream.without.apply_at(
                            ts,
                            &AgentEvent::Delta {
                                item_id: item_id.clone(),
                                kind: *kind,
                                text: String::new(),
                            },
                        );
                        stream.creator = Some(key);
                    }
                    _ => {
                        stream.without.apply_at(ts, event);
                    }
                }
                self.items
                    .insert(item.clone(), Stream::Following(Box::new(stream)));
                return None;
            }
        };
        match event {
            AgentEvent::Delta { .. } => {
                stream.with.apply_at(ts, event);
                stream.deltas.push(key);
                None
            }
            AgentEvent::ItemCompleted(completed) => {
                let streamed = stream
                    .with
                    .entries
                    .first()
                    .and_then(|entry| streamed_text(&entry.content))
                    .map(str::to_owned);
                stream.with.apply_at(ts, event);
                stream.without.apply_at(ts, event);
                let covered = matches!(
                    (completed_text(&completed.content), streamed),
                    (Some(text), Some(streamed)) if !text.is_empty() && text.starts_with(&streamed)
                );
                let superseded = covered
                    && !stream.clock_moved
                    && stream.with == stream.without
                    && (!stream.deltas.is_empty() || stream.creator.is_some());
                let Some(Stream::Following(stream)) =
                    self.items.insert(item.clone(), Stream::Settled)
                else {
                    return None;
                };
                superseded.then(|| SupersededStream {
                    delete: stream.deltas,
                    empty: stream.creator,
                })
            }
            _ => {
                stream.with.apply_at(ts, event);
                stream.without.apply_at(ts, event);
                None
            }
        }
    }
}

fn streamed_text(content: &EntryContent) -> Option<&str> {
    match content {
        EntryContent::Item(item) => completed_text(item),
        _ => None,
    }
}

fn completed_text(content: &ItemContent) -> Option<&str> {
    match content {
        ItemContent::AssistantMessage { text, .. } | ItemContent::Reasoning { text } => Some(text),
        ItemContent::Plan { markdown } => Some(markdown),
        ItemContent::CommandExecution { output, .. } => Some(output),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::session::StoredEvent;
    use crate::test_support::stored as at;
    use agent::test_support::{ev, item};
    use agent::{DeltaKind, ItemStatus, ThreadItem};

    fn cmd(output: &str, status: ItemStatus) -> ItemContent {
        ItemContent::CommandExecution {
            command: "cargo test".into(),
            input: Vec::new(),
            output: output.into(),
            exit_code: (status == ItemStatus::Completed).then_some(0),
            status,
        }
    }

    fn superseded(records: &[StoredEvent]) -> (Vec<StoredEvent>, usize) {
        let mut fold = Timeline::default();
        let mut streams = ItemStreams::default();
        let (mut delete, mut empty) = (Vec::new(), Vec::new());
        for (i, r) in records.iter().enumerate() {
            fold.apply_stored(r);
            if let Some(found) = streams.follow(&mut fold, r.ts, &r.event, i) {
                delete.extend(found.delete);
                empty.extend(found.empty);
            }
        }
        let removed = delete.len();
        let kept = records
            .iter()
            .enumerate()
            .filter(|(i, _)| !delete.contains(i))
            .map(|(i, r)| {
                let mut r = r.clone();
                if empty.contains(&i)
                    && let AgentEvent::Delta { text, .. } = &mut r.event
                {
                    text.clear();
                }
                r
            })
            .collect();
        (kept, removed)
    }

    #[test]
    fn only_deltas_a_completion_covers_are_superseded_and_the_fold_never_changes() {
        let st = |ts, id: &str, c| at(ts, ev::started(ThreadItem::new(id, c)));
        let done = |ts, id: &str, c| at(ts, ev::completed(ThreadItem::new(id, c)));
        let msg = |ts, id: &str, text| at(ts, ev::assistant(id, text));
        let dt = |ts, id, kind, text| at(ts, ev::delta(id, kind, text));
        let (a64, b64) = ("a".repeat(64), "b".repeat(64));
        let cases: Vec<(&str, Vec<StoredEvent>, usize)> = vec![
            (
                "Claude text verbatim",
                vec![
                    at(1, ev::turn_started("t1")),
                    dt(2, "a", DeltaKind::AssistantText, "Hel"),
                    dt(3, "a", DeltaKind::AssistantText, "lo"),
                    dt(4, "a", DeltaKind::AssistantText, " world"),
                    msg(5, "a", "Hello world"),
                    at(6, ev::turn_done("t1")),
                ],
                2,
            ),
            (
                "command completion extends stream",
                vec![
                    at(1, ev::turn_started("t1")),
                    st(2, "c", cmd("", ItemStatus::InProgress)),
                    dt(3, "c", DeltaKind::CommandOutput, "line 1\n"),
                    dt(4, "c", DeltaKind::CommandOutput, "line 2\n"),
                    done(5, "c", cmd("line 1\nline 2\nok\n", ItemStatus::Completed)),
                ],
                2,
            ),
            (
                "Codex truncated output",
                vec![
                    at(1, ev::turn_started("t1")),
                    st(2, "c", cmd("", ItemStatus::InProgress)),
                    dt(3, "c", DeltaKind::CommandOutput, &a64),
                    dt(4, "c", DeltaKind::CommandOutput, &b64),
                    done(
                        5,
                        "c",
                        cmd("aaaa… 120 bytes omitted …bbbb", ItemStatus::Completed),
                    ),
                ],
                0,
            ),
            (
                "lossy chunk decode",
                vec![
                    at(1, ev::turn_started("t1")),
                    dt(2, "c", DeltaKind::CommandOutput, "caf\u{FFFD}"),
                    dt(3, "c", DeltaKind::CommandOutput, "\u{FFFD}\n"),
                    done(4, "c", cmd("café\n", ItemStatus::Completed)),
                ],
                0,
            ),
            (
                "Codex reasoning joined",
                vec![
                    at(1, ev::turn_started("t1")),
                    dt(2, "r", DeltaKind::ReasoningText, "Plan"),
                    dt(3, "r", DeltaKind::ReasoningText, "Do it"),
                    at(4, ev::completed(item::reasoning("r", "Plan\nDo it"))),
                ],
                0,
            ),
            (
                "empty completion keeps stream",
                vec![
                    at(1, ev::turn_started("t1")),
                    dt(2, "a", DeltaKind::AssistantText, "kept"),
                    dt(3, "a", DeltaKind::AssistantText, " too"),
                    msg(4, "a", ""),
                ],
                0,
            ),
            (
                "redacted thinking never completes",
                vec![
                    at(1, ev::turn_started("t1")),
                    dt(2, "r", DeltaKind::ReasoningText, "secret"),
                    dt(3, "r", DeltaKind::ReasoningText, " more"),
                    at(4, ev::turn_done("t1")),
                ],
                0,
            ),
            (
                "reused id earlier turn",
                vec![
                    at(1, ev::turn_started("t1")),
                    msg(2, "msg-1", "first turn"),
                    at(3, ev::turn_done("t1")),
                    at(4, ev::turn_started("t2")),
                    dt(5, "msg-1", DeltaKind::AssistantText, "second"),
                    dt(6, "msg-1", DeltaKind::AssistantText, " turn"),
                    msg(7, "msg-1", "second turn"),
                ],
                0,
            ),
            (
                "delta stamped after record",
                vec![
                    at(1, ev::turn_started("t1")),
                    st(2, "c", cmd("", ItemStatus::InProgress)),
                    dt(9, "c", DeltaKind::CommandOutput, "out"),
                    done(5, "c", cmd("out", ItemStatus::Completed)),
                    at(6, ev::turn_done("t1")),
                ],
                0,
            ),
            (
                "stream completed after turn",
                vec![
                    at(1, ev::turn_started("t1")),
                    dt(2, "a", DeltaKind::AssistantText, "late"),
                    dt(3, "a", DeltaKind::AssistantText, " text"),
                    at(4, ev::turn_done("t1")),
                    msg(5, "a", "late text"),
                ],
                0,
            ),
            (
                "two streams interleaved",
                vec![
                    at(1, ev::turn_started("t1")),
                    dt(2, "r", DeltaKind::ReasoningText, "think"),
                    dt(3, "a", DeltaKind::AssistantText, "an"),
                    dt(4, "r", DeltaKind::ReasoningText, "ing"),
                    dt(5, "a", DeltaKind::AssistantText, "swer"),
                    at(6, ev::completed(item::reasoning("r", "thinking"))),
                    msg(7, "a", "answer"),
                ],
                2,
            ),
        ];
        for (name, records, removed) in cases {
            let (kept, actual) = superseded(&records);
            assert_eq!(actual, removed, "{name}");
            assert_eq!(
                Timeline::fold_stored(&kept),
                Timeline::fold_stored(&records),
                "{name}"
            );
        }
    }
}
