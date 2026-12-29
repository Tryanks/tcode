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

pub fn detect_composer_trigger(
    text: &str,
    cursor: usize,
    mentions: &[Mention],
) -> Option<ComposerTrigger> {
    let prefix = &text[..cursor];

    if let Some(after) = prefix.strip_prefix("/model")
        && after.starts_with(char::is_whitespace)
    {
        return Some(ComposerTrigger {
            kind: TriggerKind::SlashModel,
            query: after.trim().to_string(),
            range: 0..cursor,
        });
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

    let token = prefix[floor..].rsplit(char::is_whitespace).next()?;
    let start = cursor - token.len();
    let (kind, query) = match token.as_bytes().first()? {
        b'/' if start == 0 && token.eq_ignore_ascii_case("/model") => (TriggerKind::SlashModel, ""),
        b'/' if !token[1..].contains('/') => (TriggerKind::SlashCommand, &token[1..]),
        b'$' => (TriggerKind::Skill, &token[1..]),
        b'@' => (TriggerKind::Path, &token[1..]),
        _ => return None,
    };
    Some(ComposerTrigger {
        kind,
        query: query.to_string(),
        range: start..cursor,
    })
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
