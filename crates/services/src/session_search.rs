use std::collections::HashMap;
use std::sync::Mutex;

use agent::ItemContent;
use serde::{Deserialize, Serialize};
use tcode_core::project::SessionMeta;
use tcode_core::session::EntryContent;
use tcode_protocol::{SessionContentHits, SessionSearchHit};

use crate::store::{EventLog, IndexedEntry, SearchMatch, SessionStore};
use crate::thread_index::IndexedLog;

const EXTRACTION_VERSION: u32 = 7;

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
    fn name(self) -> String {
        serde_json::to_value(self)
            .ok()
            .and_then(|name| name.as_str().map(str::to_owned))
            .unwrap_or_default()
    }

    fn parse(name: &str) -> Self {
        use serde::de::IntoDeserializer;
        let name: serde::de::value::StrDeserializer<'_, serde::de::value::Error> =
            name.into_deserializer();
        Self::deserialize(name).unwrap_or(Self::Other)
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchableEntry {
    pub entry_id: String,
    pub position: u64,
    pub turn: usize,
    pub kind: SearchKind,
    pub text: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchFilter {
    pub kinds: Option<Vec<SearchKind>>,
    pub limit: usize,
    pub offset: usize,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SearchHit {
    pub hit: SessionSearchHit,
    pub position: u64,
    pub ts: Option<u64>,
    pub kind: SearchKind,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct SearchResults {
    pub hits: Vec<SearchHit>,
    pub threads: Vec<ThreadHits>,
    pub total: usize,
    pub unreadable: Vec<String>,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ThreadHits {
    pub thread_id: String,
    pub hits: usize,
    pub turns: Vec<(usize, usize)>,
}

fn unreadable_session(meta: &SessionMeta, error: &std::io::Error) -> String {
    format!("{} ({}): {error}", meta.title, meta.id)
}

pub struct SessionSearch {
    store: SessionStore,
    verified: Mutex<HashMap<String, u64>>,
}

impl SessionSearch {
    pub fn new(store: SessionStore) -> Self {
        Self {
            store,
            verified: Mutex::default(),
        }
    }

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
            let mut turn_rows: HashMap<usize, usize> = HashMap::new();
            let first_hit = results.hits.len();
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
                            ts: None,
                            kind,
                        });
                    }
                    true
                });
            let timed = visited.and_then(|()| {
                results.hits[first_hit..].iter_mut().try_for_each(|hit| {
                    let row = self
                        .store
                        .read_rows(&meta.id, hit.position..hit.position + 1)?;
                    hit.ts = row.records.first().and_then(|record| record.ts);
                    Ok(())
                })
            });
            if let Err(error) = timed {
                results.unreadable.push(unreadable_session(meta, &error));
            }
            if thread.hits > 0 {
                results.threads.push(thread);
            }
        }
        results
    }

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

fn collapse(text: &str) -> String {
    text.split_whitespace().collect::<Vec<_>>().join(" ")
}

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
        ItemContent::PlanModeEntered {
            reason: Some(reason),
        } => (SearchKind::Other, reason.clone()),
        ItemContent::CommandExecution { command, .. } => {
            (SearchKind::CommandExecution, command.clone())
        }
        ItemContent::FileChange { changes, .. } => (
            SearchKind::FileChange,
            join_parts(changes.iter().map(|change| change.path.as_str())),
        ),
        ItemContent::ToolCall {
            name,
            input,
            workflow,
            ..
        } => {
            let call = format!("{name} {input}");
            let run = workflow.iter().flat_map(|workflow| {
                [&workflow.name, &workflow.description]
                    .into_iter()
                    .chain(&workflow.summary)
            });
            (
                SearchKind::ToolCall,
                join_parts(std::iter::once(call.as_str()).chain(run.map(String::as_str))),
            )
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
        ItemContent::Reasoning { .. } | ItemContent::PlanModeEntered { reason: None } => {
            return None;
        }
    })
}

fn join_parts<'a>(parts: impl Iterator<Item = &'a str>) -> String {
    parts
        .filter(|part| !part.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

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

fn case_insensitive_range(text: &str, lower_query: &str) -> Option<(usize, usize)> {
    let folded = text.to_lowercase();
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

    use agent::test_support::{ev, item};
    use agent::{ItemStatus, ProviderKind};
    use serde_json::json;
    use tcode_core::project::SessionMeta;

    use crate::store::Mutation;

    use super::*;

    struct Dir(PathBuf);

    impl Drop for Dir {
        fn drop(&mut self) {
            let _ = std::fs::remove_dir_all(&self.0);
        }
    }

    fn open_search() -> (Dir, SessionStore, SessionSearch) {
        let root = std::env::temp_dir().join(format!("tcode-search-{}", uuid::Uuid::new_v4()));
        let store = SessionStore::open_at(root.clone()).unwrap();
        let search = SessionSearch::new(store.clone());
        (Dir(root), store, search)
    }

    fn meta(title: &str) -> SessionMeta {
        let mut m = SessionMeta::new(ProviderKind::Codex, PathBuf::from("/project"), None);
        m.title = title.into();
        m
    }

    #[test]
    fn a_query_matches_what_the_entry_shows_lowercased() {
        let (_dir, store, search) = open_search();
        let meta = meta("");
        for (id, text) in [
            ("ascii", "Fix   the\nLOGIN flow"),
            ("umlaut", "ÄRGER über die Straße"),
            ("dotted", "İstanbul ÄBC"),
        ] {
            store
                .append_event(&meta.id, 2, &ev::assistant(id, text))
                .unwrap();
        }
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
        assert_eq!(
            (
                hits("STRAßE").len(),
                hits("İSTANBUL").len(),
                hits("äbc").len()
            ),
            (1, 1, 1)
        );
        store.close().unwrap();
    }

    #[test]
    fn search_indexes_final_visible_content_and_refreshes_after_append_or_removal() {
        let (dir, store, search) = open_search();
        let meta = meta("Authentication cleanup");
        let sessions = std::slice::from_ref(&meta);
        assert!(search.search(sessions, "auth.rs", 10).hits.is_empty());

        let events = [
            ev::turn_started("first"),
            ev::completed(agent::ThreadItem::new(
                "user",
                ItemContent::UserMessage {
                    text: "Where is auth.rs?".into(),
                    attachments: vec!["diagram.png".into()],
                },
            )),
            ev::completed(item::cmd_done(
                "command",
                "rg auth.rs crates",
                "DO_NOT_INDEX output",
                Some(0),
            )),
            ev::completed(item::tool(
                "tool",
                "read_file",
                json!({"path":"auth.rs"}),
                Some("DO_NOT_INDEX output"),
                ItemStatus::Completed,
            )),
            ev::completed(item::reasoning("reasoning", "DO_NOT_INDEX reasoning")),
            ev::started(item::assistant("assistant", "obsolete draft")),
            ev::assistant("assistant", "I updated crates/runtime/src/auth.rs"),
            ev::turn_done("first"),
        ];
        for event in &events {
            store.append_event(&meta.id, 1, event).unwrap();
        }
        let hits = search.search(sessions, " AUTH.RS ", 10).hits;
        let ids: Vec<_> = hits.iter().map(|h| h.entry_id.as_str()).collect();
        assert_eq!(ids, ["user", "command", "tool", "assistant"]);
        assert!(
            hits.iter()
                .all(|h| h.session_id == meta.id && h.session_title == meta.title && h.turn == 0)
        );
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
            .append_event(&meta.id, 2, &ev::turn_started("second"))
            .unwrap();
        store
            .append_event(&meta.id, 3, &ev::assistant("next", "auth.rs verified"))
            .unwrap();
        let updated = search.search(sessions, "auth.rs", 10).hits;
        assert_eq!(
            (updated.len(), updated[4].entry_id.as_str(), updated[4].turn),
            (5, "next", 1)
        );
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
            let sm = SessionMeta::new(ProviderKind::Codex, dir.0.clone(), None);
            store
                .append_event(&sm.id, 4, &ev::assistant("snippet", text))
                .unwrap();
            let got = search.search(std::slice::from_ref(&sm), query, 10).hits;
            let snippets: Vec<_> = got.iter().map(|h| h.snippet.as_str()).collect();
            assert_eq!(
                snippets,
                expected.into_iter().collect::<Vec<_>>(),
                "{text:?}: {query:?}"
            );
        }
        let sm = SessionMeta::new(ProviderKind::Codex, dir.0.clone(), None);
        let long_text = format!("{} AUTH.rs {}", "before ".repeat(40), "after ".repeat(40));
        store
            .append_event(&sm.id, 5, &ev::assistant("long", &long_text))
            .unwrap();
        let hits = search.search(std::slice::from_ref(&sm), "auth.RS", 10).hits;
        assert_eq!(hits.len(), 1);
        assert!(hits[0].snippet.contains("AUTH.rs"));
        assert!(hits[0].snippet.starts_with('…') && hits[0].snippet.ends_with('…'));
    }

    #[test]
    fn search_filtered_scopes_to_threads_and_kinds_and_counts_per_turn() {
        let (_dir, store, search) = open_search();
        let (a, b) = (meta(""), meta(""));
        let events_a = [
            ev::user("u0", "auth.rs is broken"),
            ev::turn_started("one"),
            ev::completed(item::cmd_done("c0", "rg auth.rs", "auth.rs:1", Some(0))),
            ev::assistant("a0", "auth.rs fixed"),
            ev::turn_done("one"),
            ev::user("u1", "more auth.rs"),
            ev::turn_started("two"),
            ev::completed(item::tool(
                "t1",
                "read_file",
                json!({"path": "auth.rs"}),
                Some("auth.rs output"),
                ItemStatus::Completed,
            )),
            ev::turn_done("two"),
        ];
        for (ts, event) in events_a.iter().enumerate() {
            store.append_event(&a.id, ts as u64, event).unwrap();
        }
        store
            .append_event(&b.id, 1, &ev::assistant("b0", "auth.rs in b"))
            .unwrap();
        let sessions = [a.clone(), b.clone()];
        let all = |limit, offset| SearchFilter {
            kinds: None,
            limit,
            offset,
        };

        let results = search.search_filtered(&sessions, "AUTH.rs", &all(10, 0));
        assert_eq!(results.total, 6);
        assert_eq!(
            results.threads,
            [
                ThreadHits {
                    thread_id: a.id.clone(),
                    hits: 5,
                    turns: vec![(0, 3), (1, 2)]
                },
                ThreadHits {
                    thread_id: b.id.clone(),
                    hits: 1,
                    turns: vec![(0, 1)]
                },
            ]
        );
        let rows: Vec<_> = results
            .hits
            .iter()
            .map(|h| (h.hit.entry_id.as_str(), h.position, h.kind))
            .collect();
        assert_eq!(
            rows,
            [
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
            [ThreadHits {
                thread_id: a.id.clone(),
                hits: 2,
                turns: vec![(0, 1), (1, 1)]
            }]
        );
        assert!(kinds.hits.iter().all(|h| h.kind == SearchKind::UserMessage));

        let page = search.search_filtered(&sessions, "auth.rs", &all(2, 2));
        let page_ids: Vec<_> = page.hits.iter().map(|h| h.hit.entry_id.as_str()).collect();
        assert_eq!((page_ids, page.total), (vec!["a0", "u1"], 6));
        assert_eq!(
            search
                .search_filtered(&sessions, "auth.rs", &all(10, 5))
                .hits
                .len(),
            1
        );
        let whole = search.search(&sessions, "auth.rs", 6);
        let cut = search.search(&sessions, "auth.rs", 5);
        assert_eq!((whole.hits.len(), whole.truncated), (6, false));
        assert_eq!((cut.hits.len(), cut.truncated), (5, true));
    }
}
