//! Full-text search over persisted session event logs.
//!
//! Each thread's searchable entries are extracted from its folded log once and
//! kept in the store with the identity of that log: a search folds only the
//! threads whose log changed since, and reads stored text for the rest.

use std::collections::HashMap;
use std::sync::Mutex;

use agent::ItemContent;
use serde::{Deserialize, Serialize};
use tcode_core::project::SessionMeta;
use tcode_core::session::EntryContent;
use tcode_protocol::{SessionContentHits, SessionSearchHit};

use crate::store::{EventLog, IndexedEntry, SearchMatch, SessionStore};
use crate::thread_index::IndexedLog;

/// The rules entries are extracted by. A change to them, or to what the fold
/// settles an entry to show, must change this so every thread is extracted
/// again.
const EXTRACTION_VERSION: u32 = 7;

/// The kind of entry a search hit comes from, as a filter names it.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SearchKind {
    UserMessage,
    AssistantMessage,
    ToolCall,
    CommandExecution,
    FileChange,
    Steer,
    Other,
}

impl SearchKind {
    /// The kind's stored and wire name, as serde writes it.
    fn name(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|name| name.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    /// A stored name; one this build does not know reads as `Other`.
    fn parse(name: &str) -> Self {
        use serde::de::IntoDeserializer;
        let name: serde::de::value::StrDeserializer<'_, serde::de::value::Error> =
            name.into_deserializer();
        Self::deserialize(name).unwrap_or(Self::Other)
    }
}

/// One final, folded timeline entry that contributes to content search.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchableEntry {
    pub entry_id: String,
    pub position: u64,
    pub turn: usize,
    pub kind: SearchKind,
    pub text: String,
}

/// What a scoped search is narrowed to and which page of it is wanted.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchFilter {
    pub kinds: Option<Vec<SearchKind>>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub hit: SessionSearchHit,
    /// The log row that first recorded the entry: the hit's anchor.
    pub position: u64,
    pub kind: SearchKind,
}

/// The requested page of hits and the counts over every hit the filter
/// admits, so a caller sees where matches cluster before paging.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub hits: Vec<SearchHit>,
    /// Every thread with a hit, in the order searched.
    pub threads: Vec<ThreadHits>,
    pub total: usize,
    /// A thread that could not be searched, and why, one per entry.
    pub unreadable: Vec<String>,
}

/// How many hits one thread holds, and in which of its turns.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadHits {
    pub thread_id: String,
    pub hits: usize,
    /// (turn, hits in that turn), in the thread's order.
    pub turns: Vec<(usize, usize)>,
}

fn unreadable_session(meta: &SessionMeta, error: &std::io::Error) -> String {
    format!("{} ({}): {error}", meta.title, meta.id)
}

/// Content search over one [`SessionStore`].
pub struct SessionSearch {
    store: SessionStore,
    /// The store's event generation of each thread whose entries were last
    /// found current, so a search compares a log's stored identity once per
    /// change to it in this process rather than on every query.
    verified: Mutex<HashMap<String, u64>>,
}

impl SessionSearch {
    pub fn new(store: SessionStore) -> Self {
        Self {
            store,
            verified: Mutex::default(),
        }
    }

    /// Search sessions in the supplied order, returning at most `limit` hits,
    /// whether more matched, and every thread that could not be searched.
    /// Empty and whitespace-only queries intentionally return no content hits.
    pub fn search(
        &self,
        sessions: &[SessionMeta],
        query: &str,
        limit: usize,
    ) -> SessionContentHits {
        let mut answer = SessionContentHits::default();
        let query = query.trim();
        if query.is_empty() || limit == 0 {
            return answer;
        }
        let folded = query.to_lowercase();
        let hits = &mut answer.hits;
        // One hit past `limit` says that more matched; it is not returned.
        for meta in sessions {
            if let Err(error) = self.refresh(&meta.id) {
                answer.unreadable.push(unreadable_session(meta, &error));
                continue;
            }
            let visited = self
                .store
                .visit_search_matches(&meta.id, &folded, |matched| {
                    if let Some(snippet) = match_snippet(matched.text, query, 140) {
                        hits.push(protocol_hit(meta, &matched, snippet));
                    }
                    hits.len() <= limit
                });
            if let Err(error) = visited {
                answer.unreadable.push(unreadable_session(meta, &error));
            }
            if hits.len() > limit {
                break;
            }
        }
        answer.truncated = answer.hits.len() > limit;
        answer.hits.truncate(limit);
        answer
    }

    /// [`SessionSearch::search`] narrowed by `filter`, counting every hit it
    /// admits and returning the page `filter` asks for.
    pub fn search_filtered(
        &self,
        sessions: &[SessionMeta],
        query: &str,
        filter: &SearchFilter,
    ) -> SearchResults {
        let mut results = SearchResults::default();
        let query = query.trim();
        if query.is_empty() {
            return results;
        }
        let folded = query.to_lowercase();
        for meta in sessions {
            if let Err(error) = self.refresh(&meta.id) {
                results.unreadable.push(unreadable_session(meta, &error));
                continue;
            }
            let mut thread = ThreadHits {
                thread_id: meta.id.clone(),
                ..ThreadHits::default()
            };
            // Where each of this thread's turns sits in `thread.turns`.
            let mut turn_rows: HashMap<usize, usize> = HashMap::new();
            let visited = self
                .store
                .visit_search_matches(&meta.id, &folded, |matched| {
                    let kind = SearchKind::parse(matched.kind);
                    if filter
                        .kinds
                        .as_ref()
                        .is_some_and(|kinds| !kinds.contains(&kind))
                    {
                        return true;
                    }
                    // A hit past the page is only counted, so it needs no snippet,
                    // only the check a snippet makes that the match begins on a
                    // character; stored text is already collapsed as a snippet's is.
                    let on_page =
                        results.total >= filter.offset && results.hits.len() < filter.limit;
                    let snippet = if on_page {
                        match match_snippet(matched.text, query, 140) {
                            Some(snippet) => Some(snippet),
                            None => return true,
                        }
                    } else if !matched.unicode_folded
                        || case_insensitive_range(matched.text, &folded).is_some()
                    {
                        None
                    } else {
                        return true;
                    };
                    thread.hits += 1;
                    match turn_rows.get(&matched.turn) {
                        Some(&row) => thread.turns[row].1 += 1,
                        None => {
                            turn_rows.insert(matched.turn, thread.turns.len());
                            thread.turns.push((matched.turn, 1));
                        }
                    }
                    results.total += 1;
                    if let Some(snippet) = snippet {
                        results.hits.push(SearchHit {
                            hit: protocol_hit(meta, &matched, snippet),
                            position: matched.position,
                            kind,
                        });
                    }
                    true
                });
            if let Err(error) = visited {
                results.unreadable.push(unreadable_session(meta, &error));
            }
            if thread.hits > 0 {
                results.threads.push(thread);
            }
        }
        results
    }

    /// Extract the entries of each thread in `ids` whose log changed since,
    /// stopping at the first store failure, which a search meets again.
    pub fn index(&self, ids: &[String]) {
        let started = std::time::Instant::now();
        let mut extracted = 0;
        for id in ids {
            match self.refresh(id) {
                Ok(fresh) => extracted += usize::from(fresh),
                Err(error) => {
                    log::warn!("search index of {id}: {error}");
                    return;
                }
            }
        }
        if extracted > 0 {
            log::info!(
                "search index: extracted {extracted} of {} threads in {} ms",
                ids.len(),
                started.elapsed().as_millis()
            );
        }
    }

    /// Extract `id`'s entries again unless they came from its log as it is,
    /// telling whether it did.
    fn refresh(&self, id: &str) -> std::io::Result<bool> {
        let generation = self.store.event_generation(id);
        let verified = |search: &Self| {
            search
                .verified
                .lock()
                .unwrap_or_else(|poisoned| poisoned.into_inner())
                .insert(id.to_owned(), generation);
        };
        if self
            .verified
            .lock()
            .unwrap_or_else(|poisoned| poisoned.into_inner())
            .get(id)
            == Some(&generation)
        {
            return Ok(false);
        }
        if self.store.search_entries_current(id, EXTRACTION_VERSION)? {
            verified(self);
            return Ok(false);
        }
        let source = self.store.search_source(id)?;
        let log = self.store.read_log_until(id, source.end)?;
        let entries = extract_searchable_entries(&log);
        let texts: Vec<String> = entries.iter().map(|entry| collapse(&entry.text)).collect();
        let folded: Vec<String> = texts.iter().map(|text| text.to_lowercase()).collect();
        let kinds: Vec<String> = entries.iter().map(|entry| entry.kind.name()).collect();
        self.store.replace_search_entries(
            id,
            EXTRACTION_VERSION,
            &source,
            entries.iter().zip(&texts).zip(&folded).zip(&kinds).map(
                |(((entry, text), folded), kind)| IndexedEntry {
                    entry_id: &entry.entry_id,
                    position: entry.position,
                    turn: entry.turn,
                    kind,
                    text,
                    folded,
                },
            ),
        )?;
        verified(self);
        Ok(true)
    }
}

fn protocol_hit(
    meta: &SessionMeta,
    matched: &SearchMatch<'_>,
    snippet: String,
) -> SessionSearchHit {
    SessionSearchHit {
        session_id: meta.id.clone(),
        session_title: meta.title.clone(),
        entry_id: matched.entry_id.to_owned(),
        turn: matched.turn,
        snippet,
    }
}

/// Whitespace collapsed as in a snippet ([`match_snippet`]), which is all of
/// an entry a hit shows.
fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

/// Fold persisted events and extract the final searchable representation.
///
/// Folding first deduplicates streaming deltas and item lifecycle updates, so
/// callers index what the chat ultimately displays rather than every wire event.
pub fn extract_searchable_entries(log: &EventLog) -> Vec<SearchableEntry> {
    let indexed = IndexedLog::build(log);
    let mut entries = Vec::new();
    for (position, entry) in indexed.entries() {
        let Some((kind, text)) = searchable_text(&entry.content) else {
            continue;
        };
        if !text.trim().is_empty() {
            entries.push(SearchableEntry {
                entry_id: entry.id.clone(),
                position,
                turn: entry.turn,
                kind,
                text,
            });
        }
    }
    entries.sort_by_key(|entry| entry.turn);
    entries
}

/// Tool and command output are not indexed: they dominate a log's bytes and
/// are searched inside one item instead.
fn searchable_text(content: &EntryContent) -> Option<(SearchKind, String)> {
    let item = match content {
        EntryContent::Item(item) => item,
        EntryContent::Steer {
            text, attachments, ..
        } => {
            return Some((
                SearchKind::Steer,
                join_parts(
                    std::iter::once(text.as_str()).chain(attachments.iter().map(String::as_str)),
                ),
            ));
        }
        EntryContent::Feedback { text } => return Some((SearchKind::UserMessage, text.clone())),
        _ => return None,
    };
    Some(match item {
        ItemContent::UserMessage {
            text, attachments, ..
        } => (
            SearchKind::UserMessage,
            join_parts(
                std::iter::once(text.as_str()).chain(attachments.iter().map(String::as_str)),
            ),
        ),
        ItemContent::AssistantMessage { text, .. } | ItemContent::Plan { markdown: text } => {
            (SearchKind::AssistantMessage, text.clone())
        }
        ItemContent::PlanModeEntered { reason } => (
            SearchKind::Other,
            reason
                .clone()
                .unwrap_or_else(|| "Entered plan mode".to_owned()),
        ),
        ItemContent::CommandExecution { command, .. } => {
            (SearchKind::CommandExecution, command.clone())
        }
        ItemContent::FileChange { changes, .. } => (
            SearchKind::FileChange,
            join_parts(changes.iter().map(|change| change.path.as_str())),
        ),
        ItemContent::ToolCall { name, input, .. } => {
            (SearchKind::ToolCall, format!("{name} {input}"))
        }
        ItemContent::Subagent {
            agent_type,
            description,
            summary,
            ..
        } => (
            SearchKind::Other,
            join_parts(
                [agent_type.as_str(), description.as_str()]
                    .into_iter()
                    .chain(summary.iter().map(String::as_str)),
            ),
        ),
        ItemContent::ImageRead { path, .. } => (SearchKind::Other, path.clone()),
        ItemContent::WebSearch { query } => (SearchKind::Other, query.clone()),
        ItemContent::Other {
            provider_kind,
            summary,
        } => (SearchKind::Other, format!("{provider_kind} {summary}")),
        ItemContent::Reasoning { .. } => return None,
    })
}

fn join_parts<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    parts
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

/// Return a compact, whitespace-normalized snippet for a case-insensitive hit.
pub fn match_snippet(text: &str, query: &str, max_chars: usize) -> Option<String> {
    let normalized = text.split_whitespace().collect::<Vec<_>>().join(" ");
    let query = query.trim().to_lowercase();
    if normalized.is_empty() || query.is_empty() {
        return None;
    }
    let (match_start, match_end) = case_insensitive_range(&normalized, &query)?;
    let chars: Vec<char> = normalized.chars().collect();
    let start_char = normalized[..match_start].chars().count();
    let end_char = normalized[..match_end].chars().count();
    if chars.len() <= max_chars {
        return Some(normalized);
    }

    let match_len = end_char.saturating_sub(start_char);
    let context = max_chars.saturating_sub(match_len);
    let mut start = start_char.saturating_sub(context / 2);
    let end = (start + max_chars).min(chars.len());
    start = end.saturating_sub(max_chars);
    let mut snippet: String = chars[start..end].iter().collect();
    if start > 0 {
        snippet.insert(0, '…');
    }
    if end < chars.len() {
        snippet.push('…');
    }
    Some(snippet)
}

/// Where `text` matches `lower_query` lowercased: the match the stored folded
/// text holds, at the first character of `text` it begins on, through the last
/// character it reaches. Linear in `text`, which may be a long tool input.
fn case_insensitive_range(text: &str, lower_query: &str) -> Option<(usize, usize)> {
    let folded = text.to_lowercase();
    // Where each character starts in `folded`, and in `text`. `to_lowercase`
    // differs from lowering each character alone only for a final sigma, whose
    // two forms are the same length, so these offsets are `folded`'s.
    let mut starts = Vec::with_capacity(text.len() + 1);
    let mut at = 0;
    for (index, ch) in text.char_indices() {
        starts.push((at, index));
        at += ch.to_lowercase().map(char::len_utf8).sum::<usize>();
    }
    starts.push((at, text.len()));
    let mut from = 0;
    while let Some(offset) = folded[from..].find(lower_query) {
        let found = from + offset;
        if let Ok(first) = starts.binary_search_by_key(&found, |&(folded_at, _)| folded_at) {
            let end = found + lower_query.len();
            let last = first + starts[first..].partition_point(|&(folded_at, _)| folded_at < end);
            return Some((starts[first].1, starts[last].1));
        }
        from = found + folded[found..].chars().next().map_or(1, char::len_utf8);
    }
    None
}

#[cfg(test)]
mod tests {
    use std::path::PathBuf;

    use agent::{AgentEvent, ItemStatus, ProviderKind, ThreadItem};
    use serde_json::json;
    use tcode_core::project::SessionMeta;
    use tcode_core::session::StoredEvent;

    use crate::store::Mutation;

    use super::*;

    fn completed(id: &str, content: ItemContent) -> StoredEvent {
        AgentEvent::ItemCompleted(ThreadItem {
            id: id.into(),
            parent_item_id: None,
            content,
        })
        .into()
    }

    /// A query matches an entry as the entry's text lowercased the Unicode
    /// way with its whitespace collapsed, whatever is stored to answer it.
    #[test]
    fn a_query_matches_what_the_entry_shows_lowercased() {
        let root = std::env::temp_dir().join(format!("tcode-search-{}", uuid::Uuid::new_v4()));
        let store = SessionStore::open_at(root.clone()).unwrap();
        let meta = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/project"), None);
        for (id, text) in [
            ("ascii", "Fix   the\nLOGIN flow"),
            ("umlaut", "ÄRGER über die Straße"),
            ("dotted", "İstanbul ÄBC"),
        ] {
            store
                .append_event(
                    &meta.id,
                    2,
                    &completed(
                        id,
                        ItemContent::AssistantMessage {
                            text: text.into(),
                            summarized: false,
                        },
                    )
                    .event,
                )
                .unwrap();
        }
        let search = SessionSearch::new(store.clone());
        let sessions = std::slice::from_ref(&meta);
        let hits = |query: &str| {
            search
                .search(sessions, query, 10)
                .hits
                .into_iter()
                .map(|hit| (hit.entry_id, hit.snippet))
                .collect::<Vec<_>>()
        };
        assert_eq!(
            hits("the login"),
            [("ascii".into(), "Fix the LOGIN flow".into())]
        );
        assert_eq!(
            hits("ärger ÜBER"),
            [("umlaut".into(), "ÄRGER über die Straße".into())]
        );
        assert_eq!(hits("STRAßE").len(), 1);
        assert_eq!(hits("İSTANBUL").len(), 1);
        assert_eq!(hits("äbc").len(), 1);
        store.close().unwrap();
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn search_indexes_final_visible_content_and_refreshes_after_append_or_removal() {
        let root = std::env::temp_dir().join(format!("tcode-search-{}", uuid::Uuid::new_v4()));
        let store = SessionStore::open_at(root.clone()).unwrap();
        let mut meta = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/project"), None);
        meta.title = "Authentication cleanup".into();
        let search = SessionSearch::new(store.clone());
        let sessions = std::slice::from_ref(&meta);
        assert!(search.search(sessions, "auth.rs", 10).hits.is_empty());

        let events = [
            AgentEvent::TurnStarted {
                turn_id: "first".into(),
            },
            completed(
                "user",
                ItemContent::UserMessage {
                    text: "Where is auth.rs?".into(),
                    attachments: vec!["diagram.png".into()],
                },
            )
            .event,
            completed(
                "command",
                ItemContent::CommandExecution {
                    command: "rg auth.rs crates".into(),
                    input: Vec::new(),
                    output: "DO_NOT_INDEX output".into(),
                    exit_code: Some(0),
                    status: ItemStatus::Completed,
                },
            )
            .event,
            completed(
                "tool",
                ItemContent::ToolCall {
                    image_reads: Vec::new(),
                    name: "read_file".into(),
                    input: json!({"path":"auth.rs"}),
                    output: Some("DO_NOT_INDEX output".into()),
                    status: ItemStatus::Completed,
                    family: None,
                },
            )
            .event,
            completed(
                "reasoning",
                ItemContent::Reasoning {
                    text: "DO_NOT_INDEX reasoning".into(),
                },
            )
            .event,
            AgentEvent::ItemStarted(ThreadItem {
                id: "assistant".into(),
                parent_item_id: None,
                content: ItemContent::AssistantMessage {
                    text: "obsolete draft".into(),
                    summarized: false,
                },
            }),
            completed(
                "assistant",
                ItemContent::AssistantMessage {
                    text: "I updated crates/runtime/src/auth.rs".into(),
                    summarized: false,
                },
            )
            .event,
            AgentEvent::TurnCompleted {
                turn_id: "first".into(),
                status: agent::TurnStatus::Completed,
                usage: None,
            },
        ];
        for event in &events {
            store.append_event(&meta.id, 1, event).unwrap();
        }
        let hits = search.search(sessions, " AUTH.RS ", 10).hits;
        assert_eq!(
            hits.iter()
                .map(|hit| hit.entry_id.as_str())
                .collect::<Vec<_>>(),
            ["user", "command", "tool", "assistant"]
        );
        assert!(hits.iter().all(|hit| hit.session_id == meta.id
            && hit.session_title == meta.title
            && hit.turn == 0));
        assert_eq!(hits[3].snippet, "I updated crates/runtime/src/auth.rs");
        assert_eq!(search.search(sessions, "auth.rs", 2).hits.len(), 2);
        assert_eq!(
            search.search(sessions, "diagram.png", 10).hits[0].entry_id,
            "user"
        );
        for query in ["DO_NOT_INDEX", "obsolete draft", "  "] {
            assert!(
                search.search(sessions, query, 10).hits.is_empty(),
                "{query}"
            );
        }
        assert!(search.search(sessions, "auth.rs", 0).hits.is_empty());

        store
            .append_event(
                &meta.id,
                2,
                &AgentEvent::TurnStarted {
                    turn_id: "second".into(),
                },
            )
            .unwrap();
        store
            .append_event(
                &meta.id,
                3,
                &completed(
                    "next",
                    ItemContent::AssistantMessage {
                        text: "auth.rs verified".into(),
                        summarized: false,
                    },
                )
                .event,
            )
            .unwrap();
        let updated = search.search(sessions, "auth.rs", 10).hits;
        assert_eq!(updated.len(), 5);
        assert_eq!(updated[4].entry_id, "next");
        assert_eq!(updated[4].turn, 1);
        // A replaced log of the same shape (line count, length) is still seen
        // as changed.
        let replaced = String::from_utf8(store.read_event_log(&meta.id).unwrap())
            .unwrap()
            .replace("auth.rs", "xyzw.rs");
        store
            .apply(&[Mutation::replace_event_log(&meta.id, replaced.into_bytes())])
            .unwrap();
        assert!(search.search(sessions, "auth.rs", 10).hits.is_empty());
        assert_eq!(search.search(sessions, "xyzw.rs", 10).hits.len(), 5);
        store.remove_session(&meta.id).unwrap();
        assert!(search.search(sessions, "xyzw.rs", 10).hits.is_empty());
        for (text, query, expected) in [
            ("  中文\nCAFÉ\t😀 ", " café ", Some("中文 CAFÉ 😀")),
            ("İstanbul", "i\u{307}stan", Some("İstanbul")),
            ("中文", "文", Some("中文")),
            ("visible", "  ", None),
            ("   ", "visible", None),
            ("visible", "missing", None),
        ] {
            let snippet_meta = SessionMeta::new(ProviderKind::Codex, root.clone(), None);
            store
                .append_event(
                    &snippet_meta.id,
                    4,
                    &completed(
                        "snippet",
                        ItemContent::AssistantMessage {
                            text: text.into(),
                            summarized: false,
                        },
                    )
                    .event,
                )
                .unwrap();
            let hits = search
                .search(std::slice::from_ref(&snippet_meta), query, 10)
                .hits;
            assert_eq!(
                hits.iter()
                    .map(|hit| hit.snippet.as_str())
                    .collect::<Vec<_>>(),
                expected.into_iter().collect::<Vec<_>>(),
                "{text:?}: {query:?}"
            );
        }
        let snippet_meta = SessionMeta::new(ProviderKind::Codex, root.clone(), None);
        store
            .append_event(
                &snippet_meta.id,
                5,
                &completed(
                    "long",
                    ItemContent::AssistantMessage {
                        text: format!("{} AUTH.rs {}", "before ".repeat(40), "after ".repeat(40)),
                        summarized: false,
                    },
                )
                .event,
            )
            .unwrap();
        let hits = search
            .search(std::slice::from_ref(&snippet_meta), "auth.RS", 10)
            .hits;
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("AUTH.rs"));
        assert!(hits[0].snippet.starts_with('…') && hits[0].snippet.ends_with('…'));
        let _ = std::fs::remove_dir_all(root);
    }

    /// A scoped search counts every hit the filter admits per thread and per
    /// turn, pages through them in log order, and anchors each hit to the row
    /// that recorded its entry.
    #[test]
    fn search_filtered_scopes_to_threads_and_kinds_and_counts_per_turn() {
        let root = std::env::temp_dir().join(format!("tcode-search-{}", uuid::Uuid::new_v4()));
        let store = SessionStore::open_at(root.clone()).unwrap();
        let a = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/project"), None);
        let b = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/project"), None);
        let user = |id: &str, text: &str| {
            completed(
                id,
                ItemContent::UserMessage {
                    text: text.into(),
                    attachments: Vec::new(),
                },
            )
            .event
        };
        let reply = |id: &str, text: &str| {
            completed(
                id,
                ItemContent::AssistantMessage {
                    text: text.into(),
                    summarized: false,
                },
            )
            .event
        };
        let turn = |id: &str, done: bool| {
            if done {
                AgentEvent::TurnCompleted {
                    turn_id: id.into(),
                    status: agent::TurnStatus::Completed,
                    usage: None,
                }
            } else {
                AgentEvent::TurnStarted { turn_id: id.into() }
            }
        };
        let events_a = [
            user("u0", "auth.rs is broken"),
            turn("one", false),
            completed(
                "c0",
                ItemContent::CommandExecution {
                    command: "rg auth.rs".into(),
                    input: Vec::new(),
                    output: "auth.rs:1".into(),
                    exit_code: Some(0),
                    status: ItemStatus::Completed,
                },
            )
            .event,
            reply("a0", "auth.rs fixed"),
            turn("one", true),
            user("u1", "more auth.rs"),
            turn("two", false),
            completed(
                "t1",
                ItemContent::ToolCall {
                    image_reads: Vec::new(),
                    name: "read_file".into(),
                    input: json!({"path": "auth.rs"}),
                    output: Some("auth.rs output".into()),
                    status: ItemStatus::Completed,
                    family: None,
                },
            )
            .event,
            turn("two", true),
        ];
        for (ts, event) in events_a.iter().enumerate() {
            store.append_event(&a.id, ts as u64, event).unwrap();
        }
        store
            .append_event(&b.id, 1, &reply("b0", "auth.rs in b"))
            .unwrap();
        let search = SessionSearch::new(store.clone());
        let sessions = [a.clone(), b.clone()];
        let all = |limit: usize, offset: usize| SearchFilter {
            kinds: None,
            limit,
            offset,
        };

        let results = search.search_filtered(&sessions, "AUTH.rs", &all(10, 0));
        assert_eq!(results.total, 6);
        assert_eq!(
            results.threads,
            vec![
                ThreadHits {
                    thread_id: a.id.clone(),
                    hits: 5,
                    turns: vec![(0, 3), (1, 2)],
                },
                ThreadHits {
                    thread_id: b.id.clone(),
                    hits: 1,
                    turns: vec![(0, 1)],
                },
            ]
        );
        assert_eq!(
            results
                .hits
                .iter()
                .map(|hit| (hit.hit.entry_id.as_str(), hit.position, hit.kind))
                .collect::<Vec<_>>(),
            vec![
                ("u0", 0, SearchKind::UserMessage),
                ("c0", 2, SearchKind::CommandExecution),
                ("a0", 3, SearchKind::AssistantMessage),
                ("u1", 5, SearchKind::UserMessage),
                ("t1", 7, SearchKind::ToolCall),
                ("b0", 0, SearchKind::AssistantMessage),
            ]
        );
        assert_eq!(results.hits[1].hit.snippet, "rg auth.rs");

        let kinds = search.search_filtered(
            &sessions,
            "auth.rs",
            &SearchFilter {
                kinds: Some(vec![SearchKind::UserMessage, SearchKind::Steer]),
                ..all(10, 0)
            },
        );
        assert_eq!(kinds.total, 2);
        assert_eq!(
            kinds.threads,
            vec![ThreadHits {
                thread_id: a.id.clone(),
                hits: 2,
                turns: vec![(0, 1), (1, 1)],
            }]
        );
        assert!(
            kinds
                .hits
                .iter()
                .all(|hit| hit.kind == SearchKind::UserMessage)
        );

        let page = search.search_filtered(&sessions, "auth.rs", &all(2, 2));
        assert_eq!(
            page.hits
                .iter()
                .map(|hit| hit.hit.entry_id.as_str())
                .collect::<Vec<_>>(),
            ["a0", "u1"]
        );
        assert_eq!(page.total, 6);
        let last = search.search_filtered(&sessions, "auth.rs", &all(10, 5));
        assert_eq!(last.hits.len(), 1);
        let whole = search.search(&sessions, "auth.rs", 6);
        assert_eq!((whole.hits.len(), whole.truncated), (6, false));
        let cut = search.search(&sessions, "auth.rs", 5);
        assert_eq!((cut.hits.len(), cut.truncated), (5, true));
        let _ = std::fs::remove_dir_all(root);
    }
}
