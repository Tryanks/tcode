use std::{
    ops::Range,
    sync::{Arc, Mutex, OnceLock, Weak},
};

use gpui::{SharedString, SharedUri};

use super::inline::InlineState;

#[derive(Clone, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub(crate) struct TextPosition {
    pub(crate) path: Vec<u32>,
    pub(crate) line: u32,
    pub(crate) offset: usize,
}

impl TextPosition {
    pub(crate) fn start() -> Self {
        Self::default()
    }

    pub(crate) fn end() -> Self {
        Self {
            path: vec![u32::MAX],
            ..Self::default()
        }
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum BlockNode {
    Root {
        children: Vec<BlockNode>,
    },
    Paragraph(Paragraph),
    Heading {
        level: u8,
        children: Paragraph,
    },
    Blockquote {
        children: Vec<BlockNode>,
    },
    List {
        children: Vec<BlockNode>,
        ordered: bool,
        start: u32,
    },
    ListItem {
        children: Vec<BlockNode>,
        spread: bool,
        checked: Option<bool>,
    },
    CodeBlock(CodeBlock),
    Directive {
        directive: super::directive::Directive,
        children: Vec<BlockNode>,
    },
    Table(Table),
    HorizontalRule,
    Unknown,
}

impl BlockNode {
    pub(super) fn reuse_highlights(&self, previous: &Self) {
        match (self, previous) {
            (Self::CodeBlock(new), Self::CodeBlock(old)) => {
                let Some(prepared) = old.prepared.get() else {
                    return;
                };
                let cached = prepared
                    .highlights
                    .lock()
                    .unwrap()
                    .as_ref()
                    .and_then(|(_, held)| held.get())
                    .or_else(|| prepared.previous_highlights.lock().unwrap().clone());
                if let Some(cached) = cached {
                    *new.prepared().previous_highlights.lock().unwrap() = Some(cached);
                }
            }
            (Self::Root { children: new }, Self::Root { children: old })
            | (Self::Blockquote { children: new }, Self::Blockquote { children: old })
            | (Self::List { children: new, .. }, Self::List { children: old, .. })
            | (Self::ListItem { children: new, .. }, Self::ListItem { children: old, .. })
            | (Self::Directive { children: new, .. }, Self::Directive { children: old, .. }) => {
                for (new, old) in new.iter().zip(old) {
                    new.reuse_highlights(old);
                }
            }
            _ => {}
        }
    }

    pub(crate) fn text(&self) -> String {
        match self {
            Self::Root { children, .. }
            | Self::Blockquote { children, .. }
            | Self::List { children, .. }
            | Self::ListItem { children, .. }
            | Self::Directive { children, .. } => children
                .iter()
                .map(Self::text)
                .filter(|text| !text.is_empty())
                .collect::<Vec<_>>()
                .join("\n"),
            Self::Paragraph(paragraph) => paragraph.text(),
            Self::Heading { children, .. } => children.text(),
            Self::CodeBlock(code) => code
                .formula
                .text()
                .unwrap_or_else(|| rendered_code_text(&code.code)),
            Self::Table(table) => table
                .children
                .iter()
                .map(|row| {
                    row.children
                        .iter()
                        .map(|cell| cell.children.text())
                        .collect::<Vec<_>>()
                        .join(" ")
                })
                .collect::<Vec<_>>()
                .join("\n"),
            Self::HorizontalRule | Self::Unknown => String::new(),
        }
    }

    pub(crate) fn for_each_segment(&self, f: &mut SegmentVisitor<'_>) {
        self.walk_segments(&mut Vec::new(), f);
    }

    pub(super) fn for_each_code_block_at(&self, ix: usize, f: &mut dyn FnMut(String, &CodeBlock)) {
        fn walk(node: &BlockNode, path: &mut String, f: &mut dyn FnMut(String, &CodeBlock)) {
            match node {
                BlockNode::Root { children }
                | BlockNode::Blockquote { children }
                | BlockNode::List { children, .. }
                | BlockNode::ListItem { children, .. }
                | BlockNode::Directive { children, .. } => {
                    for (ix, child) in children.iter().enumerate() {
                        let len = path.len();
                        path.push_str(&format!("-{ix}"));
                        walk(child, path, f);
                        path.truncate(len);
                    }
                }
                BlockNode::CodeBlock(code) => f(path.clone(), code),
                _ => {}
            }
        }
        walk(self, &mut format!("root-{ix}"), f);
    }

    pub(super) fn for_each_segment_at(&self, ix: usize, f: &mut SegmentVisitor<'_>) {
        self.walk_segments(&mut vec![ix as u32], f);
    }

    fn walk_segments(&self, path: &mut Vec<u32>, f: &mut SegmentVisitor<'_>) {
        match self {
            Self::Root { children }
            | Self::Blockquote { children }
            | Self::List { children, .. }
            | Self::ListItem { children, .. }
            | Self::Directive { children, .. } => {
                for (ix, child) in children.iter().enumerate() {
                    path.push(ix as u32);
                    child.walk_segments(path, f);
                    path.pop();
                }
            }
            Self::Paragraph(paragraph) => f(path, 0, &paragraph.text(), SegmentKind::Prose),
            Self::Heading { children, .. } => f(path, 0, &children.text(), SegmentKind::Prose),
            Self::CodeBlock(code) => match code.formula.text() {
                Some(formula) => f(path, 0, &formula, SegmentKind::Code),
                None => {
                    let prepared = code.prepared();
                    for ix in 0..prepared.lines.len() {
                        f(path, ix as u32, prepared.line(ix), SegmentKind::Code);
                    }
                }
            },
            Self::Table(table) => {
                for (row_ix, row) in table.children.iter().enumerate() {
                    for (ix, cell) in row.children.iter().enumerate() {
                        path.extend([row_ix as u32, ix as u32]);
                        f(path, 0, &cell.children.text(), SegmentKind::Cell);
                        path.truncate(path.len() - 2);
                    }
                }
            }
            Self::HorizontalRule | Self::Unknown => {}
        }
    }

    pub(crate) fn segment_text(&self, path: &[u32], line: u32) -> Option<String> {
        let mut found = None;
        self.for_each_segment(&mut |at, at_line, text, _| {
            if found.is_none() && at == path && at_line == line {
                found = Some(text.to_string());
            }
        });
        found
    }

    pub(crate) fn extent(&self) -> Option<(TextPosition, TextPosition)> {
        let mut extent: Option<(TextPosition, TextPosition)> = None;
        self.for_each_segment(&mut |path, line, text, _| {
            let start = TextPosition {
                path: path.to_vec(),
                line,
                offset: 0,
            };
            let end = TextPosition {
                offset: text.len(),
                ..start.clone()
            };
            match &mut extent {
                Some((_, last)) => *last = end,
                None => extent = Some((start, end)),
            }
        });
        extent
    }

    pub(crate) fn text_between(&self, start: &TextPosition, end: &TextPosition) -> String {
        self.visible_between(start, end).text
    }

    pub(crate) fn visible_text(&self) -> VisibleText {
        self.visible_between(&TextPosition::start(), &TextPosition::end())
    }

    fn visible_between(&self, start: &TextPosition, end: &TextPosition) -> VisibleText {
        let mut visible = VisibleText::default();
        let mut last_row: Option<Option<Vec<u32>>> = None;
        self.for_each_segment(&mut |path, line, text, kind| {
            let first = TextPosition {
                path: path.to_vec(),
                line,
                offset: 0,
            };
            let last = TextPosition {
                offset: text.len(),
                ..first.clone()
            };
            if *end <= first || *start >= last {
                return;
            }
            let at = |position: &TextPosition, default: usize| {
                if position.path == path && position.line == line {
                    floor_char_boundary(text, position.offset)
                } else {
                    default
                }
            };
            let (from, to) = (at(start, 0), at(end, text.len()));
            let piece = text.get(from..to.max(from)).unwrap_or_default();
            if piece.is_empty() && kind == SegmentKind::Prose {
                return;
            }
            let row = (kind == SegmentKind::Cell).then(|| path[..path.len() - 1].to_vec());
            if let Some(previous) = &last_row {
                let same_row = row.is_some() && row == *previous;
                visible.text.push(if same_row { '\t' } else { '\n' });
            }
            let at = visible.text.len();
            visible.text.push_str(piece);
            visible.pieces.push(VisiblePiece {
                range: at..visible.text.len(),
                start: TextPosition {
                    offset: from,
                    ..first
                },
            });
            last_row = Some(row);
        });
        visible
    }
}

#[derive(Default)]
pub(crate) struct VisibleText {
    pub(crate) text: String,
    pieces: Vec<VisiblePiece>,
}

struct VisiblePiece {
    range: Range<usize>,
    start: TextPosition,
}

impl VisiblePiece {
    fn position(&self, offset: usize) -> TextPosition {
        TextPosition {
            offset: self.start.offset + offset.clamp(self.range.start, self.range.end)
                - self.range.start,
            ..self.start.clone()
        }
    }
}

impl VisibleText {
    pub(crate) fn offset_of(&self, position: &TextPosition) -> usize {
        for piece in &self.pieces {
            if *position <= piece.start {
                return piece.range.start;
            }
            if *position <= piece.position(piece.range.end) {
                let within = position.offset - piece.start.offset;
                return piece.range.start
                    + floor_char_boundary(&self.text[piece.range.clone()], within);
            }
        }
        self.text.len()
    }

    pub(crate) fn span_positions(
        &self,
        span: &Range<usize>,
    ) -> Option<(TextPosition, TextPosition)> {
        let first = self
            .pieces
            .iter()
            .find(|piece| piece.range.end > span.start)?;
        let last = self
            .pieces
            .iter()
            .rev()
            .find(|piece| piece.range.start < span.end)?;
        let (start, end) = (first.position(span.start), last.position(span.end));
        (start < end).then_some((start, end))
    }
}

pub(crate) type SegmentVisitor<'a> = dyn FnMut(&[u32], u32, &str, SegmentKind) + 'a;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SegmentKind {
    Prose,
    Code,
    Cell,
}

fn floor_char_boundary(text: &str, offset: usize) -> usize {
    let mut offset = offset.min(text.len());
    while !text.is_char_boundary(offset) {
        offset -= 1;
    }
    offset
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct LinkMark {
    pub(crate) url: SharedString,
    pub(crate) title: Option<SharedString>,
}

#[derive(Debug, Default, Clone, PartialEq)]
pub(crate) struct TextMark {
    pub(crate) bold: bool,
    pub(crate) italic: bool,
    pub(crate) strikethrough: bool,
    pub(crate) code: bool,
    pub(crate) link: Option<LinkMark>,
}

impl TextMark {
    crate::builders!(flag => pub(crate) bold, pub(crate) italic, pub(crate) strikethrough, pub(crate) code);
    crate::builders!(into into => pub(crate) link(impl Into<LinkMark>));

    pub(crate) fn merge(&mut self, other: TextMark) {
        self.bold |= other.bold;
        self.italic |= other.italic;
        self.strikethrough |= other.strikethrough;
        self.code |= other.code;
        if other.link.is_some() {
            self.link = other.link;
        }
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct ImageNode {
    pub(crate) url: SharedUri,
    pub(crate) link: Option<LinkMark>,
    pub(crate) title: Option<SharedString>,
    pub(crate) alt: Option<SharedString>,
}

impl ImageNode {
    pub(crate) fn title(&self) -> String {
        self.title
            .clone()
            .unwrap_or_else(|| self.alt.clone().unwrap_or_default())
            .to_string()
    }
}

impl PartialEq for ImageNode {
    fn eq(&self, other: &Self) -> bool {
        self.url == other.url
            && self.link == other.link
            && self.title == other.title
            && self.alt == other.alt
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct InlineNode {
    pub(crate) text: SharedString,
    pub(crate) image: Option<ImageNode>,
    pub(super) math: Option<super::math_parse::MathSpan>,
    pub(super) directive: Option<super::directive::Directive>,
    pub(crate) marks: Vec<(Range<usize>, TextMark)>,
    pub(super) state: Arc<Mutex<InlineState>>,
}

impl PartialEq for InlineNode {
    fn eq(&self, other: &Self) -> bool {
        self.text == other.text
            && self.image == other.image
            && self.math == other.math
            && self.directive == other.directive
            && self.marks == other.marks
    }
}

impl InlineNode {
    pub(super) fn rendered_text(&self) -> String {
        self.math
            .as_ref()
            .and_then(|math| math.selection.text())
            .unwrap_or_else(|| self.text.to_string())
    }

    pub(crate) fn new(text: impl Into<SharedString>) -> Self {
        let text = text.into();
        Self {
            state: InlineState::shared(text.clone()),
            text,
            image: None,
            math: None,
            directive: None,
            marks: vec![],
        }
    }

    pub(crate) fn image(image: ImageNode) -> Self {
        let mut node = Self::new("");
        node.image = Some(image);
        node
    }

    pub(crate) fn marks(mut self, marks: Vec<(Range<usize>, TextMark)>) -> Self {
        self.marks = marks;
        self
    }
}

#[derive(Debug, Default, Clone)]
pub(crate) struct Paragraph {
    pub(crate) children: Vec<InlineNode>,
    pub(super) state: Arc<Mutex<InlineState>>,
}

impl PartialEq for Paragraph {
    fn eq(&self, other: &Self) -> bool {
        self.children == other.children
    }
}

impl Paragraph {
    pub(crate) fn text(&self) -> String {
        self.children
            .iter()
            .map(|node| node.rendered_text())
            .collect()
    }
}

#[derive(Debug, Clone, Default)]
pub(crate) struct CodeBlock {
    pub(super) formula: super::math_layout::FormulaSelection,
    pub(crate) code: SharedString,
    pub(crate) lang: Option<SharedString>,
    pub(crate) closed: bool,
    pub(crate) open_line: bool,
    pub(super) prepared: Arc<OnceLock<PreparedCode>>,
}

pub(super) type CodeHighlightRuns = crate::highlight::HighlightedSource;

#[derive(Debug)]
pub(super) struct PreparedCode {
    pub(super) text: SharedString,
    pub(super) lines: Vec<Range<usize>>,
    pub(super) previous_highlights: Mutex<Option<Arc<CodeHighlightRuns>>>,
    pub(super) highlights: Mutex<Option<(crate::highlight::HighlightTheme, HeldHighlights)>>,
}

#[derive(Debug)]
pub(super) enum HeldHighlights {
    Shared(Weak<CodeHighlightRuns>),
    Own(Arc<CodeHighlightRuns>),
}

impl HeldHighlights {
    pub(super) fn get(&self) -> Option<Arc<CodeHighlightRuns>> {
        match self {
            Self::Shared(runs) => runs.upgrade(),
            Self::Own(runs) => Some(runs.clone()),
        }
    }
}

impl PreparedCode {
    pub(super) fn line(&self, index: usize) -> &str {
        &self.text[self.lines[index].clone()]
    }
}

impl PartialEq for CodeBlock {
    fn eq(&self, other: &Self) -> bool {
        self.code == other.code
            && self.lang == other.lang
            && self.closed == other.closed
            && self.open_line == other.open_line
    }
}

impl CodeBlock {
    pub(super) fn prepared(&self) -> &PreparedCode {
        self.prepared.get_or_init(|| {
            let text: SharedString = if self.code.contains("\r\n") {
                self.code.replace("\r\n", "\n").into()
            } else {
                self.code.clone()
            };
            let mut lines = Vec::new();
            let mut start = 0;
            for (index, byte) in text.bytes().enumerate() {
                if byte == b'\n' {
                    lines.push(start..index);
                    start = index + 1;
                }
            }
            if start < text.len() {
                lines.push(start..text.len());
            }
            PreparedCode {
                text,
                lines,
                highlights: Mutex::new(None),
                previous_highlights: Mutex::new(None),
            }
        })
    }
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Table {
    pub(crate) children: Vec<TableRow>,
    pub(crate) column_aligns: Vec<ColumnumnAlign>,
}

impl Table {
    pub(crate) fn column_align(&self, index: usize) -> ColumnumnAlign {
        self.column_aligns.get(index).copied().unwrap_or_default()
    }
}

#[derive(Debug, Default, Copy, Clone, PartialEq)]
pub(crate) enum ColumnumnAlign {
    #[default]
    Left,
    Center,
    Right,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TableRow {
    pub(crate) children: Vec<TableCell>,
}

#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct TableCell {
    pub(crate) children: Paragraph,
}

fn rendered_code_text(code: &str) -> String {
    let mut text = code.replace("\r\n", "\n");
    if text.ends_with('\n') {
        text.pop();
    }
    text
}

#[cfg(test)]
mod tests {
    use crate::markdown::parse::parse_document;

    #[test]
    fn a_span_of_the_visible_text_names_the_passage_a_selection_there_copies() {
        let root = parse_document(
            "Intro *with* `code` and é.\n\n- one\n- two\n  - nested\n\n| a | b |\n|---|---|\n| c | d |\n\n```rust\nfn main() {\n\n    body();\n}\n```\n\n> quoted\n\nEnd.",
        )
        .root;
        let visible = root.visible_text();
        let text = visible.text.clone();
        let boundaries: Vec<usize> = (0..=text.len())
            .filter(|at| text.is_char_boundary(*at))
            .collect();
        let mut checked = 0;
        for &start in &boundaries {
            for &end in boundaries.iter().filter(|end| **end > start) {
                let passage = &text[start..end];
                if passage != passage.trim() {
                    continue;
                }
                let (from, to) = visible.span_positions(&(start..end)).unwrap();
                assert_eq!(root.text_between(&from, &to), passage);
                assert_eq!(visible.offset_of(&from)..visible.offset_of(&to), start..end);
                checked += 1;
            }
        }
        assert!(checked > 0);
    }
}
