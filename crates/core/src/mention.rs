use std::ops::Range;

use agent::ProviderKind;

use crate::collaboration::ModelRef;
use crate::fuzzy::spells_words;
use crate::settings::{Settings, provider_from_key, provider_key};

pub const THREAD_SCHEME: &str = "tcode-thread://";
pub const AGENT_SCHEME: &str = "tcode-agent://";
pub const PROJECT_SCHEME: &str = "tcode-project://";

const COLLABORATION_SEGMENT: &str = "collab";

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum AgentTarget {
    Model(ModelRef),
    HarnessDefault {
        provider: ProviderKind,
        profile_id: Option<String>,
    },
    Acp {
        agent_id: String,
        model: Option<String>,
    },
    Collaboration(String),
}

impl AgentTarget {
    pub fn provider(&self) -> ProviderKind {
        match self {
            Self::Model(model) => model.provider,
            Self::HarnessDefault { provider, .. } => *provider,
            Self::Acp { .. } | Self::Collaboration(_) => ProviderKind::Acp,
        }
    }

    pub fn profile_id(&self) -> Option<&str> {
        match self {
            Self::Model(model) => model.profile_id.as_deref(),
            Self::HarnessDefault { profile_id, .. } => profile_id.as_deref(),
            Self::Acp { .. } | Self::Collaboration(_) => None,
        }
    }

    pub fn model(&self) -> Option<&str> {
        match self {
            Self::Model(model) => Some(&model.model),
            Self::Acp { model, .. } => model.as_deref(),
            Self::HarnessDefault { .. } | Self::Collaboration(_) => None,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub enum MentionRef {
    Thread {
        id: String,
        machine: Option<String>,
        position: Option<u64>,
    },
    Project {
        id: String,
        machine: Option<String>,
    },
    Agent {
        target: AgentTarget,
        machine: Option<String>,
    },
    DecodedPath(String),
}

impl MentionRef {
    pub fn thread(id: impl Into<String>) -> Self {
        Self::Thread {
            id: id.into(),
            machine: None,
            position: None,
        }
    }

    pub fn machine(&self) -> Option<&str> {
        match self {
            Self::Thread { machine, .. }
            | Self::Project { machine, .. }
            | Self::Agent { machine, .. } => machine.as_deref(),
            Self::DecodedPath(_) => None,
        }
    }

    pub fn written_for(mut self, home: Option<&str>, reader: Option<&str>) -> Self {
        let slot = match &mut self {
            Self::Thread { machine, .. }
            | Self::Project { machine, .. }
            | Self::Agent { machine, .. } => machine,
            Self::DecodedPath(_) => return self,
        };
        let machine = slot.take().or_else(|| home.map(str::to_owned));
        *slot = machine.filter(|machine| Some(machine.as_str()) != reader);
        self
    }

    pub fn url(&self) -> String {
        match self {
            Self::Thread {
                id,
                machine,
                position,
            } => {
                let mut url = format!("{THREAD_SCHEME}{id}");
                if let Some(machine) = machine {
                    url.push('@');
                    url.push_str(machine);
                }
                if let Some(position) = position {
                    url.push('#');
                    url.push_str(&position.to_string());
                }
                url
            }
            Self::Project { id, machine } => {
                let mut url = format!("{PROJECT_SCHEME}{id}");
                if let Some(machine) = machine {
                    url.push('@');
                    url.push_str(machine);
                }
                url
            }
            Self::Agent { target, machine } => agent_url(target, machine.as_deref()),
            Self::DecodedPath(path) => encode_path(path),
        }
    }

    pub fn parse(destination: &str) -> Option<Self> {
        if let Some(rest) = destination.strip_prefix(THREAD_SCHEME) {
            let (rest, position) = split_position(rest)?;
            let (id, machine) = split_machine(rest)?;
            return Some(Self::Thread {
                id,
                machine,
                position,
            });
        }
        if let Some(rest) = destination.strip_prefix(PROJECT_SCHEME) {
            if rest.contains('#') {
                return None;
            }
            let (id, machine) = split_machine(rest)?;
            return Some(Self::Project { id, machine });
        }
        if let Some(rest) = destination.strip_prefix(AGENT_SCHEME) {
            return parse_agent(rest);
        }
        if destination.contains("://") || destination.starts_with("mailto:") {
            return None;
        }
        percent_decode(destination)
            .filter(|path| !path.is_empty())
            .map(Self::DecodedPath)
    }
}

fn agent_url(target: &AgentTarget, machine: Option<&str>) -> String {
    let mut query: Vec<(&str, String)> = Vec::new();
    let path = match target {
        AgentTarget::Model(model) => {
            if let Some(profile) = account_in_url(model.profile_id.as_deref()) {
                query.push(("profile", percent_encode(profile, false)));
            }
            format!(
                "{}/{}",
                provider_key(model.provider),
                percent_encode(&model.model, true)
            )
        }
        AgentTarget::HarnessDefault {
            provider,
            profile_id,
        } => {
            if let Some(profile) = account_in_url(profile_id.as_deref()) {
                query.push(("profile", percent_encode(profile, false)));
            }
            provider_key(*provider).to_owned()
        }
        AgentTarget::Acp { agent_id, model } => {
            if let Some(model) = non_empty(model.as_deref()) {
                query.push(("model", percent_encode(model, false)));
            }
            format!(
                "{}/{}",
                provider_key(ProviderKind::Acp),
                percent_encode(agent_id, false)
            )
        }
        AgentTarget::Collaboration(id) => {
            format!("{COLLABORATION_SEGMENT}/{}", percent_encode(id, false))
        }
    };
    if let Some(machine) = non_empty(machine) {
        query.push(("machine", percent_encode(machine, false)));
    }
    let mut url = format!("{AGENT_SCHEME}{path}");
    for (index, (key, value)) in query.iter().enumerate() {
        url.push(if index == 0 { '?' } else { '&' });
        url.push_str(key);
        url.push('=');
        url.push_str(value);
    }
    url
}

fn account_in_url(profile_id: Option<&str>) -> Option<&str> {
    non_empty(profile_id).filter(|id| !Settings::is_builtin_profile_id(id))
}

fn non_empty(value: Option<&str>) -> Option<&str> {
    value.map(str::trim).filter(|value| !value.is_empty())
}

fn split_position(rest: &str) -> Option<(&str, Option<u64>)> {
    match rest.split_once('#') {
        None => Some((rest, None)),
        Some((head, position)) => Some((head, Some(position.parse().ok()?))),
    }
}

fn split_machine(rest: &str) -> Option<(String, Option<String>)> {
    let (id, machine) = match rest.split_once('@') {
        None => (rest, None),
        Some((id, machine)) => (id, Some(non_empty(Some(machine))?.to_owned())),
    };
    let id = non_empty(Some(id))?;
    (!id.contains('/')).then(|| (id.to_owned(), machine))
}

fn parse_agent(rest: &str) -> Option<MentionRef> {
    if rest.is_empty() || rest.contains('#') {
        return None;
    }
    let (path, query) = match rest.split_once('?') {
        Some((path, query)) => (path, Some(query)),
        None => (rest, None),
    };
    let mut profile: Option<String> = None;
    let mut model: Option<String> = None;
    let mut machine: Option<String> = None;
    if let Some(query) = query {
        if query.is_empty() {
            return None;
        }
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=')?;
            let decoded = percent_decode(value).filter(|value| !value.is_empty())?;
            let slot = match key {
                "profile" => &mut profile,
                "model" => &mut model,
                "machine" => &mut machine,
                _ => continue,
            };
            if slot.replace(decoded).is_some() {
                return None;
            }
        }
    }

    let (head, tail) = match path.split_once('/') {
        Some((head, tail)) => (head, Some(tail)),
        None => (path, None),
    };
    let segment = |tail: Option<&str>| {
        percent_decode(tail.filter(|tail| !tail.is_empty())?)
            .filter(|value| !value.is_empty() && !value.contains('/'))
    };

    if head == COLLABORATION_SEGMENT {
        if profile.is_some() || model.is_some() {
            return None;
        }
        return Some(MentionRef::Agent {
            target: AgentTarget::Collaboration(segment(tail)?),
            machine,
        });
    }

    let provider = provider_from_key(head)?;
    if provider == ProviderKind::Acp {
        if profile.is_some() {
            return None;
        }
        return Some(MentionRef::Agent {
            target: AgentTarget::Acp {
                agent_id: segment(tail)?,
                model,
            },
            machine,
        });
    }

    if model.is_some() {
        return None;
    }
    let target = match tail {
        None => AgentTarget::HarnessDefault {
            provider,
            profile_id: profile,
        },
        Some("") => return None,
        Some(raw) => AgentTarget::Model(ModelRef {
            provider,
            profile_id: profile,
            model: percent_decode(raw).filter(|model| !model.is_empty())?,
        }),
    };
    Some(MentionRef::Agent { target, machine })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Mention {
    pub range: Range<usize>,
    pub label: String,
    pub target: MentionRef,
}

impl Mention {
    pub fn written_label(&self) -> String {
        format!("@{}", self.label)
    }
}

pub fn link(label: &str, target: &MentionRef) -> String {
    format!("[@{}]({})", escape_label(label), target.url())
}

pub fn mentions(text: &str) -> Vec<Mention> {
    let mut found = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find("[@") {
        let start = cursor + offset;
        cursor = start + 2;
        if !starts_a_label(text, start) {
            continue;
        }
        let Some((label, target, end)) = parse_at(text, start) else {
            continue;
        };
        found.push(Mention {
            range: start..end,
            label,
            target,
        });
        cursor = end;
    }
    found
}

pub fn strip_mentions(text: &str) -> String {
    let text = &crate::quote::strip_quotes(text);
    let found = mentions(text);
    if found.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for mention in found {
        out.push_str(&text[cursor..mention.range.start]);
        out.push_str(&mention.written_label());
        cursor = mention.range.end;
    }
    out.push_str(&text[cursor..]);
    out
}

fn starts_a_label(text: &str, start: usize) -> bool {
    !text[..start]
        .chars()
        .next_back()
        .is_some_and(|ch| ch.is_ascii_alphanumeric() || ch == '_')
}

fn parse_at(text: &str, start: usize) -> Option<(String, MentionRef, usize)> {
    let rest = &text[start + 2..];
    let mut label = String::new();
    let mut chars = rest.char_indices().peekable();
    let mut close = None;
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\n' | '\r' | '[' => return None,
            '\\' => match chars.peek().copied() {
                Some((_, escaped)) if escaped.is_ascii_punctuation() => {
                    chars.next();
                    label.push(escaped);
                }
                _ => label.push('\\'),
            },
            ']' => {
                close = Some(index);
                break;
            }
            _ => label.push(ch),
        }
    }
    let close = close?;
    if label.is_empty() {
        return None;
    }
    let after = rest[close + 1..].strip_prefix('(')?;
    let paren = after.find(')')?;
    let destination = &after[..paren];
    if destination.is_empty()
        || destination
            .bytes()
            .any(|b| b <= b' ' || matches!(b, b'(' | b')' | b'<' | b'>' | b'\\'))
    {
        return None;
    }
    let target = MentionRef::parse(destination)?;
    Some((label, target, start + 2 + close + 3 + paren))
}

fn escape_label(label: &str) -> String {
    let mut out = String::with_capacity(label.len());
    let mut pending_space = false;
    for ch in label.chars() {
        if ch.is_whitespace() || ch.is_control() || matches!(ch, '\u{2028}' | '\u{2029}') {
            pending_space = !out.is_empty();
            continue;
        }
        if pending_space {
            out.push(' ');
            pending_space = false;
        }
        if matches!(ch, '\\' | '[' | ']' | '*' | '_' | '`' | '~' | '<' | '&') {
            out.push('\\');
        }
        out.push(ch);
    }
    out
}

fn encode_path(path: &str) -> String {
    const KEEP: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*';,/:@&=+$";
    let mut out = String::with_capacity(path.len());
    for &b in path.as_bytes() {
        if KEEP.contains(&b) {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&hex(b));
        }
    }
    out
}

pub(crate) fn percent_encode(input: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'.' | b'_' | b'~' | b':')
            || (keep_slash && b == b'/');
        if keep {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&hex(b));
        }
    }
    out
}

fn hex(byte: u8) -> String {
    const DIGITS: &[u8; 16] = b"0123456789ABCDEF";
    let mut out = String::with_capacity(2);
    out.push(DIGITS[(byte >> 4) as usize] as char);
    out.push(DIGITS[(byte & 0xF) as usize] as char);
    out
}

pub(crate) fn percent_decode(input: &str) -> Option<String> {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'%' {
            let hi = hex_value(*bytes.get(index + 1)?)?;
            let lo = hex_value(*bytes.get(index + 2)?)?;
            out.push((hi << 4) | lo);
            index += 3;
        } else {
            out.push(bytes[index]);
            index += 1;
        }
    }
    String::from_utf8(out).ok()
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
}

pub const AGENT_MENTION_LIMIT: usize = 8;

const EXACT_NAME_SCORE: i32 = -1000;
const FAVORITE_SCORE_BOOST: i32 = 24;
const DEFAULT_SCORE_BOOST: i32 = 4;

pub struct AgentCandidate {
    pub model_name: String,
    pub model_id: Option<String>,
    pub provider_key: &'static str,
    pub provider_name: String,
    pub profile_name: Option<String>,
    pub acp_agent_name: Option<String>,
    pub acp_agent_id: Option<String>,
    pub favorite: bool,
    pub is_default: bool,
}

pub fn rank_agents<T>(
    candidates: &[T],
    query: &str,
    to_searchable: impl Fn(&T) -> AgentCandidate,
) -> Vec<usize> {
    let queries = search_queries(query);
    if queries.is_empty() {
        return Vec::new();
    }
    let searchable: Vec<AgentCandidate> = candidates.iter().map(to_searchable).collect();
    for words in queries {
        let tokens: Vec<&str> = words.split_whitespace().collect();
        if tokens.is_empty() {
            continue;
        }
        let mut ranked: Vec<(i32, bool, bool, usize)> = searchable
            .iter()
            .enumerate()
            .filter_map(|(index, candidate)| {
                let score = score_candidate(candidate, &words, &tokens)?;
                Some((score, !candidate.favorite, !candidate.is_default, index))
            })
            .collect();
        if !ranked.is_empty() {
            ranked.sort();
            ranked.truncate(AGENT_MENTION_LIMIT);
            return ranked.into_iter().map(|(_, _, _, index)| index).collect();
        }
    }
    Vec::new()
}

fn search_queries(query: &str) -> Vec<String> {
    let spaced = normalize_separators(query, &[':', '/']);
    let unhyphenated = normalize_separators(&spaced, &['-']);
    if unhyphenated.chars().filter(|c| !c.is_whitespace()).count() < 2 {
        return Vec::new();
    }
    if unhyphenated == spaced {
        vec![spaced]
    } else {
        vec![spaced, unhyphenated]
    }
}

fn normalize_separators(text: &str, separators: &[char]) -> String {
    let replaced: String = text
        .to_lowercase()
        .chars()
        .map(|ch| if separators.contains(&ch) { ' ' } else { ch })
        .collect();
    replaced.split_whitespace().collect::<Vec<_>>().join(" ")
}

fn score_candidate(
    candidate: &AgentCandidate,
    normalized_query: &str,
    tokens: &[&str],
) -> Option<i32> {
    let fields: [Option<String>; 7] = [
        non_empty_lower(&candidate.model_name),
        candidate
            .acp_agent_name
            .as_deref()
            .and_then(non_empty_lower),
        candidate.profile_name.as_deref().and_then(non_empty_lower),
        non_empty_lower(&candidate.provider_name),
        non_empty_lower(candidate.provider_key),
        candidate.model_id.as_deref().and_then(non_empty_lower),
        candidate.acp_agent_id.as_deref().and_then(non_empty_lower),
    ];

    let exact_primary = fields[0].as_deref() == Some(normalized_query)
        || fields[1].as_deref() == Some(normalized_query);
    let mut score = if exact_primary {
        EXACT_NAME_SCORE
    } else {
        let mut total = 0;
        for token in tokens {
            let mut best = i32::MAX;
            for (slot, field) in fields.iter().enumerate() {
                let base = (slot as i32) * 10;
                if base >= best {
                    break;
                }
                let Some(value) = field.as_deref() else {
                    continue;
                };
                if let Some(field_score) = word_start_field_score(value, token, base) {
                    best = best.min(field_score);
                }
            }
            if best == i32::MAX {
                return None;
            }
            total += best;
        }
        total
    };

    if candidate.favorite {
        score -= FAVORITE_SCORE_BOOST;
    }
    if candidate.is_default {
        score -= DEFAULT_SCORE_BOOST;
    }
    Some(score)
}

fn non_empty_lower(value: &str) -> Option<String> {
    let normalized = value
        .to_lowercase()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ");
    (!normalized.is_empty()).then_some(normalized)
}

fn contains_word_start(haystack: &str, token: &str) -> bool {
    let mut search_from = 0;
    while let Some(rel) = haystack[search_from..].find(token) {
        let pos = search_from + rel;
        if is_word_start(haystack, pos) {
            return true;
        }
        let step = haystack[pos..].chars().next().map_or(1, char::len_utf8);
        search_from = pos + step;
    }
    false
}

fn word_start_field_score(field: &str, token: &str, base: i32) -> Option<i32> {
    if field == token {
        return Some(base);
    }
    if field.starts_with(token) {
        return Some(base + 2);
    }
    if contains_word_start(field, token) {
        return Some(base + 4);
    }
    spells_words(field, token).then_some(base + 6)
}

fn is_word_start(text: &str, byte_index: usize) -> bool {
    if byte_index == 0 {
        return true;
    }
    text[..byte_index]
        .chars()
        .next_back()
        .is_none_or(|ch| !ch.is_alphanumeric())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn model(provider: ProviderKind, profile_id: Option<&str>, model: &str) -> MentionRef {
        MentionRef::Agent {
            target: AgentTarget::Model(ModelRef {
                provider,
                profile_id: profile_id.map(str::to_owned),
                model: model.to_owned(),
            }),
            machine: None,
        }
    }

    #[test]
    fn every_target_round_trips_through_its_url() {
        let cases = [
            (MentionRef::thread("t1"), "tcode-thread://t1"),
            (
                MentionRef::Thread {
                    id: "t1".into(),
                    machine: Some("mac".into()),
                    position: Some(12),
                },
                "tcode-thread://t1@mac#12",
            ),
            (
                MentionRef::Project {
                    id: "p1".into(),
                    machine: None,
                },
                "tcode-project://p1",
            ),
            (
                model(ProviderKind::Codex, None, "gpt-5.4"),
                "tcode-agent://codex/gpt-5.4",
            ),
            (
                model(ProviderKind::ClaudeCode, Some("work"), "claude-opus-4-5"),
                "tcode-agent://claude/claude-opus-4-5?profile=work",
            ),
            (
                model(ProviderKind::OpenCode, None, "anthropic/claude-opus-4-5"),
                "tcode-agent://opencode/anthropic/claude-opus-4-5",
            ),
            (
                model(ProviderKind::Codex, None, "GPT-6.1-Sol[1m](fast)"),
                "tcode-agent://codex/GPT-6.1-Sol%5B1m%5D%28fast%29",
            ),
            (
                MentionRef::Agent {
                    target: AgentTarget::HarnessDefault {
                        provider: ProviderKind::Codex,
                        profile_id: None,
                    },
                    machine: None,
                },
                "tcode-agent://codex",
            ),
            (
                MentionRef::Agent {
                    target: AgentTarget::Acp {
                        agent_id: "devin".into(),
                        model: None,
                    },
                    machine: None,
                },
                "tcode-agent://acp/devin",
            ),
            (
                MentionRef::Agent {
                    target: AgentTarget::Acp {
                        agent_id: "devin".into(),
                        model: Some("anthropic/sonnet".into()),
                    },
                    machine: Some("mac".into()),
                },
                "tcode-agent://acp/devin?model=anthropic%2Fsonnet&machine=mac",
            ),
            (
                MentionRef::Agent {
                    target: AgentTarget::Collaboration("delivery".into()),
                    machine: None,
                },
                "tcode-agent://collab/delivery",
            ),
            (
                MentionRef::DecodedPath("src/my (file)#1.rs".into()),
                "src/my%20%28file%29%231.rs",
            ),
        ];
        for (target, expected) in cases {
            assert_eq!(target.url(), expected, "{target:?}");
            assert_eq!(MentionRef::parse(expected), Some(target), "{expected}");
        }
    }

    #[test]
    fn an_account_is_in_the_url_only_when_it_is_not_the_harness_builtin() {
        let builtin = Settings::builtin_profile_id(ProviderKind::ClaudeCode);
        assert_eq!(
            model(ProviderKind::ClaudeCode, Some(builtin), "claude-opus-4-5").url(),
            "tcode-agent://claude/claude-opus-4-5"
        );
        assert_eq!(
            MentionRef::parse("tcode-agent://claude/claude-opus-4-5"),
            Some(model(ProviderKind::ClaudeCode, None, "claude-opus-4-5"))
        );
    }

    #[test]
    fn an_unknown_query_parameter_is_ignored_and_a_misplaced_one_is_refused() {
        assert_eq!(
            MentionRef::parse("tcode-agent://codex/gpt-5.4?dialect=brief"),
            Some(model(ProviderKind::Codex, None, "gpt-5.4"))
        );
        for refused in [
            "tcode-agent://",
            "tcode-agent://unknown/model",
            "tcode-agent://acp",
            "tcode-agent://acp/",
            "tcode-agent://acp/devin/extra",
            "tcode-agent://acp/devin?profile=work",
            "tcode-agent://collab/delivery?model=x",
            "tcode-agent://collab",
            "tcode-agent://codex/gpt-5.4?model=x",
            "tcode-agent://codex/gpt-5.4?profile=a&profile=b",
            "tcode-agent://codex/gpt-5.4#frag",
            "tcode-agent://codex/%ZZ",
            "tcode-project://p1#2",
            "https://example.com/codex/gpt-5.4",
            "mailto:someone@example.com",
        ] {
            assert_eq!(MentionRef::parse(refused), None, "{refused}");
        }
    }

    #[test]
    fn a_label_survives_the_markdown_it_is_written_into() {
        let target = MentionRef::thread("t1");
        for label in [
            "Fix *panic* in [PR #1]",
            "a\nb",
            "trailing \\",
            "`code` ~~gone~~ <tag> &amp;",
            "_underscored_",
        ] {
            let written = link(label, &target);
            let found = mentions(&written);
            assert_eq!(found.len(), 1, "{written}");
            assert_eq!(found[0].range, 0..written.len(), "{written}");
            assert_eq!(found[0].target, target, "{written}");
            assert_eq!(
                found[0].label,
                label.split_whitespace().collect::<Vec<_>>().join(" "),
                "{written}"
            );
        }
    }

    #[test]
    fn a_bracket_after_a_word_is_an_index_not_a_mention() {
        assert!(mentions("callbacks[@key](key)").is_empty());
        assert!(mentions("plain [text](src/lib.rs) stays a link").is_empty());
        assert_eq!(mentions("see [@notes](src/lib.rs)").len(), 1);
    }

    #[test]
    fn stripping_unwraps_mentions_and_leaves_other_links_alone() {
        assert_eq!(
            strip_mentions(
                "ask [@GPT-5.4 \\[fast\\]](tcode-agent://codex/gpt-5.4) about \
                 [@Release notes](tcode-thread://rel-1) and [docs](https://example.com)"
            ),
            "ask @GPT-5.4 [fast] about @Release notes and [docs](https://example.com)"
        );
    }

    #[test]
    fn ranking_requires_two_chars_word_starts_and_respects_qualifiers_and_the_cap() {
        struct Entry {
            id: &'static str,
            model_name: &'static str,
            model_id: Option<&'static str>,
            provider_key: &'static str,
            provider_name: &'static str,
            profile_name: Option<&'static str>,
            favorite: bool,
        }
        let entries = [
            Entry {
                id: "claude:opus",
                model_name: "Claude Opus 4.5",
                model_id: Some("claude-opus-4-5"),
                provider_key: "claude",
                provider_name: "Claude Code",
                profile_name: Some("Claude Code"),
                favorite: false,
            },
            Entry {
                id: "opencode:opus",
                model_name: "Claude Opus 4.5",
                model_id: Some("anthropic/claude-opus-4-5"),
                provider_key: "opencode",
                provider_name: "OpenCode",
                profile_name: Some("OpenCode"),
                favorite: true,
            },
            Entry {
                id: "codex:gpt",
                model_name: "GPT-5.4",
                model_id: Some("gpt-5.4"),
                provider_key: "codex",
                provider_name: "Codex",
                profile_name: Some("Work"),
                favorite: false,
            },
        ];
        let rank = |query: &str| {
            rank_agents(&entries, query, |entry| AgentCandidate {
                model_name: entry.model_name.into(),
                model_id: entry.model_id.map(str::to_owned),
                provider_key: entry.provider_key,
                provider_name: entry.provider_name.into(),
                profile_name: entry.profile_name.map(str::to_owned),
                acp_agent_name: None,
                acp_agent_id: None,
                favorite: entry.favorite,
                is_default: false,
            })
            .into_iter()
            .map(|index| entries[index].id)
            .collect::<Vec<_>>()
        };

        assert!(rank("").is_empty());
        assert!(rank("g").is_empty());
        assert!(rank("agent").is_empty());
        assert!(rank("pus").is_empty());
        assert_eq!(rank("opus"), vec!["opencode:opus", "claude:opus"]);
        assert_eq!(rank("opus:opencode"), vec!["opencode:opus"]);
        assert_eq!(rank("gpt-5"), vec!["codex:gpt"]);
        assert_eq!(rank("gpt:work"), vec!["codex:gpt"]);
        for joined in ["opus4.5", "opus45", "claudeopus4", "claude4.5", "op4.5"] {
            assert_eq!(
                rank(joined),
                vec!["opencode:opus", "claude:opus"],
                "{joined}"
            );
        }
        assert_eq!(rank("gpt5.4"), vec!["codex:gpt"]);
        assert!(rank("clop").is_empty());
        assert!(rank("opus5.6").is_empty());
        assert!(rank("..").is_empty());

        let many: Vec<String> = (0..12).map(|index| format!("GPT-5.{index}")).collect();
        let capped = rank_agents(&many, "gpt", |name| AgentCandidate {
            model_name: name.clone(),
            model_id: Some(name.to_lowercase()),
            provider_key: "codex",
            provider_name: "Codex".into(),
            profile_name: None,
            acp_agent_name: None,
            acp_agent_id: None,
            favorite: false,
            is_default: false,
        });
        assert_eq!(capped.len(), AGENT_MENTION_LIMIT);
    }
}
