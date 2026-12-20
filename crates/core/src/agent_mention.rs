use agent::ProviderKind;

use crate::settings::{Settings, provider_from_key, provider_key, provider_label};

pub const AGENT_SCHEME: &str = "tcode-agent://";
pub const AGENT_MENTION_LIMIT: usize = 8;

const THREAD_SCHEME: &str = "tcode-thread://";
const EXACT_NAME_SCORE: i32 = -1000;
const FAVORITE_SCORE_BOOST: i32 = 24;
const DEFAULT_SCORE_BOOST: i32 = 4;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct AgentMentionRef {
    pub provider: ProviderKind,
    pub profile_id: Option<String>,
    pub acp_agent_id: Option<String>,
    pub model: Option<String>,
}

impl AgentMentionRef {
    pub fn to_url(&self) -> String {
        if self.provider == ProviderKind::Acp {
            let agent_id = self
                .acp_agent_id
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
                .unwrap_or_default();
            let mut url = format!("{AGENT_SCHEME}acp/{}", percent_encode(agent_id, false));
            if let Some(model) = self
                .model
                .as_deref()
                .map(str::trim)
                .filter(|id| !id.is_empty())
            {
                url.push_str("?model=");
                url.push_str(&percent_encode(model, false));
            }
            return url;
        }

        let mut url = format!("{AGENT_SCHEME}{}", provider_key(self.provider));
        if let Some(model) = self
            .model
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty())
        {
            url.push('/');
            url.push_str(&percent_encode(model, true));
        }
        if let Some(profile) = self
            .profile_id
            .as_deref()
            .map(str::trim)
            .filter(|id| !id.is_empty() && !Settings::is_builtin_profile_id(id))
        {
            url.push_str("?profile=");
            url.push_str(&percent_encode(profile, false));
        }
        url
    }

    pub fn parse_url(url: &str) -> Option<Self> {
        let rest = url.strip_prefix(AGENT_SCHEME)?;
        if rest.is_empty() || rest.contains('#') {
            return None;
        }
        let (path, query) = match rest.split_once('?') {
            Some((path, query)) => (path, Some(query)),
            None => (rest, None),
        };
        let (provider_raw, remainder) = match path.split_once('/') {
            Some((head, tail)) => (head, Some(tail)),
            None => (path, None),
        };
        let provider = provider_from_key(provider_raw)?;

        let mut profile_param: Option<String> = None;
        let mut model_param: Option<String> = None;
        if let Some(query) = query {
            if query.is_empty() {
                return None;
            }
            for pair in query.split('&') {
                let (key, value) = pair.split_once('=')?;
                let decoded = percent_decode(value)?;
                if decoded.is_empty() {
                    return None;
                }
                match key {
                    "profile" => {
                        if profile_param.is_some() {
                            return None;
                        }
                        profile_param = Some(decoded);
                    }
                    "model" => {
                        if model_param.is_some() {
                            return None;
                        }
                        model_param = Some(decoded);
                    }
                    _ => return None,
                }
            }
        }

        if provider == ProviderKind::Acp {
            if profile_param.is_some() {
                return None;
            }
            let agent_raw = remainder.filter(|s| !s.is_empty() && !s.contains('/'))?;
            let acp_agent_id = percent_decode(agent_raw).filter(|s| !s.is_empty())?;
            return Some(Self {
                provider,
                profile_id: None,
                acp_agent_id: Some(acp_agent_id),
                model: model_param,
            });
        }

        if model_param.is_some() {
            return None;
        }
        let model = match remainder {
            None => None,
            Some("") => return None,
            Some(raw) => Some(percent_decode(raw).filter(|s| !s.is_empty())?),
        };
        let profile_id = profile_param.filter(|id| !Settings::is_builtin_profile_id(id));
        Some(Self {
            provider,
            profile_id,
            acp_agent_id: None,
            model,
        })
    }

    pub fn display_summary(&self) -> String {
        if self.provider == ProviderKind::Acp {
            let agent = self.acp_agent_id.as_deref().unwrap_or_default();
            return match self.model.as_deref() {
                Some(model) => format!("ACP · {agent} · {model}"),
                None => format!("ACP · {agent}"),
            };
        }
        let provider = match self.profile_id.as_deref() {
            Some(profile) => format!("{} ({profile})", provider_label(self.provider)),
            None => provider_label(self.provider).to_owned(),
        };
        match self.model.as_deref() {
            Some(model) => format!("{provider} · {model}"),
            None => provider,
        }
    }

    pub fn start_thread_hint(&self) -> String {
        let mut parts = vec![format!("provider: \"{}\"", provider_key(self.provider))];
        if self.provider == ProviderKind::Acp {
            if let Some(agent) = &self.acp_agent_id {
                parts.push(format!("acp_agent: \"{agent}\""));
            }
            if let Some(model) = &self.model {
                parts.push(format!("options: {{\"acp:model\": \"{model}\"}}"));
            }
        } else {
            if let Some(profile) = &self.profile_id {
                parts.push(format!("profile: \"{profile}\""));
            }
            if let Some(model) = &self.model {
                parts.push(format!("model: \"{model}\""));
            }
        }
        parts.join(", ")
    }
}

pub struct AgentMentionCandidate {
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

pub fn rank_agent_mentions<T>(
    candidates: &[T],
    query: &str,
    to_searchable: impl Fn(&T) -> AgentMentionCandidate,
) -> Vec<usize> {
    let queries = mention_search_queries(query);
    if queries.is_empty() {
        return Vec::new();
    }
    let searchable: Vec<AgentMentionCandidate> = candidates.iter().map(to_searchable).collect();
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

pub fn strip_mention_links(text: &str) -> String {
    if !text.contains("[@") {
        return text.to_owned();
    }
    let bytes = text.as_bytes();
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    while cursor < bytes.len() {
        if bytes[cursor] == b'['
            && bytes.get(cursor + 1) == Some(&b'@')
            && let Some((label, end)) = parse_mention_link(text, cursor)
        {
            out.push_str(&label);
            cursor = end;
            continue;
        }
        let ch = text[cursor..].chars().next().unwrap();
        out.push(ch);
        cursor += ch.len_utf8();
    }
    out
}

fn parse_mention_link(text: &str, start: usize) -> Option<(String, usize)> {
    let bytes = text.as_bytes();
    let mut index = start + 2;
    let mut label = String::new();
    let mut closed = false;
    while index < bytes.len() {
        if bytes[index] == b'\\' && index + 1 < bytes.len() {
            let escaped = text[index + 1..].chars().next()?;
            label.push(escaped);
            index += 1 + escaped.len_utf8();
            continue;
        }
        if bytes[index] == b']' {
            closed = true;
            index += 1;
            break;
        }
        let ch = text[index..].chars().next()?;
        label.push(ch);
        index += ch.len_utf8();
    }
    if !closed || bytes.get(index) != Some(&b'(') {
        return None;
    }
    let url_start = index + 1;
    let url_end_rel = text[url_start..].find(')')?;
    let url = &text[url_start..url_start + url_end_rel];
    if !url.starts_with(AGENT_SCHEME) && !url.starts_with(THREAD_SCHEME) {
        return None;
    }
    Some((label, url_start + url_end_rel + 1))
}

fn mention_search_queries(query: &str) -> Vec<String> {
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
    candidate: &AgentMentionCandidate,
    normalized_query: &str,
    tokens: &[&str],
) -> Option<i32> {
    let fields: [Option<String>; 7] = [
        non_empty_lower(&candidate.model_name),
        candidate.acp_agent_name.as_deref().and_then(non_empty_lower),
        candidate.profile_name.as_deref().and_then(non_empty_lower),
        non_empty_lower(&candidate.provider_name),
        non_empty_lower(candidate.provider_key),
        candidate.model_id.as_deref().and_then(non_empty_lower),
        candidate.acp_agent_id.as_deref().and_then(non_empty_lower),
    ];

    let haystack = fields
        .iter()
        .flatten()
        .map(String::as_str)
        .collect::<Vec<_>>()
        .join(" ");
    if !tokens
        .iter()
        .all(|token| contains_word_start(&haystack, token))
    {
        return None;
    }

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
    None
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

fn percent_encode(input: &str, keep_slash: bool) -> String {
    let mut out = String::with_capacity(input.len());
    for &b in input.as_bytes() {
        let keep = b.is_ascii_alphanumeric()
            || matches!(b, b'-' | b'.' | b'_' | b'~' | b':')
            || (keep_slash && b == b'/');
        if keep {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

fn percent_decode(input: &str) -> Option<String> {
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

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn agent_mention_urls_round_trip_native_custom_profile_slash_slugs_and_acp() {
        let cases = [
            (
                AgentMentionRef {
                    provider: ProviderKind::Codex,
                    profile_id: None,
                    acp_agent_id: None,
                    model: Some("gpt-5.4".into()),
                },
                "tcode-agent://codex/gpt-5.4",
            ),
            (
                AgentMentionRef {
                    provider: ProviderKind::ClaudeCode,
                    profile_id: Some("work".into()),
                    acp_agent_id: None,
                    model: Some("claude-opus-4-5".into()),
                },
                "tcode-agent://claude/claude-opus-4-5?profile=work",
            ),
            (
                AgentMentionRef {
                    provider: ProviderKind::OpenCode,
                    profile_id: None,
                    acp_agent_id: None,
                    model: Some("anthropic/claude-opus-4-5".into()),
                },
                "tcode-agent://opencode/anthropic/claude-opus-4-5",
            ),
            (
                AgentMentionRef {
                    provider: ProviderKind::Codex,
                    profile_id: None,
                    acp_agent_id: None,
                    model: Some("GPT-6.1-Sol[1m](fast)".into()),
                },
                "tcode-agent://codex/GPT-6.1-Sol%5B1m%5D%28fast%29",
            ),
            (
                AgentMentionRef {
                    provider: ProviderKind::Codex,
                    profile_id: None,
                    acp_agent_id: None,
                    model: None,
                },
                "tcode-agent://codex",
            ),
            (
                AgentMentionRef {
                    provider: ProviderKind::Acp,
                    profile_id: None,
                    acp_agent_id: Some("devin".into()),
                    model: None,
                },
                "tcode-agent://acp/devin",
            ),
            (
                AgentMentionRef {
                    provider: ProviderKind::Acp,
                    profile_id: None,
                    acp_agent_id: Some("devin".into()),
                    model: Some("anthropic/sonnet".into()),
                },
                "tcode-agent://acp/devin?model=anthropic%2Fsonnet",
            ),
        ];

        for (mention, expected_url) in cases {
            let url = mention.to_url();
            assert_eq!(url, expected_url);
            assert_eq!(AgentMentionRef::parse_url(&url), Some(mention));
        }

        let builtin = AgentMentionRef {
            provider: ProviderKind::ClaudeCode,
            profile_id: Some("claude".into()),
            acp_agent_id: None,
            model: Some("claude-opus-4-5".into()),
        };
        assert_eq!(builtin.to_url(), "tcode-agent://claude/claude-opus-4-5");

        for invalid in [
            "tcode-agent://",
            "tcode-agent://unknown/model",
            "tcode-agent://acp",
            "tcode-agent://acp/",
            "tcode-agent://acp/devin/extra",
            "tcode-agent://acp/devin?profile=work",
            "tcode-agent://codex/gpt-5.4?model=x",
            "tcode-agent://codex/gpt-5.4#frag",
            "tcode-agent://codex/%ZZ",
            "https://example.com/codex/gpt-5.4",
        ] {
            assert_eq!(AgentMentionRef::parse_url(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn ranking_requires_two_chars_word_starts_and_respects_provider_qualifiers_and_cap() {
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
        let rank = |q: &str| {
            rank_agent_mentions(&entries, q, |e| AgentMentionCandidate {
                model_name: e.model_name.into(),
                model_id: e.model_id.map(str::to_owned),
                provider_key: e.provider_key,
                provider_name: e.provider_name.into(),
                profile_name: e.profile_name.map(str::to_owned),
                acp_agent_name: None,
                acp_agent_id: None,
                favorite: e.favorite,
                is_default: false,
            })
            .into_iter()
            .map(|i| entries[i].id)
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

        let many: Vec<String> = (0..12).map(|i| format!("GPT-5.{i}")).collect();
        let capped = rank_agent_mentions(&many, "gpt", |name| AgentMentionCandidate {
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

    #[test]
    fn strip_mention_links_unwraps_agent_and_thread_links_only() {
        assert_eq!(
            strip_mention_links(
                "ask [@GPT-5.4 \\[fast\\]](tcode-agent://codex/gpt-5.4) about [@Release notes](tcode-thread://rel-1) and [docs](https://example.com)"
            ),
            "ask GPT-5.4 [fast] about Release notes and [docs](https://example.com)"
        );
    }
}
