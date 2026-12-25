use std::collections::HashMap;
use std::ops::Range;

use crate::mention::{percent_decode, percent_encode};

pub const QUOTE_SCHEME: &str = "tcode-quote://";

const EXCERPT_CHARS: usize = 24;

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct QuoteSource {
    pub entry_id: String,
    pub turn: usize,
    pub span: Range<usize>,
}

impl QuoteSource {
    pub fn url(&self) -> String {
        format!(
            "{QUOTE_SCHEME}{}?turn={}&start={}&end={}",
            percent_encode(&self.entry_id, false),
            self.turn,
            self.span.start,
            self.span.end
        )
    }

    pub fn parse(destination: &str) -> Option<Self> {
        let rest = destination.strip_prefix(QUOTE_SCHEME)?;
        let (entry_id, query) = rest.split_once('?')?;
        let entry_id = percent_decode(entry_id).filter(|id| !id.is_empty())?;
        let (mut turn, mut start, mut end) = (None, None, None);
        for pair in query.split('&') {
            let (key, value) = pair.split_once('=')?;
            let slot = match key {
                "turn" => &mut turn,
                "start" => &mut start,
                "end" => &mut end,
                _ => continue,
            };
            if slot.replace(value.parse::<usize>().ok()?).is_some() {
                return None;
            }
        }
        let (start, end) = (start?, end?);
        (start < end).then(|| Self {
            entry_id,
            turn: turn.unwrap_or_default(),
            span: start..end,
        })
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Quote {
    pub range: Range<usize>,
    pub text: String,
    pub source: QuoteSource,
}

pub fn link(text: &str, source: &QuoteSource) -> String {
    let mut out = String::with_capacity(text.len() + 64);
    out.push('[');
    for ch in text.chars() {
        if matches!(ch, '\\' | '[' | ']') {
            out.push('\\');
        }
        out.push(ch);
    }
    out.push_str("](");
    out.push_str(&source.url());
    out.push(')');
    out
}

pub fn quotes(text: &str) -> Vec<Quote> {
    let mut found = Vec::new();
    let mut cursor = 0;
    while let Some(offset) = text[cursor..].find('[') {
        let start = cursor + offset;
        cursor = start + 1;
        let escaped = text[..start]
            .bytes()
            .rev()
            .take_while(|byte| *byte == b'\\')
            .count()
            % 2
            == 1;
        if escaped {
            continue;
        }
        if let Some((quoted, source, end)) = parse_at(text, start) {
            found.push(Quote {
                range: start..end,
                text: quoted,
                source,
            });
            cursor = end;
        }
    }
    found
}

fn parse_at(text: &str, start: usize) -> Option<(String, QuoteSource, usize)> {
    let rest = &text[start + 1..];
    let mut quoted = String::new();
    let mut chars = rest.char_indices().peekable();
    let close = loop {
        let (index, ch) = chars.next()?;
        match ch {
            '[' => return None,
            ']' => break index,
            '\\' => match chars.peek().copied() {
                Some((_, escaped)) if matches!(escaped, '\\' | '[' | ']') => {
                    chars.next();
                    quoted.push(escaped);
                }
                _ => quoted.push('\\'),
            },
            _ => quoted.push(ch),
        }
    };
    let after = rest[close + 1..].strip_prefix('(')?;
    if quoted.is_empty() || !after.starts_with(QUOTE_SCHEME) {
        return None;
    }
    let paren = after.find(')')?;
    let source = QuoteSource::parse(&after[..paren])?;
    Some((quoted, source, start + close + paren + 4))
}

pub fn excerpt(text: &str) -> String {
    let mut chars = text
        .split_whitespace()
        .flat_map(|word| std::iter::once(' ').chain(word.chars().filter(|ch| !ch.is_control())))
        .skip(1);
    let mut out: String = chars.by_ref().take(EXCERPT_CHARS).collect();
    if chars.next().is_some() {
        out.push('…');
    }
    out
}

pub fn strip_quotes(text: &str) -> String {
    let found = quotes(text);
    if found.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for quote in &found {
        out.push_str(&text[cursor..quote.range.start]);
        out.push_str(&excerpt(&quote.text));
        cursor = quote.range.end;
    }
    out.push_str(&text[cursor..]);
    out
}

pub fn fold(text: &str, held: &mut HashMap<String, String>) -> String {
    rewrite(text, |quote| {
        let short = excerpt(&quote.text);
        let url = quote.source.url();
        if short != quote.text || !held.contains_key(&url) {
            held.insert(url, quote.text.clone());
        }
        short
    })
}

pub fn unfold(text: &str, held: &HashMap<String, String>) -> String {
    rewrite(text, |quote| {
        held.get(&quote.source.url())
            .cloned()
            .unwrap_or_else(|| quote.text.clone())
    })
}

fn rewrite(text: &str, mut quoted: impl FnMut(&Quote) -> String) -> String {
    let found = quotes(text);
    if found.is_empty() {
        return text.to_owned();
    }
    let mut out = String::with_capacity(text.len());
    let mut cursor = 0;
    for quote in &found {
        out.push_str(&text[cursor..quote.range.start]);
        out.push_str(&link(&quoted(quote), &quote.source));
        cursor = quote.range.end;
    }
    out.push_str(&text[cursor..]);
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_quote_link_reads_back_as_the_passage_and_source_it_was_written_from() {
        let source = QuoteSource {
            entry_id: "item 7/a?b#c".into(),
            turn: 42,
            span: 5..90,
        };
        let passage =
            "fn main() {\n\tlet a = [1, 2];\n}\n\nsee [docs](https://example.com) \\ and ]( too";
        let written = format!(
            "before [@file](src/a.rs) {} after [plain](https://example.com)",
            link(passage, &source)
        );
        let found = quotes(&written);
        assert_eq!(found.len(), 1);
        assert_eq!(found[0].text, passage);
        assert_eq!(found[0].source, source);
        assert_eq!(&written[found[0].range.clone()], link(passage, &source));
    }
}
