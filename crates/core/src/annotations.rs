use std::collections::HashMap;
use std::sync::Arc;

use agent::ItemContent;
use serde::{Deserialize, Serialize};

use crate::session::{EntryContent, TimelineEntry};

pub const ANNOTATION_SCHEME: &str = "tcode-annotation://";
pub const MAX_ANNOTATION_TEXT_CHARS: usize = 4_000;
pub const MAX_ANNOTATION_COMMENT_CHARS: usize = 4_000;

const BLOCK_OPEN: &str = "<annotations>\n";
const BLOCK_CLOSE: &str = "\n</annotations>";
const MODEL_INSTRUCTIONS: &str = "The user annotated parts of your earlier messages: each annotation is the text they selected and, optionally, their comment on it. Take them into account in your answer. When you refer to one, write \"Annotation N\" (for example \"Annotation 1\"), in any language.";

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct Annotation {
    pub entry_id: String,
    pub source: String,
    pub text: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub comment: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub offset: Option<usize>,
}

impl Annotation {
    pub fn new(
        entry_id: impl Into<String>,
        message_number: Option<usize>,
        text: &str,
        comment: Option<&str>,
        offset: Option<usize>,
    ) -> Option<Self> {
        let entry_id = entry_id.into();
        if entry_id.is_empty() {
            return None;
        }
        let normalized = normalize_selection_text(text);
        if normalized.is_empty() {
            return None;
        }
        let comment = comment.and_then(normalize_comment);
        Some(Self {
            entry_id,
            source: annotation_source(message_number),
            text: cap_selection_text(&normalized),
            comment,
            offset,
        })
    }
}

pub fn annotation_source(message_number: Option<usize>) -> String {
    match message_number.filter(|number| *number > 0) {
        Some(number) => format!("Assistant message · #{number}"),
        None => "Assistant message".to_owned(),
    }
}

pub fn normalize_selection_text(text: &str) -> String {
    let mut out = String::with_capacity(text.len());
    let mut chars = text.chars().peekable();
    while let Some(ch) = chars.next() {
        match ch {
            '\r' => {
                if chars.peek() == Some(&'\n') {
                    chars.next();
                }
                out.push('\n');
            }
            '\u{00A0}' => out.push(' '),
            '\u{200B}' | '\u{FEFF}' => {}
            other => out.push(other),
        }
    }
    out.trim().to_owned()
}

pub fn cap_selection_text(text: &str) -> String {
    if text.chars().count() <= MAX_ANNOTATION_TEXT_CHARS {
        return text.to_owned();
    }
    let truncated: String = text.chars().take(MAX_ANNOTATION_TEXT_CHARS).collect();
    format!("{}… (selection truncated)", truncated.trim_end())
}

pub fn normalize_comment(comment: &str) -> Option<String> {
    let text = normalize_selection_text(comment);
    if text.is_empty() {
        return None;
    }
    if text.chars().count() <= MAX_ANNOTATION_COMMENT_CHARS {
        return Some(text);
    }
    let truncated: String = text.chars().take(MAX_ANNOTATION_COMMENT_CHARS).collect();
    Some(format!("{}…", truncated.trim_end()))
}

fn escape_attr(value: &str) -> String {
    value
        .replace('&', "&amp;")
        .replace('"', "&quot;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
}

fn unescape_attr(value: &str) -> String {
    value
        .replace("&gt;", ">")
        .replace("&lt;", "<")
        .replace("&quot;", "\"")
        .replace("&amp;", "&")
}

fn escape_body(value: &str) -> String {
    value.replace('&', "&amp;").replace('<', "&lt;")
}

fn unescape_body(value: &str) -> String {
    value.replace("&lt;", "<").replace("&amp;", "&")
}

pub fn annotations_block(annotations: &[Annotation]) -> String {
    let mut items = Vec::new();
    for annotation in annotations {
        let text = cap_selection_text(&normalize_selection_text(&annotation.text));
        if text.is_empty() {
            continue;
        }
        let comment = annotation.comment.as_deref().and_then(normalize_comment);
        let source = if annotation.source.is_empty() {
            "Assistant message"
        } else {
            &annotation.source
        };
        let at = annotation
            .offset
            .map(|offset| format!(" at=\"{offset}\""))
            .unwrap_or_default();
        let comment_xml = comment
            .map(|comment| format!("\n<comment>\n{}\n</comment>", escape_body(&comment)))
            .unwrap_or_default();
        items.push(format!(
            "<annotation n=\"{}\" source=\"{}\" entry=\"{}\"{}>\n<selected>\n{}\n</selected>{}\n</annotation>",
            items.len() + 1,
            escape_attr(source),
            escape_attr(&annotation.entry_id),
            at,
            escape_body(&text),
            comment_xml,
        ));
    }
    if items.is_empty() {
        return String::new();
    }
    format!(
        "<annotations>\n{MODEL_INSTRUCTIONS}\n{}\n</annotations>",
        items.join("\n")
    )
}

pub fn append_annotations_to_prompt(prompt: &str, annotations: &[Annotation]) -> String {
    let block = annotations_block(annotations);
    if block.is_empty() {
        return prompt.to_owned();
    }
    let prompt = prompt.trim();
    if prompt.is_empty() {
        block
    } else {
        format!("{prompt}\n\n{block}")
    }
}

fn find_block_range(text: &str) -> Option<(usize, usize)> {
    let start = text.find(BLOCK_OPEN)?;
    let body_start = start + BLOCK_OPEN.len();
    let close_rel = text[body_start..].find(BLOCK_CLOSE)?;
    let end = body_start + close_rel + BLOCK_CLOSE.len();
    Some((start, end))
}

fn parse_attr(tag: &str, name: &str) -> Option<String> {
    let needle = format!("{name}=\"");
    let start = tag.find(&needle)? + needle.len();
    let rest = &tag[start..];
    let end = rest.find('"')?;
    Some(unescape_attr(&rest[..end]))
}

fn parse_section<'a>(item: &'a str, open: &str, close: &str) -> Option<&'a str> {
    let start = item.find(open)? + open.len();
    let rest = &item[start..];
    let end = rest.find(close)?;
    Some(&rest[..end])
}

pub fn parse_annotations(text: &str) -> Vec<Annotation> {
    let Some((start, end)) = find_block_range(text) else {
        return Vec::new();
    };
    let mut cursor = &text[start..end];
    let mut out = Vec::new();
    while let Some(item_start) = cursor.find("<annotation ") {
        let after_open = &cursor[item_start..];
        let Some(tag_end) = after_open.find('>') else {
            break;
        };
        let tag = &after_open[..tag_end];
        let body = &after_open[tag_end + 1..];
        let Some(item_end) = body.find("\n</annotation>") else {
            break;
        };
        let item_body = &body[..item_end];
        let entry_id = parse_attr(tag, "entry").unwrap_or_default();
        let source = parse_attr(tag, "source").unwrap_or_else(|| "Assistant message".to_owned());
        let offset = parse_attr(tag, "at").and_then(|value| value.parse().ok());
        if let Some(selected) = parse_section(item_body, "\n<selected>\n", "\n</selected>") {
            let comment = parse_section(item_body, "\n<comment>\n", "\n</comment>")
                .map(unescape_body)
                .filter(|comment| !comment.is_empty());
            out.push(Annotation {
                entry_id,
                source,
                text: unescape_body(selected),
                comment,
                offset,
            });
        }
        cursor = &body[item_end + "\n</annotation>".len()..];
    }
    out
}

pub fn strip_annotations(text: &str) -> String {
    let Some((start, end)) = find_block_range(text) else {
        return text.to_owned();
    };
    let before = text[..start].trim_end_matches('\n');
    let after = text[end..].trim_start_matches('\n');
    match (before.is_empty(), after.is_empty()) {
        (true, true) => String::new(),
        (true, false) => after.to_owned(),
        (false, true) => before.to_owned(),
        (false, false) => format!("{before}\n\n{after}"),
    }
}

fn percent_encode(input: &str) -> String {
    let mut out = String::with_capacity(input.len());
    for byte in input.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'_' | b'.' | b'~') {
            out.push(byte as char);
        } else {
            out.push('%');
            out.push(hex_digit(byte >> 4));
            out.push(hex_digit(byte & 0x0F));
        }
    }
    out
}

fn hex_digit(nibble: u8) -> char {
    match nibble {
        0..=9 => (b'0' + nibble) as char,
        _ => (b'A' + (nibble - 10)) as char,
    }
}

fn hex_value(byte: u8) -> Option<u8> {
    match byte {
        b'0'..=b'9' => Some(byte - b'0'),
        b'a'..=b'f' => Some(byte - b'a' + 10),
        b'A'..=b'F' => Some(byte - b'A' + 10),
        _ => None,
    }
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

pub fn annotation_uri(user_entry_id: &str, index: usize) -> String {
    format!(
        "{ANNOTATION_SCHEME}{}/{index}",
        percent_encode(user_entry_id)
    )
}

pub fn parse_annotation_uri(uri: &str) -> Option<(String, usize)> {
    let rest = uri.strip_prefix(ANNOTATION_SCHEME)?;
    let (encoded_id, number) = rest.split_once('/')?;
    if encoded_id.is_empty() || number.is_empty() || !number.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    let index = number.parse::<usize>().ok()?;
    if index == 0 {
        return None;
    }
    let user_entry_id = percent_decode(encoded_id)?;
    (!user_entry_id.is_empty()).then_some((user_entry_id, index))
}

pub fn link_annotations(markdown: &str, user_entry_id: &str, count: usize) -> String {
    if count == 0 || !has_annotation_mention(markdown) {
        return markdown.to_owned();
    }
    let mut out = String::with_capacity(markdown.len());
    let bytes = markdown.as_bytes();
    let mut index = 0;
    let mut plain_start = 0;
    while index < bytes.len() {
        if (bytes[index] == b'`' || bytes[index] == b'~')
            && (index == 0 || bytes[index - 1] == b'\n')
        {
            let fence = bytes[index];
            let mut count_fence = 0;
            while index + count_fence < bytes.len() && bytes[index + count_fence] == fence {
                count_fence += 1;
            }
            if count_fence >= 3 {
                replace_citations(
                    &markdown[plain_start..index],
                    user_entry_id,
                    count,
                    &mut out,
                );
                let start = index;
                index += count_fence;
                while index < bytes.len() {
                    if bytes[index] == b'\n' {
                        let line_start = index + 1;
                        let mut close = 0;
                        while line_start + close < bytes.len() && bytes[line_start + close] == fence
                        {
                            close += 1;
                        }
                        if close >= count_fence {
                            index = line_start + close;
                            while index < bytes.len() && bytes[index] != b'\n' {
                                index += 1;
                            }
                            break;
                        }
                    }
                    index += 1;
                }
                out.push_str(&markdown[start..index]);
                plain_start = index;
                continue;
            }
        }
        if bytes[index] == b'`' {
            let mut ticks = 0;
            while index + ticks < bytes.len() && bytes[index + ticks] == b'`' {
                ticks += 1;
            }
            if let Some(close_rel) = find_inline_code_end(&markdown[index + ticks..], ticks) {
                replace_citations(
                    &markdown[plain_start..index],
                    user_entry_id,
                    count,
                    &mut out,
                );
                let end = index + ticks + close_rel + ticks;
                out.push_str(&markdown[index..end]);
                index = end;
                plain_start = index;
                continue;
            }
        }
        if bytes[index] == b'['
            && let Some(end) = find_markdown_link_end(&markdown[index..])
        {
            replace_citations(
                &markdown[plain_start..index],
                user_entry_id,
                count,
                &mut out,
            );
            out.push_str(&markdown[index..index + end]);
            index += end;
            plain_start = index;
            continue;
        }
        index += markdown[index..].chars().next().map_or(1, char::len_utf8);
    }
    replace_citations(&markdown[plain_start..], user_entry_id, count, &mut out);
    out
}

fn find_inline_code_end(text: &str, ticks: usize) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = 0;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            return None;
        }
        if bytes[index] == b'`' {
            let mut run = 0;
            while index + run < bytes.len() && bytes[index + run] == b'`' {
                run += 1;
            }
            if run == ticks {
                return Some(index);
            }
            index += run;
            continue;
        }
        index += 1;
    }
    None
}

fn find_markdown_link_end(text: &str) -> Option<usize> {
    let bytes = text.as_bytes();
    let mut index = 1;
    while index < bytes.len() {
        if bytes[index] == b'\n' {
            return None;
        }
        if bytes[index] == b']' {
            if bytes.get(index + 1) != Some(&b'(') {
                return None;
            }
            let mut url = index + 2;
            while url < bytes.len() {
                if matches!(bytes[url], b'\n' | b' ' | b'\t') {
                    return None;
                }
                if bytes[url] == b')' {
                    return Some(url + 1);
                }
                url += 1;
            }
            return None;
        }
        index += 1;
    }
    None
}

fn has_annotation_mention(text: &str) -> bool {
    let lower = text.to_lowercase();
    lower.contains("annotation ") || lower.contains("anotação ")
}

fn is_word_char(ch: char) -> bool {
    ch.is_alphanumeric() || ch == '_'
}

fn replace_citations(segment: &str, user_entry_id: &str, count: usize, out: &mut String) {
    let mut pos = 0;
    while pos < segment.len() {
        let rest = &segment[pos..];
        let matched = match_citation_prefix(rest).and_then(|prefix_len| {
            let prev = segment[..pos].chars().next_back();
            if prev.is_some_and(is_word_char) {
                return None;
            }
            let after_prefix = &rest[prefix_len..];
            let digit_len = after_prefix
                .bytes()
                .take_while(|byte| byte.is_ascii_digit())
                .count();
            if digit_len == 0 {
                return None;
            }
            let after_digits = &after_prefix[digit_len..];
            if after_digits.chars().next().is_some_and(is_word_char) {
                return None;
            }
            let num = after_prefix[..digit_len].parse::<usize>().ok()?;
            (1..=count)
                .contains(&num)
                .then_some((prefix_len + digit_len, num))
        });
        if let Some((len, num)) = matched {
            let label = &rest[..len];
            out.push('[');
            out.push_str(label);
            out.push_str("](");
            out.push_str(&annotation_uri(user_entry_id, num));
            out.push(')');
            pos += len;
        } else {
            let ch = rest.chars().next().expect("non-empty slice");
            out.push(ch);
            pos += ch.len_utf8();
        }
    }
}

fn match_citation_prefix(text: &str) -> Option<usize> {
    for target in ["annotation ", "anotação "] {
        let mut t_chars = target.chars();
        let mut s_chars = text.char_indices();
        let mut byte_end = 0;
        let mut matched = true;
        for tc in &mut t_chars {
            let Some((ix, sc)) = s_chars.next() else {
                matched = false;
                break;
            };
            let mut lower = sc.to_lowercase();
            let lc = lower.next();
            if lc != Some(tc) || lower.next().is_some() {
                matched = false;
                break;
            }
            byte_end = ix + sc.len_utf8();
        }
        if matched {
            return Some(byte_end);
        }
    }
    None
}

pub fn compact(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_whitespace()).collect()
}

pub fn find_compact(haystack: &str, needle: &str, offset: Option<usize>) -> Option<(usize, usize)> {
    let hay = compact(haystack);
    let want = compact(needle);
    if want.is_empty() {
        return None;
    }
    let want_chars = want.chars().count();
    let mut best: Option<usize> = None;
    let mut search_from = 0;
    while let Some(rel) = hay[search_from..].find(&want) {
        let byte_pos = search_from + rel;
        let char_pos = hay[..byte_pos].chars().count();
        match offset {
            None => {
                best = Some(char_pos);
                break;
            }
            Some(target) if char_pos == target => {
                best = Some(char_pos);
                break;
            }
            Some(target) => {
                if best.is_none_or(|prev| char_pos.abs_diff(target) < prev.abs_diff(target)) {
                    best = Some(char_pos);
                }
            }
        }
        let step = hay[byte_pos..].chars().next().map_or(1, char::len_utf8);
        search_from = byte_pos + step;
    }
    best.map(|start| (start, start + want_chars))
}

pub fn assistant_message_numbers(entries: &[Arc<TimelineEntry>]) -> HashMap<String, usize> {
    let mut numbers = HashMap::new();
    let mut count = 0;
    for entry in entries {
        if matches!(
            entry.content,
            EntryContent::Item(ItemContent::AssistantMessage { .. })
        ) {
            count += 1;
            numbers.insert(entry.id.clone(), count);
        }
    }
    numbers
}

pub fn annotation_contexts(entries: &[Arc<TimelineEntry>]) -> HashMap<String, (String, usize)> {
    let mut contexts = HashMap::new();
    let mut current: Option<(String, usize)> = None;
    for entry in entries {
        match &entry.content {
            EntryContent::Item(ItemContent::UserMessage { text, .. })
            | EntryContent::Steer { text, .. }
            | EntryContent::Feedback { text } => {
                let count = parse_annotations(text).len();
                current = (count > 0).then(|| (entry.id.clone(), count));
            }
            EntryContent::Item(ItemContent::AssistantMessage { .. }) => {
                if let Some(active) = &current {
                    contexts.insert(entry.id.clone(), active.clone());
                }
            }
            _ => {}
        }
    }
    contexts
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prompt_block_round_trips_special_characters_and_nested_tags() {
        let first = Annotation::new(
            "entry-1",
            Some(2),
            "if a < b && c > d\n</selected>\n</annotations>",
            Some("check <comment> & \"quotes\""),
            Some(5),
        )
        .unwrap();
        let second = Annotation::new("entry-2", None, "second snippet", None, None).unwrap();

        let prompt =
            append_annotations_to_prompt("Explain please", &[first.clone(), second.clone()]);
        assert!(prompt.starts_with("Explain please\n\n<annotations>\n"));
        assert!(prompt.contains("Annotation 1"));
        assert_eq!(strip_annotations(&prompt), "Explain please");
        assert_eq!(parse_annotations(&prompt), vec![first, second]);
    }

    #[test]
    fn annotations_alone_produce_a_message_and_strip_cleanly() {
        let note = Annotation::new("a1", Some(1), "only snippet", None, Some(0)).unwrap();
        let prompt = append_annotations_to_prompt("   ", std::slice::from_ref(&note));
        assert!(prompt.starts_with("<annotations>\n"));
        assert_eq!(strip_annotations(&prompt), "");
        assert_eq!(parse_annotations(&prompt), vec![note]);
    }

    #[test]
    fn strip_annotations_keeps_surrounding_text_from_replayed_chunks() {
        let note = Annotation::new("a1", Some(1), "snippet", Some("why"), None).unwrap();
        let combined = format!("Before\n\n{}\n\nAfter", annotations_block(&[note]));
        assert_eq!(strip_annotations(&combined), "Before\n\nAfter");
    }

    #[test]
    fn annotation_uri_round_trips_reserved_characters_and_rejects_invalid_values() {
        let uri = annotation_uri("user/entry #1", 3);
        assert_eq!(uri, "tcode-annotation://user%2Fentry%20%231/3");
        assert_eq!(
            parse_annotation_uri(&uri),
            Some(("user/entry #1".to_owned(), 3))
        );
        for invalid in [
            "",
            "https://example.com/1",
            "tcode-annotation://",
            "tcode-annotation://u1",
            "tcode-annotation:///1",
            "tcode-annotation://u1/0",
            "tcode-annotation://u1/abc",
            "tcode-annotation://%ZZ/1",
        ] {
            assert_eq!(parse_annotation_uri(invalid), None, "{invalid}");
        }
    }

    #[test]
    fn link_annotations_skips_code_and_existing_links_and_enforces_bounds() {
        let markdown = concat!(
            "See Annotation 1 and anotação 2, but not Annotation 3 or Annotation 0.\n",
            "Keep `Annotation 1` and [Annotation 2](https://example.com) and MyAnnotation 1.\n",
            "```md\nAnnotation 1\n```\n",
            "After Annotation 1.",
        );
        let linked = link_annotations(markdown, "u/1", 2);
        assert!(linked.contains("See [Annotation 1](tcode-annotation://u%2F1/1)"));
        assert!(linked.contains("and [anotação 2](tcode-annotation://u%2F1/2)"));
        assert!(linked.contains("not Annotation 3 or Annotation 0."));
        assert!(linked.contains("Keep `Annotation 1`"));
        assert!(linked.contains("[Annotation 2](https://example.com)"));
        assert!(linked.contains("MyAnnotation 1."));
        assert!(linked.contains("```md\nAnnotation 1\n```"));
        assert!(linked.contains("After [Annotation 1](tcode-annotation://u%2F1/1)."));
    }

    #[test]
    fn find_compact_ignores_whitespace_and_prefers_offset_or_nearest() {
        assert_eq!(find_compact("a  b\nc  ab", "a b", None), Some((0, 2)));
        assert_eq!(find_compact("a  b\nc  ab", "a b", Some(3)), Some((3, 5)));
        assert_eq!(find_compact("ab x ab y ab", "ab", Some(4)), Some((3, 5)));
        assert_eq!(find_compact("hello", "   ", None), None);
    }

    #[test]
    fn normalization_and_truncation_preserve_expected_boundaries() {
        assert_eq!(
            normalize_selection_text("  a\u{00A0}b\u{200B}c\r\nd\re  "),
            "a bc\nd\ne"
        );
        assert_eq!(normalize_comment("  \n\t "), None);
        let long = "x".repeat(MAX_ANNOTATION_TEXT_CHARS + 20);
        let capped = cap_selection_text(&long);
        assert!(capped.starts_with(&"x".repeat(MAX_ANNOTATION_TEXT_CHARS)));
        assert!(capped.ends_with("… (selection truncated)"));
        let exact = "y".repeat(MAX_ANNOTATION_TEXT_CHARS);
        assert_eq!(cap_selection_text(&exact), exact);
    }
}
