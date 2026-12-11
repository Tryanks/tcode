use std::{collections::HashMap, sync::LazyLock};

use serde_json::{Value, json};
use syntect::{
    easy::ScopeRangeIterator,
    parsing::{ParseState, Scope, ScopeStack, SyntaxSet},
    util::LinesWithEndings,
};

#[path = "../../ui/assets/highlight_theme.rs"]
mod theme_data;
use theme_data::{SCOPE_TO_THEME_KEY, STYLES, StyleValue, scope_matches};

static SYNTAXES: LazyLock<SyntaxSet> = LazyLock::new(|| {
    syntect::dumps::from_uncompressed_data(include_bytes!("../../ui/assets/syntaxes.bin"))
        .expect("the bundled Tcode syntax set is invalid")
});

#[derive(Default, Copy, Clone, PartialEq, Eq)]
struct Style {
    rgb: Option<u32>,
    italic: bool,
    weight: Option<u16>,
}

impl Style {
    fn from_value(value: StyleValue) -> Self {
        let (color, italic, weight) = match value {
            StyleValue::Color(c) => (Some(c), false, None),
            StyleValue::Foreground => (None, false, None),
            StyleValue::Italic => (None, true, None),
            StyleValue::Weight(w) => (None, false, Some(w)),
            StyleValue::ColorItalic(c) => (Some(c), true, None),
            StyleValue::ColorWithWeight(c, w) => (Some(c), false, Some(w)),
        };
        Self {
            rgb: color.map(|c| u32::from_str_radix(&c[1..], 16).expect("invalid theme color")),
            italic,
            weight,
        }
    }
}

fn scope_style(scope: Scope, dark: bool) -> Option<Style> {
    let scope = scope.to_string();
    SCOPE_TO_THEME_KEY.iter().find_map(|&(selector, key)| {
        if !scope_matches(&scope, selector) {
            return None;
        }
        let (_, light, night) = STYLES
            .iter()
            .find(|&&(name, _, _)| name == key)
            .or_else(|| {
                key.split_once('.')
                    .and_then(|(prefix, _)| STYLES.iter().find(|s| s.0 == prefix))
            })?;
        Some(Style::from_value(if dark { *night } else { *light }))
    })
}

// Each run ends at an absolute UTF-16 offset, so Fuju can style the untouched original
// string including non-BMP characters without converting byte ranges for every token.
pub fn highlight(source: &str, language: &str, dark: bool) -> Result<Value, String> {
    const MAX_SOURCE: usize = 256 * 1024;
    const MAX_RUNS: usize = 16_384;
    if source.len() > MAX_SOURCE {
        return Ok(json!([]));
    }
    let lang = language.split_whitespace().next().unwrap_or_default();
    if lang.is_empty() {
        return Ok(json!([]));
    }
    let Some(syntax) = SYNTAXES
        .find_syntax_by_token(lang)
        .or_else(|| SYNTAXES.find_syntax_by_extension(lang))
    else {
        return Ok(json!([]));
    };
    let mut parse = ParseState::new(syntax);
    let mut stack = ScopeStack::new();
    let mut styles = HashMap::new();
    let mut runs: Vec<(usize, Style)> = Vec::new();
    let mut end = 0;
    for line in LinesWithEndings::from(source) {
        let ops = parse
            .parse_line(line, &SYNTAXES)
            .map_err(|e| e.to_string())?;
        for (text, op) in ScopeRangeIterator::new(&ops, line) {
            stack.apply(op).map_err(|e| e.to_string())?;
            if text.is_empty() {
                continue;
            }
            let style = stack
                .scopes
                .iter()
                .rev()
                .find_map(|scope| {
                    *styles
                        .entry(*scope)
                        .or_insert_with(|| scope_style(*scope, dark))
                })
                .unwrap_or_default();
            end += line[text].encode_utf16().count();
            if let Some((previous_end, previous)) = runs.last_mut()
                && *previous == style
            {
                *previous_end = end;
            } else {
                if runs.len() >= MAX_RUNS {
                    return Ok(json!([]));
                }
                runs.push((end, style));
            }
        }
    }
    Ok(Value::Array(
        runs.into_iter()
            .map(|(end, style)| json!([end, style.rgb, style.italic, style.weight]))
            .collect(),
    ))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_original_theme_is_applied_over_utf16_ranges_and_multiline_tokens() {
        let source = "/* 🌿\n中文 */\nlet x = 42;";
        let light = highlight(source, "rs", false).unwrap();
        let dark = highlight(source, "rust", true).unwrap();
        assert_eq!(light[0], json!([11, 0xA0A1A7, true, null]));
        assert_eq!(dark[0], json!([11, 0x7F848E, true, null]));
        let last = light.as_array().unwrap().last().unwrap();
        assert_eq!(last[0], source.encode_utf16().count());
        assert!(
            light
                .as_array()
                .unwrap()
                .iter()
                .any(|run| run[1] == 0x986801)
        );
        assert_eq!(
            highlight(source, "unregistered-language", false).unwrap(),
            json!([])
        );
    }
}
