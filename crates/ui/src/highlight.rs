use std::{
    cell::RefCell,
    collections::BTreeMap,
    collections::HashSet,
    ops::Range,
    panic::{self, AssertUnwindSafe},
    path::Path,
    sync::{Arc, LazyLock, Mutex, PoisonError},
};

use crate::scene::RunStyle;
use fuju::Color;
use smol_str::SmolStr;
use syntect::{
    easy::ScopeRangeIterator,
    parsing::{ParseState, ScopeStack, SyntaxReference, SyntaxSet},
    util::LinesWithEndings,
};

#[derive(Debug, Clone, PartialEq, Eq, Hash)]
pub struct HighlightTheme {
    styles: BTreeMap<&'static str, RunStyle>,
}

fn color(value: &str) -> Color {
    Color::try_from(value).expect("built-in highlight color should parse")
}

impl HighlightTheme {
    pub fn light(foreground: Color) -> Arc<Self> {
        Arc::new(Self::from_styles(false, foreground))
    }

    pub fn dark(foreground: Color) -> Arc<Self> {
        Arc::new(Self::from_styles(true, foreground))
    }

    pub fn style(&self, name: &str) -> Option<RunStyle> {
        self.styles
            .get(name)
            .or_else(|| {
                name.split_once('.')
                    .and_then(|(prefix, _)| self.styles.get(prefix))
            })
            .copied()
    }

    fn from_styles(dark: bool, foreground: Color) -> Self {
        let styles = STYLES
            .iter()
            .map(|&(name, light_v, dark_v)| {
                let value = if dark { dark_v } else { light_v };
                let style = match value {
                    StyleValue::Color(c) => RunStyle {
                        color: Some(color(c)),
                        ..Default::default()
                    },
                    StyleValue::Foreground => RunStyle {
                        color: Some(foreground),
                        ..Default::default()
                    },
                    StyleValue::Italic => RunStyle {
                        italic: Some(true),
                        ..Default::default()
                    },
                    StyleValue::Weight(w) => RunStyle {
                        weight: Some(w),
                        ..Default::default()
                    },
                    StyleValue::ColorWithStyle(c, s) => RunStyle {
                        color: Some(color(c)),
                        italic: Some(s),
                        ..Default::default()
                    },
                    StyleValue::ColorWithWeight(c, w) => RunStyle {
                        color: Some(color(c)),
                        weight: Some(w),
                        ..Default::default()
                    },
                };
                (name, style)
            })
            .collect();
        Self { styles }
    }
}

#[derive(Clone, Copy)]
enum StyleValue {
    Color(&'static str),
    Foreground,
    Italic,
    Weight(u16),
    ColorWithStyle(&'static str, bool),
    ColorWithWeight(&'static str, u16),
}

use StyleValue::{Color as Ink, ColorWithStyle, ColorWithWeight, Foreground, Italic, Weight};

const STYLES: &[(&str, StyleValue, StyleValue)] = &[
    ("attribute", Ink("#986801"), Ink("#D19A66")),
    ("boolean", Ink("#986801"), Ink("#D19A66")),
    (
        "comment",
        ColorWithStyle("#A0A1A7", true),
        ColorWithStyle("#7F848E", true),
    ),
    (
        "comment.doc",
        ColorWithStyle("#A0A1A7", true),
        ColorWithStyle("#7F848E", true),
    ),
    ("constant", Ink("#986801"), Ink("#D19A66")),
    ("constructor", Ink("#C18401"), Ink("#E5C07B")),
    ("embedded", Foreground, Foreground),
    ("emphasis", Italic, Italic),
    ("emphasis.strong", Weight(700), Weight(700)),
    ("function", Ink("#4078F2"), Ink("#61AFEF")),
    ("keyword", Ink("#A626A4"), Ink("#C678DD")),
    ("link_text", Ink("#4078F2"), Ink("#61AFEF")),
    ("link_uri", Ink("#0184BC"), Ink("#56B6C2")),
    ("number", Ink("#986801"), Ink("#D19A66")),
    ("property", Ink("#E45649"), Ink("#E06C75")),
    ("string", Ink("#50A14F"), Ink("#98C379")),
    ("string.escape", Ink("#50A14F"), Ink("#98C379")),
    ("string.regex", Ink("#50A14F"), Ink("#98C379")),
    ("string.special", Ink("#0184BC"), Ink("#56B6C2")),
    ("string.special.symbol", Ink("#0184BC"), Ink("#56B6C2")),
    ("tag", Ink("#E45649"), Ink("#E06C75")),
    ("text.code.span", Ink("#A626A4"), Ink("#C678DD")),
    ("text.literal", Ink("#A626A4"), Ink("#C678DD")),
    (
        "title",
        ColorWithWeight("#4078F2", 600),
        ColorWithWeight("#61AFEF", 600),
    ),
    ("type", Ink("#C18401"), Ink("#E5C07B")),
    ("variable", Foreground, Foreground),
    ("variable.special", Ink("#E45649"), Ink("#E06C75")),
];

static SYNTAX_SET: LazyLock<SyntaxSet> = LazyLock::new(|| {
    syntect::dumps::from_uncompressed_data(include_bytes!("../assets/syntaxes.bin"))
        .expect("failed to load syntect syntax set from crates/ui/assets/syntaxes.bin")
});

pub(crate) fn language_name_for_path(path: &str) -> &'static str {
    let syntax = SYNTAX_SET
        .find_syntax_for_file(Path::new(path))
        .ok()
        .flatten();

    match syntax.map(|syntax| syntax.name.as_str()) {
        Some("Rust") => "rust",
        Some("Python") => "python",
        Some("TypeScript") => "typescript",
        Some("Plain Text") | None => "text",
        Some(name) => name,
    }
}

pub(crate) fn syntax_for_name_or_extension(name: &str) -> Option<&'static SyntaxReference> {
    let token = name.trim();
    if token.is_empty() {
        return None;
    }
    SYNTAX_SET
        .find_syntax_by_token(token)
        .or_else(|| SYNTAX_SET.find_syntax_by_extension(token))
}

pub(crate) fn file_extension(lang: &str) -> Option<&'static str> {
    syntax_for_name_or_extension(lang)?
        .file_extensions
        .first()
        .map(String::as_str)
}

const SCOPE_TO_THEME_KEY: &[(&str, &str)] = &[
    ("comment.documentation", "comment.doc"),
    ("constant.character.escape", "string.escape"),
    ("constant.character", "string"),
    ("string.regexp", "string.regex"),
    ("string.quoted", "string"),
    ("string.unquoted", "string"),
    ("punctuation.section.brackets", "punctuation.bracket"),
    ("punctuation.section.braces", "punctuation.bracket"),
    ("punctuation.section.parens", "punctuation.bracket"),
    ("punctuation.separator", "punctuation.delimiter"),
    ("punctuation.terminator", "punctuation.delimiter"),
    ("variable.other.member", "property"),
    ("variable.other.property", "property"),
    ("entity.other.attribute-name", "attribute"),
    ("keyword.control.preprocessor", "preproc"),
    ("keyword.control.import", "keyword"),
    ("keyword.control", "keyword"),
    ("keyword.operator", "operator"),
    ("storage.modifier", "keyword"),
    ("storage.type.function", "keyword"),
    ("storage.type", "type"),
    ("entity.name.function", "function"),
    ("support.function", "function"),
    ("entity.name.type", "type"),
    ("entity.name.class", "type"),
    ("entity.name.struct", "type"),
    ("entity.name.enum", "type"),
    ("support.type", "type"),
    ("entity.name.tag", "tag"),
    ("entity.name.section", "title"),
    ("markup.heading", "title"),
    ("markup.bold", "emphasis.strong"),
    ("markup.italic", "emphasis"),
    ("markup.raw", "text.literal"),
    ("entity.name.label", "label"),
    ("support.class", "constructor"),
    ("support.constant", "constructor"),
    ("meta.preprocessor", "preproc"),
    ("constant.numeric", "number"),
    ("constant.language", "boolean"),
    ("constant", "constant"),
    ("variable", "variable"),
    ("keyword", "keyword"),
    ("comment", "comment"),
    ("string", "string"),
    ("punctuation", "punctuation"),
];

fn scope_matches(scope: &str, selector: &str) -> bool {
    scope == selector
        || scope
            .strip_prefix(selector)
            .is_some_and(|suffix| suffix.starts_with('.'))
}

fn style_for_stack(stack: &ScopeStack, theme: &HighlightTheme) -> RunStyle {
    for scope in stack.scopes.iter().rev() {
        let scope = scope.to_string();
        for &(selector, key) in SCOPE_TO_THEME_KEY {
            if scope_matches(&scope, selector)
                && let Some(style) = theme.style(key)
            {
                return style;
            }
        }
    }
    RunStyle::default()
}

fn push_merged(runs: &mut Vec<(Range<usize>, RunStyle)>, range: Range<usize>, style: RunStyle) {
    if range.is_empty() {
        return;
    }
    if let Some((previous_range, previous_style)) = runs.last_mut()
        && previous_range.end == range.start
        && *previous_style == style
    {
        previous_range.end = range.end;
        return;
    }
    runs.push((range, style));
}

static POISONED_SYNTAXES: LazyLock<Mutex<HashSet<&'static str>>> =
    LazyLock::new(|| Mutex::new(HashSet::new()));

type Run = (Range<usize>, RunStyle);

const FROZEN_CHUNK: usize = 1024;

#[derive(Debug)]
pub(crate) struct HighlightedSource {
    frozen: Vec<Arc<[Run]>>,
    tail: Vec<Run>,
    source: smol_str::SmolStr,
    language: smol_str::SmolStr,
    theme: HighlightTheme,
    checkpoint: Option<HighlightCheckpoint>,
}

#[derive(Debug, Clone)]
struct HighlightCheckpoint {
    offset: usize,
    parse: ParseState,
    scopes: ScopeStack,
    tail_len: usize,
    last_run_end: usize,
}

#[derive(Clone, Hash, PartialEq, Eq)]
struct HighlightKey {
    source: SmolStr,
    language: SmolStr,
    theme: HighlightTheme,
}

thread_local! {
    static HIGHLIGHTS: RefCell<crate::recent_cache::RecentCache<HighlightKey, Arc<HighlightedSource>>> =
        RefCell::new(crate::recent_cache::RecentCache::with_weight_limit(
            64,
            32 * 1024 * 1024,
            |key, value| {
                key.source.len()
                    + key.language.len()
                    + value.run_count() * std::mem::size_of::<Run>()
            },
        ));
}

pub(crate) fn highlighted(
    source: SmolStr,
    language: SmolStr,
    theme: &HighlightTheme,
) -> Arc<HighlightedSource> {
    let key = HighlightKey {
        source,
        language,
        theme: theme.clone(),
    };
    HIGHLIGHTS.with(|cache| {
        cache.borrow_mut().get_or_insert_with(key.clone(), || {
            Arc::new(HighlightedSource::new(
                key.source,
                key.language,
                theme,
                None,
            ))
        })
    })
}

impl HighlightedSource {
    pub(crate) fn source(&self) -> &SmolStr {
        &self.source
    }

    pub(crate) fn runs(&self) -> impl Iterator<Item = &Run> {
        self.frozen
            .iter()
            .flat_map(|chunk| chunk.iter())
            .chain(&self.tail)
    }

    fn run_count(&self) -> usize {
        self.frozen.iter().map(|chunk| chunk.len()).sum::<usize>() + self.tail.len()
    }

    pub(crate) fn runs_between(&self, start: usize, end: usize) -> Vec<Run> {
        let mut runs = Vec::new();
        for chunk in self
            .frozen
            .iter()
            .map(|chunk| &chunk[..])
            .chain([&self.tail[..]])
        {
            if chunk.last().is_none_or(|(range, _)| range.end <= start) {
                continue;
            }
            if chunk[0].0.start >= end {
                break;
            }
            let first = chunk.partition_point(|(range, _)| range.end <= start);
            let last = chunk.partition_point(|(range, _)| range.start < end);
            runs.extend(chunk[first..last].iter().map(|(range, style)| {
                (
                    range.start.max(start) - start..range.end.min(end) - start,
                    *style,
                )
            }));
        }
        runs
    }

    pub(crate) fn new(
        source: smol_str::SmolStr,
        language: smol_str::SmolStr,
        theme: &HighlightTheme,
        previous: Option<&Self>,
    ) -> Self {
        let previous = previous.filter(|old| {
            old.language == language
                && old.theme == *theme
                && old
                    .checkpoint
                    .as_ref()
                    .is_some_and(|checkpoint| source.starts_with(&old.source[..checkpoint.offset]))
        });
        let parsed = highlight_safely(&language, |syntax| {
            highlight_from(&source, syntax, theme, previous)
        });
        let (frozen, tail, checkpoint) =
            parsed.unwrap_or_else(|| (Vec::new(), plain_runs(&source), None));
        Self {
            frozen,
            tail,
            source,
            language,
            theme: theme.clone(),
            checkpoint,
        }
    }
}

fn plain_runs(src: &str) -> Vec<(Range<usize>, RunStyle)> {
    if src.is_empty() {
        Vec::new()
    } else {
        vec![(0..src.len(), RunStyle::default())]
    }
}

pub(crate) fn highlight_source(
    src: &str,
    lang: &str,
    theme: &HighlightTheme,
) -> Vec<(Range<usize>, RunStyle)> {
    if src.is_empty() {
        return Vec::new();
    }
    highlight_safely(lang, |syntax| highlight_with_syntect(src, syntax, theme))
        .unwrap_or_else(|| plain_runs(src))
}

fn highlight_safely<T>(lang: &str, compute: impl FnOnce(&SyntaxReference) -> T) -> Option<T> {
    let syntax = syntax_for_name_or_extension(lang)?;
    let name = syntax.name.as_str();
    if POISONED_SYNTAXES
        .lock()
        .unwrap_or_else(PoisonError::into_inner)
        .contains(name)
    {
        return None;
    }
    match panic::catch_unwind(AssertUnwindSafe(|| compute(syntax))) {
        Ok(value) => Some(value),
        Err(_) => {
            log::error!("syntect panicked highlighting {name:?}; disabling it for this session");
            POISONED_SYNTAXES
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .insert(name);
            None
        }
    }
}

fn highlight_with_syntect(
    src: &str,
    syntax: &SyntaxReference,
    theme: &HighlightTheme,
) -> Vec<(Range<usize>, RunStyle)> {
    highlight_from(src, syntax, theme, None).1
}

fn highlight_from(
    src: &str,
    syntax: &SyntaxReference,
    theme: &HighlightTheme,
    previous: Option<&HighlightedSource>,
) -> (Vec<Arc<[Run]>>, Vec<Run>, Option<HighlightCheckpoint>) {
    let saved = previous.and_then(|old| old.checkpoint.as_ref());
    let mut parse_state =
        saved.map_or_else(|| ParseState::new(syntax), |saved| saved.parse.clone());
    let mut scope_stack = saved.map_or_else(ScopeStack::new, |saved| saved.scopes.clone());
    let (frozen, mut runs) = match (previous, saved) {
        (Some(old), Some(saved)) => {
            let mut frozen = old.frozen.clone();
            let mut runs = old.tail[..saved.tail_len].to_vec();
            if let Some((range, _)) = runs.last_mut() {
                range.end = saved.last_run_end;
            }
            if runs.len() > FROZEN_CHUNK {
                let last = runs.split_off(runs.len() - 1);
                frozen.push(runs.into());
                runs = last;
            }
            (frozen, runs)
        }
        _ => (Vec::new(), Vec::new()),
    };
    let mut line_start = saved.map_or(0, |saved| saved.offset);
    let mut checkpoint = saved.cloned().map(|saved| HighlightCheckpoint {
        tail_len: runs.len(),
        ..saved
    });

    for line in LinesWithEndings::from(&src[line_start..]) {
        let parse_checkpoint = parse_state.clone();
        let stack_checkpoint = scope_stack.clone();
        if line_start + line.len() == src.len() {
            checkpoint = Some(HighlightCheckpoint {
                offset: line_start,
                parse: parse_checkpoint.clone(),
                scopes: stack_checkpoint.clone(),
                tail_len: runs.len(),
                last_run_end: runs.last().map_or(0, |(range, _)| range.end),
            });
        }
        let Ok(ops) = parse_state.parse_line(line, &SYNTAX_SET) else {
            parse_state = parse_checkpoint;
            push_merged(
                &mut runs,
                line_start..line_start + line.len(),
                RunStyle::default(),
            );
            line_start += line.len();
            continue;
        };

        let mut line_runs = Vec::new();
        let mut offset = 0;
        let mut valid = true;
        for (range, op) in ScopeRangeIterator::new(&ops, line) {
            if scope_stack.apply(op).is_err() {
                valid = false;
                break;
            }
            if !range.is_empty() {
                let start = line_start + offset;
                let end = start + range.len();
                push_merged(
                    &mut line_runs,
                    start..end,
                    style_for_stack(&scope_stack, theme),
                );
                offset += range.len();
            }
        }

        if valid && offset == line.len() {
            for (range, style) in line_runs {
                push_merged(&mut runs, range, style);
            }
        } else {
            scope_stack = stack_checkpoint;
            parse_state = parse_checkpoint;
            push_merged(
                &mut runs,
                line_start..line_start + line.len(),
                RunStyle::default(),
            );
        }
        line_start += line.len();
    }

    (frozen, runs, checkpoint)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_source_highlighted_as_it_grows_ends_as_it_highlights_whole() {
        let line = "    let 名称: Vec<u32> = vec![1, 2, 3]; // a \"comment\"\n";
        let source = format!("fn main() {{\n{}}}\n", line.repeat(150));
        let theme = HighlightTheme::dark(fuju::Color::WHITE);
        let whole = highlight_source(&source, "rust", &theme);
        let highlight = |end: usize, previous: Option<&HighlightedSource>| {
            HighlightedSource::new(
                source[..end].to_string().into(),
                "rust".into(),
                &theme,
                previous,
            )
        };
        let mut streamed = highlight(0, None);
        let mut end = 0;
        while end < source.len() {
            end = (end + 37).min(source.len());
            while !source.is_char_boundary(end) {
                end += 1;
            }
            streamed = highlight(end, Some(&streamed));
            let line_start = source[..end].rfind('\n').map_or(0, |ix| ix + 1);
            if line_start < end {
                streamed = highlight(line_start, Some(&streamed));
            }
        }
        assert_eq!(streamed.runs().cloned().collect::<Vec<_>>(), whole);
    }

    #[test]
    fn source_highlights_cover_utf8_ranges_and_preserve_unknown_language_text() {
        {
            let src = "fn ordinary() { let 名称 = \"中\"; }\n";
            let theme = HighlightTheme::dark(fuju::Color::WHITE);
            let runs = highlight_source(src, "rust", &theme);
            let keyword_style = theme.style("keyword").expect("default theme has keywords");

            let fn_style = runs
                .iter()
                .find(|(range, _)| range.start == 0 && range.end >= 2)
                .map(|(_, style)| *style)
                .expect("fn is covered");
            let identifier_start = src.find("ordinary").unwrap();
            let identifier_style = runs
                .iter()
                .find(|(range, _)| range.start <= identifier_start && range.end > identifier_start)
                .map(|(_, style)| *style)
                .expect("identifier is covered");

            assert_eq!(fn_style.color, keyword_style.color);
            assert_ne!(identifier_style, keyword_style);
            assert!(runs.iter().all(|(range, _)| range.start < range.end
                && range.end <= src.len()
                && src.is_char_boundary(range.start)
                && src.is_char_boundary(range.end)));
            assert!(runs.windows(2).all(|pair| pair[0].0.end <= pair[1].0.start));
        }
        {
            let src = "some source";
            assert_eq!(
                highlight_source(
                    src,
                    "unknown-language",
                    &HighlightTheme::dark(fuju::Color::WHITE)
                ),
                vec![(0..src.len(), RunStyle::default())]
            );
        }
    }
}
