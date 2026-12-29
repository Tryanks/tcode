use rushdown::as_type_data;
use rushdown::parser::ParserExtension as _;

use rushdown::ast::{
    Arena, CodeBlockKind, KindData, NodeRef, TableCellAlignment, Task, TextQualifier,
};

use super::nodes::{
    BlockNode, CodeBlock, ColumnumnAlign, ImageNode, InlineNode, LinkMark, Paragraph, Table,
    TableCell, TableRow, TextMark,
};

pub(crate) struct ParsedDocument {
    pub(crate) root: BlockNode,
    pub(crate) root_starts: Option<Vec<usize>>,
    pub(crate) defines_links: bool,
    pub(crate) fallback: bool,
}

pub(crate) fn parse_document(source: &str) -> ParsedDocument {
    match std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        parse_document_inner(source)
    })) {
        Ok(document) => document,
        Err(_) => {
            log::error!("markdown parse panicked; falling back to plain text");
            let children = if source.is_empty() {
                Vec::new()
            } else {
                vec![BlockNode::Paragraph(Paragraph {
                    children: vec![plain_inline(source)],
                    ..Default::default()
                })]
            };
            ParsedDocument {
                root: BlockNode::Root { children },
                root_starts: None,
                defines_links: false,
                fallback: true,
            }
        }
    }
}

fn parse_document_inner(source: &str) -> ParsedDocument {
    let parser = rushdown::parser::Parser::with_extensions(
        rushdown::parser::Options::default(),
        rushdown::parser::gfm(rushdown::parser::GfmOptions::default())
            .and(super::math_parse::MathParser)
            .and(super::math_parse::MathBlockParser)
            .and(super::directive::DirectiveParser),
    );
    let (arena, doc_ref) = parser.parse(source, rushdown::parser::ParseOptions::default());
    let mut root_starts = Vec::new();
    let mut positions_available = true;
    let children = arena[doc_ref]
        .children(&arena)
        .filter_map(|child| {
            let block = block_node(&arena, child, source, None)?;
            if let Some(pos) = arena[child].pos() {
                root_starts.push(pos);
            } else {
                positions_available = false;
            }
            Some(block)
        })
        .collect();
    ParsedDocument {
        root: BlockNode::Root { children },
        root_starts: positions_available.then_some(root_starts),
        defines_links: defines_links(&arena, doc_ref),
        fallback: false,
    }
}

fn defines_links(arena: &Arena, container: NodeRef) -> bool {
    arena[container]
        .children(arena)
        .any(|child| match arena[child].kind_data() {
            KindData::LinkReferenceDefinition(_) => true,
            KindData::Blockquote(_) | KindData::List(_) | KindData::ListItem(_) => {
                defines_links(arena, child)
            }
            _ => false,
        })
}

fn block_node(
    arena: &Arena,
    node_ref: NodeRef,
    source: &str,
    list_spread: Option<bool>,
) -> Option<BlockNode> {
    let node = &arena[node_ref];
    let block = match node.kind_data() {
        KindData::Document(_) => BlockNode::Root {
            children: block_children(arena, node_ref, source, None),
        },
        KindData::Paragraph(_) => {
            let paragraph = inline_paragraph(arena, node_ref, source);
            if paragraph.children.is_empty() {
                return None;
            }
            split_math_blocks(paragraph)
        }
        KindData::Extension(extension)
            if extension.as_any().is::<super::math_parse::MathBlock>() =>
        {
            let paragraph = inline_paragraph(arena, node_ref, source);
            if paragraph.children.is_empty() {
                return None;
            }
            split_math_blocks(paragraph)
        }
        KindData::Extension(extension) => {
            let directive = extension
                .as_any()
                .downcast_ref::<super::directive::DirectiveBlock>()?;
            let lines = as_type_data!(node, Block)
                .source()
                .iter()
                .map(|line| line.str(source))
                .collect::<Vec<_>>();
            return directive.node(&lines);
        }
        KindData::Heading(heading) => BlockNode::Heading {
            level: heading.level(),
            children: inline_paragraph(arena, node_ref, source),
        },
        KindData::ThematicBreak(_) => BlockNode::HorizontalRule,
        KindData::CodeBlock(code) => {
            let value = code.value().iter(source).collect::<String>();
            let fenced = matches!(code.code_block_kind(), CodeBlockKind::Fenced);
            let lang = fenced
                .then(|| code.language(source))
                .filter(|lang| !lang.is_empty())
                .map(|lang| lang.value(source).into_owned().into());
            let (closed, open_line) = node
                .pos()
                .filter(|_| fenced)
                .map_or((false, false), |fence| {
                    fence_end(source, fence, code.value().iter(source).count())
                });
            BlockNode::CodeBlock(CodeBlock {
                code: value.into(),
                lang,
                closed,
                open_line,
                ..Default::default()
            })
        }
        KindData::Blockquote(_) => BlockNode::Blockquote {
            children: block_children(arena, node_ref, source, None),
        },
        KindData::List(list) => {
            let spread = !list.is_tight();
            BlockNode::List {
                children: block_children(arena, node_ref, source, Some(spread)),
                ordered: list.is_ordered(),
                start: list.start(),
            }
        }
        KindData::ListItem(item) => BlockNode::ListItem {
            children: block_children(arena, node_ref, source, None),
            spread: list_spread.unwrap_or(false),
            checked: item.task().map(|task| matches!(task, Task::Completed)),
        },
        KindData::HtmlBlock(html) => {
            let text = html.value().iter(source).collect::<String>();
            BlockNode::Paragraph(Paragraph {
                children: vec![plain_inline(text)],
                ..Default::default()
            })
        }
        KindData::LinkReferenceDefinition(_) => return None,
        KindData::Table(_) => table_node(arena, node_ref, source),
        _ => BlockNode::Unknown,
    };
    Some(block)
}

fn fence_end(source: &str, fence: usize, content_lines: usize) -> (bool, bool) {
    let line_after = |from: usize| source[from..].find('\n').map(|ix| from + ix + 1);
    let Some(&fence_char) = source.as_bytes().get(fence) else {
        return (false, false);
    };
    let fence_len = source[fence..]
        .bytes()
        .take_while(|byte| *byte == fence_char)
        .count();
    let Some(mut line) = line_after(fence) else {
        return (false, false);
    };
    for _ in 0..content_lines {
        let Some(next) = line_after(line) else {
            return (false, true);
        };
        line = next;
    }
    let closing = source[line..]
        .split('\n')
        .next()
        .unwrap_or_default()
        .trim_start_matches([' ', '\t', '>']);
    let run = closing
        .bytes()
        .take_while(|byte| *byte == fence_char)
        .count();
    (run >= fence_len && closing[run..].trim().is_empty(), false)
}

fn split_math_blocks(paragraph: Paragraph) -> BlockNode {
    if !paragraph
        .children
        .iter()
        .any(|node| node.math.as_ref().is_some_and(|math| math.display))
    {
        return BlockNode::Paragraph(paragraph);
    }
    let mut blocks = Vec::new();
    let mut pending = Paragraph::default();
    for node in paragraph.children {
        if let Some(math) = node.math.as_ref().filter(|math| math.display) {
            if !pending.text().trim().is_empty() {
                blocks.push(BlockNode::Paragraph(std::mem::take(&mut pending)));
            } else {
                pending = Paragraph::default();
            }
            blocks.push(BlockNode::CodeBlock(CodeBlock {
                code: math.source.clone().into(),
                lang: Some("latex".into()),
                ..Default::default()
            }));
        } else {
            pending.children.push(node);
        }
    }
    if !pending.text().trim().is_empty() {
        blocks.push(BlockNode::Paragraph(pending));
    }
    BlockNode::Root { children: blocks }
}

fn block_children(
    arena: &Arena,
    parent: NodeRef,
    source: &str,
    list_spread: Option<bool>,
) -> Vec<BlockNode> {
    arena[parent]
        .children(arena)
        .filter_map(|child| block_node(arena, child, source, list_spread))
        .collect()
}

fn table_node(arena: &Arena, table_ref: NodeRef, source: &str) -> BlockNode {
    let mut table = Table::default();
    for section_ref in arena[table_ref].children(arena) {
        match arena[section_ref].kind_data() {
            KindData::TableHeader(_) => {
                for row_ref in arena[section_ref].children(arena) {
                    if matches!(arena[row_ref].kind_data(), KindData::TableRow(_)) {
                        let (row, aligns) = table_row(arena, row_ref, source, true);
                        table.children.push(row);
                        table.column_aligns = aligns;
                    }
                }
            }
            KindData::TableBody(_) => {
                for row_ref in arena[section_ref].children(arena) {
                    if matches!(arena[row_ref].kind_data(), KindData::TableRow(_)) {
                        table
                            .children
                            .push(table_row(arena, row_ref, source, false).0);
                    }
                }
            }
            KindData::TableRow(_) => {
                let (row, aligns) =
                    table_row(arena, section_ref, source, table.children.is_empty());
                if table.children.is_empty() {
                    table.column_aligns = aligns;
                }
                table.children.push(row);
            }
            _ => {}
        }
    }
    BlockNode::Table(table)
}

fn table_row(
    arena: &Arena,
    row_ref: NodeRef,
    source: &str,
    header: bool,
) -> (TableRow, Vec<ColumnumnAlign>) {
    let mut row = TableRow::default();
    let mut aligns = Vec::new();
    for cell_ref in arena[row_ref].children(arena) {
        let KindData::TableCell(cell) = arena[cell_ref].kind_data() else {
            continue;
        };
        if header {
            aligns.push(match cell.alignment() {
                TableCellAlignment::Center => ColumnumnAlign::Center,
                TableCellAlignment::Right => ColumnumnAlign::Right,
                TableCellAlignment::Left | TableCellAlignment::None => ColumnumnAlign::Left,
                _ => ColumnumnAlign::Left,
            });
        }
        row.children.push(TableCell {
            children: inline_paragraph(arena, cell_ref, source),
        });
    }
    (row, aligns)
}

fn inline_paragraph(arena: &Arena, parent: NodeRef, source: &str) -> Paragraph {
    let mut paragraph = Paragraph::default();
    for child in arena[parent].children(arena) {
        parse_inline(&mut paragraph, arena, child, source);
    }
    paragraph.children = super::directive::with_source_marks(paragraph.children);
    paragraph
}

fn parse_inline(
    paragraph: &mut Paragraph,
    arena: &Arena,
    node_ref: NodeRef,
    source: &str,
) -> String {
    match arena[node_ref].kind_data() {
        KindData::Extension(extension)
            if let Some(directive) = extension
                .as_any()
                .downcast_ref::<super::directive::DirectiveSpan>() =>
        {
            let node = directive.node();
            let label = node.text.to_string();
            paragraph.children.push(node);
            label
        }
        KindData::Extension(extension) => {
            let Some(math) = extension
                .as_any()
                .downcast_ref::<super::math_parse::MathSpan>()
            else {
                return String::new();
            };
            let mut node = plain_inline(math.source.clone());
            node.math = Some(math.clone());
            paragraph.children.push(node);
            math.source.clone()
        }
        KindData::Text(text) => {
            let mut value = text.value().value(source).into_owned();
            if text.has_qualifiers(TextQualifier::SOFT_LINE_BREAK)
                || text.has_qualifiers(TextQualifier::HARD_LINE_BREAK)
            {
                value.push('\n');
            }
            paragraph.children.push(plain_inline(value.clone()));
            value
        }
        KindData::CodeSpan(code) => {
            let value = code.value().value(source).into_owned();
            paragraph
                .children
                .push(marked_inline(value.clone(), TextMark::default().code()));
            value
        }
        KindData::Emphasis(_) => merge_children_with_mark(
            paragraph,
            arena,
            node_ref,
            source,
            TextMark::default().italic(),
        ),
        KindData::Strong(_) => merge_children_with_mark(
            paragraph,
            arena,
            node_ref,
            source,
            TextMark::default().bold(),
        ),
        KindData::Strikethrough(_) => merge_children_with_mark(
            paragraph,
            arena,
            node_ref,
            source,
            TextMark::default().strikethrough(),
        ),
        KindData::Link(link) => merge_children_with_mark(
            paragraph,
            arena,
            node_ref,
            source,
            TextMark::default().link(LinkMark {
                url: destination(link.destination(), source).into(),
                title: link
                    .title()
                    .as_option()
                    .map(|title| title.value(source).into_owned().into()),
            }),
        ),
        KindData::Image(image) => {
            let alt = descendant_text(arena, node_ref, source);
            paragraph.children.push(InlineNode::image(ImageNode {
                url: destination(image.destination(), source).into(),
                title: image
                    .title()
                    .as_option()
                    .map(|title| title.value(source).into_owned().into()),
                alt: Some(alt.into()),
                ..Default::default()
            }));
            String::new()
        }
        KindData::RawHtml(html) => {
            let raw = html.str(source).into_owned();
            let value = match raw.trim().to_ascii_lowercase().as_str() {
                "<br>" | "<br/>" | "<br />" => "\n".to_string(),
                _ => raw,
            };
            paragraph.children.push(plain_inline(value.clone()));
            value
        }
        _ => String::new(),
    }
}

fn merge_children_with_mark(
    paragraph: &mut Paragraph,
    arena: &Arena,
    parent: NodeRef,
    source: &str,
    mark: TextMark,
) -> String {
    let mut text = String::new();
    let mut merged_text = String::new();
    let mut merged_marks = Vec::new();

    for child in arena[parent].children(arena) {
        let mut child_paragraph = Paragraph::default();
        text.push_str(&parse_inline(&mut child_paragraph, arena, child, source));
        for node in child_paragraph.children {
            if node.math.is_some() || node.directive.is_some() {
                push_merged(paragraph, &mut merged_text, &mut merged_marks, mark.clone());
                paragraph.children.push(node);
                continue;
            }
            let offset = merged_text.len();
            merged_text.push_str(&node.text);
            merged_marks.extend(
                node.marks.into_iter().map(|(range, child_mark)| {
                    (range.start + offset..range.end + offset, child_mark)
                }),
            );
            if let Some(mut image) = node.image {
                if let Some(link) = mark.link.clone() {
                    image.link = Some(link);
                }
                push_merged(paragraph, &mut merged_text, &mut merged_marks, mark.clone());
                paragraph.children.push(InlineNode::image(image));
            }
        }
    }
    push_merged(paragraph, &mut merged_text, &mut merged_marks, mark);
    text
}

fn push_merged(
    paragraph: &mut Paragraph,
    text: &mut String,
    marks: &mut Vec<(std::ops::Range<usize>, TextMark)>,
    mark: TextMark,
) {
    if text.is_empty() {
        return;
    }
    let value = std::mem::take(text);
    let mut node = InlineNode::new(value).marks(std::mem::take(marks));
    if node.marks.is_empty() {
        node.marks.push((0..node.text.len(), mark));
    } else {
        for (_, existing) in &mut node.marks {
            existing.merge(mark.clone());
        }
    }
    paragraph.children.push(node);
}

fn plain_inline(text: impl Into<String>) -> InlineNode {
    let text = text.into();
    let len = text.len();
    InlineNode::new(text).marks(vec![(0..len, TextMark::default())])
}

fn marked_inline(text: String, mark: TextMark) -> InlineNode {
    let len = text.len();
    InlineNode::new(text).marks(vec![(0..len, mark)])
}

fn descendant_text(arena: &Arena, parent: NodeRef, source: &str) -> String {
    let mut result = String::new();
    for child in arena[parent].children(arena) {
        match arena[child].kind_data() {
            KindData::Text(text) => result.push_str(&text.value().value(source)),
            KindData::CodeSpan(code) => result.push_str(&code.value().value(source)),
            _ => result.push_str(&descendant_text(arena, child, source)),
        }
    }
    result
}

fn destination(value: &rushdown::text::Value, source: &str) -> String {
    value.str(source).into_owned()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn parse(source: &str) -> BlockNode {
        parse_document(source).root
    }

    fn root_children(source: &str) -> Vec<BlockNode> {
        let BlockNode::Root { children, .. } = parse(source) else {
            panic!("expected root");
        };
        children
    }

    fn paragraph(source: &str) -> Paragraph {
        let mut children = root_children(source);
        let BlockNode::Paragraph(paragraph) = children.remove(0) else {
            panic!("expected paragraph");
        };
        paragraph
    }

    #[test]
    fn math_delimiters_preserve_tex_inside_markdown() {
        for source in [
            r"before \(x_i^2+\frac{1}{2}\) after",
            r"before $x_i^2+\frac{1}{2}$ after",
            r"before **\(x_i^2+\frac{1}{2}\)** after",
        ] {
            let p = paragraph(source);
            let formulas: Vec<_> = p
                .children
                .iter()
                .filter_map(|node| node.math.as_ref())
                .collect();
            assert_eq!(formulas.len(), 1, "{source}");
            assert_eq!(formulas[0].source, r"x_i^2+\frac{1}{2}");
            assert_eq!(p.text(), r"before x_i^2+\frac{1}{2} after");
        }
        for source in [
            r"Cost $5 and $10.",
            r"`$x$` and `\(y\)`",
            r"\$x\$",
            r"unfinished \(x_i",
        ] {
            assert!(
                paragraph(source)
                    .children
                    .iter()
                    .all(|node| node.math.is_none()),
                "{source}"
            );
        }
        let source = r"1. Hessian

   \[
   H=\begin{pmatrix}
   x&-y\\
   -y&-x
   \end{pmatrix}
   \]

   Next paragraph.";
        let document = parse(source);
        assert!(
            document.text().contains(
                r"H=\begin{pmatrix}
x&-y\\
-y&-x
\end{pmatrix}"
            ),
            "{}",
            document.text()
        );
        assert!(document.text().contains("Next paragraph."));
    }

    #[test]
    fn display_math_lines_are_not_paragraph_structure() {
        let source = "Differentiating gives\n\\[\n\\frac{d}{dt}K(t)\n=\n-C t^q\n\\tag{30}\n\\]\nafter reducing.\n\n$$\nx = y\n---\n$$\n";
        let blocks = root_children(source);
        let latex: Vec<_> = blocks
            .iter()
            .filter_map(|block| match block {
                BlockNode::Root { children } => Some(children),
                _ => None,
            })
            .flatten()
            .filter_map(|block| match block {
                BlockNode::CodeBlock(code) if code.lang.as_deref() == Some("latex") => {
                    Some(code.code.to_string())
                }
                _ => None,
            })
            .collect();
        assert_eq!(
            latex,
            [
                "\n\\frac{d}{dt}K(t)\n=\n-C t^q\n\\tag{30}\n",
                "\nx = y\n---\n"
            ],
            "{blocks:?}"
        );
        assert!(
            !blocks.iter().any(|block| matches!(
                block,
                BlockNode::Heading { .. } | BlockNode::HorizontalRule
            )),
            "{blocks:?}"
        );
        let text = parse(source).text();
        assert!(text.contains("Differentiating gives"), "{text}");
        assert!(text.contains("after reducing."), "{text}");

        let text = parse("\\[ x \\] after $$ y $$ end").text();
        assert!(text.contains("after") && text.contains("end"), "{text}");
    }
}
