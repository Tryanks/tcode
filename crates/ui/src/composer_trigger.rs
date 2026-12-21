use std::ops::Range;

use tcode_core::mention::Mention;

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

pub fn detect_composer_trigger(
    text: &str,
    cursor: usize,
    mentions: &[Mention],
) -> Option<ComposerTrigger> {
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

    if mentions
        .iter()
        .any(|mention| mention.range.start < cursor && cursor < mention.range.end)
    {
        return None;
    }
    let floor = mentions
        .iter()
        .filter(|mention| mention.range.end <= cursor)
        .map(|mention| mention.range.end)
        .max()
        .unwrap_or(0);

    let bytes = text.as_bytes();
    let mut token_start = cursor;
    while token_start > floor && !is_ws(bytes[token_start - 1]) {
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

#[cfg(test)]
mod tests {
    use super::*;
    use tcode_core::mention::{MentionRef, link, mentions};

    #[test]
    fn a_mention_is_one_word_the_trigger_scan_never_enters() {
        let chip = link("notes @home", &MentionRef::thread("t1"));
        let text = format!("{chip} @vo");
        let found = mentions(&text);
        assert_eq!(found.len(), 1);

        let trigger = detect_composer_trigger(&text, text.len(), &found).unwrap();
        assert_eq!(trigger.kind, TriggerKind::Path);
        assert_eq!(trigger.query, "vo");

        let after_chip = chip.len();
        let typed = format!("{chip}@");
        let found = mentions(&typed);
        let trigger = detect_composer_trigger(&typed, typed.len(), &found).unwrap();
        assert_eq!(trigger.query, "");
        assert_eq!(trigger.range, after_chip..typed.len());

        assert_eq!(
            detect_composer_trigger(&text, after_chip - 1, &mentions(&text)),
            None
        );
    }
}
