use agent::{ItemContent, TurnStatus};

use crate::session::{EntryContent, Timeline};

const HEAD_CHARS: usize = 200;

crate::serde_types! {
    pub struct TurnMark @default @eq {
        turn: usize,
        message: String,
        ? started_at: Option<u64>,
        ? ended_at: Option<u64>,
        ? status: Option<TurnStatus>,
        ? running: bool,
        ? work: u32,
    }
}

impl TurnMark {
    pub fn elapsed_ms(&self) -> Option<u64> {
        Some(self.ended_at?.saturating_sub(self.started_at?))
    }
}

pub fn message_preview(text: &str) -> String {
    let collapsed = text.split_whitespace().collect::<Vec<_>>().join(" ");
    match collapsed.char_indices().nth(HEAD_CHARS) {
        Some((cut, _)) => format!("{}…", collapsed[..cut].trim_end()),
        None => collapsed,
    }
}

pub fn turn_marks(timeline: &Timeline) -> Vec<TurnMark> {
    let mut marks: Vec<Option<TurnMark>> = vec![None; timeline.turns.len()];
    let mut work = vec![0u32; timeline.turns.len()];
    for entry in &timeline.entries {
        let Some(meta) = timeline.turns.get(entry.turn) else {
            continue;
        };
        match &entry.content {
            EntryContent::Item(ItemContent::UserMessage { text, .. }) => {
                marks[entry.turn].get_or_insert_with(|| TurnMark {
                    turn: entry.turn,
                    message: message_preview(text),
                    started_at: meta.start_ts,
                    ended_at: meta.end_ts,
                    status: meta.status,
                    running: meta.running,
                    work: 0,
                });
            }
            EntryContent::Item(
                ItemContent::CommandExecution { .. }
                | ItemContent::FileChange { .. }
                | ItemContent::ToolCall { .. }
                | ItemContent::Subagent { .. }
                | ItemContent::ImageRead { .. }
                | ItemContent::WebSearch { .. }
                | ItemContent::Other { .. },
            ) => work[entry.turn] += 1,
            _ => {}
        }
    }
    marks
        .into_iter()
        .flatten()
        .map(|mut mark| {
            mark.work = work[mark.turn];
            mark
        })
        .collect()
}
