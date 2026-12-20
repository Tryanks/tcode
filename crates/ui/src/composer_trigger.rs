use std::ops::Range;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TriggerKind {
    Path,
    SlashCommand,
    SlashModel,
    Skill,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ComposerTrigger {
    pub kind: TriggerKind,
    pub query: String,
    pub range: Range<usize>,
}

fn is_ws(b: u8) -> bool {
    matches!(b, b' ' | b'\n' | b'\t' | b'\r')
}

pub fn detect_composer_trigger(text: &str, cursor: usize) -> Option<ComposerTrigger> {
    let prefix = &text[..cursor];

    if let Some(rest) = prefix.strip_prefix('/') {
        if !rest.bytes().any(is_ws) {
            if rest.contains('/') {
                return None;
            }
            if rest.eq_ignore_ascii_case("model") {
                return Some(ComposerTrigger {
                    kind: TriggerKind::SlashModel,
                    query: String::new(),
                    range: 0..cursor,
                });
            }
            return Some(ComposerTrigger {
                kind: TriggerKind::SlashCommand,
                query: rest.to_string(),
                range: 0..cursor,
            });
        }
        if let Some(after) = prefix.strip_prefix("/model")
            && after.starts_with(|c: char| c.is_whitespace())
        {
            return Some(ComposerTrigger {
                kind: TriggerKind::SlashModel,
                query: after.trim().to_string(),
                range: 0..cursor,
            });
        }
    }

    let bytes = text.as_bytes();
    let mut token_start = cursor;
    while token_start > 0 && !is_ws(bytes[token_start - 1]) {
        token_start -= 1;
    }
    let token = &text[token_start..cursor];
    if let Some(query) = token.strip_prefix('$') {
        return Some(ComposerTrigger {
            kind: TriggerKind::Skill,
            query: query.to_string(),
            range: token_start..cursor,
        });
    }
    if let Some(query) = token.strip_prefix('@') {
        return Some(ComposerTrigger {
            kind: TriggerKind::Path,
            query: query.to_string(),
            range: token_start..cursor,
        });
    }
    None
}

pub fn basename(path: &str) -> &str {
    let idx = path.rfind(['/', '\\']).map(|i| i + 1).unwrap_or(0);
    &path[idx..]
}

fn escape_markdown_link_label(label: &str) -> String {
    label
        .replace('\\', "\\\\")
        .replace('[', "\\[")
        .replace(']', "\\]")
}

fn encode_uri(s: &str) -> String {
    const KEEP: &[u8] =
        b"ABCDEFGHIJKLMNOPQRSTUVWXYZabcdefghijklmnopqrstuvwxyz0123456789-_.!~*'();,/?:@&=+$#";
    let mut out = String::with_capacity(s.len());
    for &b in s.as_bytes() {
        if KEEP.contains(&b) {
            out.push(b as char);
        } else {
            out.push('%');
            out.push_str(&format!("{b:02X}"));
        }
    }
    out
}

fn encode_markdown_link_destination(path: &str) -> String {
    encode_uri(path)
        .replace('(', "%28")
        .replace(')', "%29")
        .replace('#', "%23")
        .replace('?', "%3F")
        .replace('\\', "%5C")
}

const MENTION_LINK_SCHEMES: &[&str] = &[crate::markdown::THREAD_SCHEME];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct MentionLink<'a> {
    pub(crate) label: String,
    pub(crate) destination: &'a str,
    pub(crate) len: usize,
}

pub fn serialize_composer_file_link(path: &str) -> String {
    let label = escape_markdown_link_label(basename(path));
    let dest = encode_markdown_link_destination(path);
    format!("[{label}]({dest})")
}

pub fn serialize_composer_thread_link(thread_id: &str, title: &str) -> String {
    let label = escape_markdown_link_label(title);
    let url = crate::markdown::OpenThreadAnchor {
        thread_id: thread_id.to_owned(),
        position: None,
    }
    .url();
    format!("[@{label}]({url})")
}

pub(crate) fn parse_mention_link(text: &str) -> Option<MentionLink<'_>> {
    let rest = text.strip_prefix('[')?;
    let mut label = String::new();
    let mut chars = rest.char_indices().peekable();
    let mut close_bracket = None;
    while let Some((index, ch)) = chars.next() {
        match ch {
            '\n' | '\r' | '[' => return None,
            '\\' => match chars.peek().copied() {
                Some((_, escaped @ ('\\' | '[' | ']'))) => {
                    chars.next();
                    label.push(escaped);
                }
                _ => label.push('\\'),
            },
            ']' => {
                close_bracket = Some(index);
                break;
            }
            _ => label.push(ch),
        }
    }
    let close_bracket = close_bracket?;
    if label.is_empty() {
        return None;
    }
    let after_open_paren = rest[close_bracket + 1..].strip_prefix('(')?;
    let close_paren = after_open_paren.find(')')?;
    let destination = &after_open_paren[..close_paren];
    if destination.is_empty()
        || destination
            .bytes()
            .any(|b| b <= b' ' || matches!(b, b'(' | b')' | b'<' | b'>' | b'\\'))
    {
        return None;
    }
    let len = 1 + close_bracket + 1 + 1 + close_paren + 1;
    let raw = &text[..len];
    let recognized = MENTION_LINK_SCHEMES.iter().any(|scheme| {
        destination
            .strip_prefix(scheme)
            .is_some_and(|tail| !tail.is_empty())
    }) || is_composer_file_link(raw, destination);
    recognized.then_some(MentionLink {
        label,
        destination,
        len,
    })
}

fn is_composer_file_link(raw: &str, destination: &str) -> bool {
    if destination.contains("://") || destination.starts_with("mailto:") {
        return false;
    }
    let Ok(decoded) = percent_encoding::percent_decode_str(destination).decode_utf8() else {
        return false;
    };
    !decoded.is_empty() && serialize_composer_file_link(&decoded) == raw
}

pub(crate) fn mention_input_content(text: &str) -> gpui_base::input::InputContent {
    let mut content = gpui_base::input::InputContent::new(text.to_owned());
    let mut index = 0;
    let mut prev_char: Option<char> = None;
    while let Some(ch) = text[index..].chars().next() {
        if ch == '['
            && !prev_char.is_some_and(|prev| prev.is_ascii_alphanumeric() || prev == '_')
            && let Some(link) = parse_mention_link(&text[index..])
        {
            let raw = &text[index..index + link.len];
            let token =
                gpui_base::input::InlineToken::new(link.destination.to_owned(), raw.to_owned())
                    .with_label(link.label);
            if let Ok(updated) = content.clone().with_token(index..index + link.len, token) {
                content = updated;
            }
            index += link.len;
            prev_char = Some(')');
            continue;
        }
        index += ch.len_utf8();
        prev_char = Some(ch);
    }
    content
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn file_links_preserve_paths_without_creating_markdown_or_url_syntax() {
        for (path, expected) in [
            ("src/main.rs", "[main.rs](src/main.rs)"),
            ("my file.txt", "[my file.txt](my%20file.txt)"),
            ("a(b).js", "[a(b).js](a%28b%29.js)"),
            ("weird#name?.md", "[weird#name?.md](weird%23name%3F.md)"),
            (
                r"C:\src\[稿].md",
                r"[\[稿\].md](C:%5Csrc%5C%5B%E7%A8%BF%5D.md)",
            ),
            ("100%.txt", "[100%.txt](100%25.txt)"),
        ] {
            assert_eq!(serialize_composer_file_link(path), expected, "{path}");
        }
    }
}
