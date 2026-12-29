use std::borrow::Cow;

use rushdown::{
    as_type_data_mut,
    ast::{Arena, InlineChars, KindData, NodeKind, NodeRef, NodeType, PrettyPrint},
    parser::{BlockParser, Context, InlineParser, NoParserOptions, Parser, ParserExtension, State},
    text::{BasicReader, BlockReader, Reader},
};

use super::nodes::{BlockNode, InlineNode, Paragraph, TextMark};

const FILE: &str = "codex-file-citation";
const WRITING: &str = "writing";
const NAMES: [&str; 17] = [
    FILE,
    "codex-annotation",
    "codex-resource",
    "code-comment",
    "browser-complete",
    "artifact-template",
    "inbox-item",
    "codex-inline-vis",
    "codex-live-vis",
    "codex-realtime-inline",
    "git-stage",
    "git-commit",
    "git-create-branch",
    "git-push",
    "git-create-pr",
    "archive-thread",
    WRITING,
];
const PAGE_OPEN: &str = "\u{e200}visualize\u{e202}";
const SOURCE_OPEN: &str = "【F:";
const PAGE_CLOSE: char = '\u{e201}';

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Directive {
    File(FileCitation),
    Annotation {
        index: String,
    },
    Resource {
        label: String,
        target: Option<String>,
    },
    Completed,
    Comment {
        priority: Option<u8>,
        file: FileCitation,
    },
    Inbox,
    Template {
        name: String,
        kind: Option<String>,
        directory: String,
    },
    Page {
        path: Option<String>,
        title: Option<String>,
    },
    Git {
        step: GitStep,
        cwd: Option<String>,
        branch: Option<String>,
        url: Option<String>,
    },
    ArchiveThread,
    Writing(Writing),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum GitStep {
    Stage,
    Commit,
    CreateBranch,
    Push,
    CreatePullRequest,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct FileCitation {
    pub(super) path: String,
    pub(super) place: Option<Place>,
    pub(super) live: bool,
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Place {
    Lines { start: String, end: Option<String> },
    Cells(String),
    Slide(String),
    Page(String),
}

#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Writing {
    pub(super) heading: Option<String>,
    pub(super) to: Option<String>,
    pub(super) cc: Option<String>,
    pub(super) bcc: Option<String>,
    pub(super) text: String,
}

impl FileCitation {
    pub(super) fn name(&self) -> &str {
        let path = self.path.trim_end_matches(['/', '\\']);
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    }
}

impl Directive {
    pub(super) fn draws_text(&self) -> bool {
        matches!(
            self,
            Self::Completed | Self::Comment { .. } | Self::Inbox | Self::Writing(_)
        )
    }
}

#[derive(Debug, Clone)]
struct Written {
    name: String,
    attributes: Vec<(String, String)>,
}

enum Scan<T> {
    Whole(T, usize),
    Unfinished,
    Other,
}

fn scan(text: &str) -> Scan<Written> {
    let colons = text.bytes().take_while(|byte| *byte == b':').count();
    if !(1..=3).contains(&colons) {
        return Scan::Other;
    }
    let rest = &text[colons..];
    let name_len = rest
        .bytes()
        .take_while(|byte| byte.is_ascii_alphanumeric() || *byte == b'-')
        .count();
    let (name, attributes) = rest.split_at(name_len);
    if attributes.is_empty() {
        return if NAMES.iter().any(|known| known.starts_with(name)) {
            Scan::Unfinished
        } else {
            Scan::Other
        };
    }
    if !NAMES.contains(&name) || (colons == 3) != (name == WRITING) {
        return Scan::Other;
    }
    match scan_attributes(attributes) {
        Scan::Whole(attributes, len) => Scan::Whole(
            Written {
                name: name.to_owned(),
                attributes,
            },
            colons + name_len + len,
        ),
        Scan::Unfinished => Scan::Unfinished,
        Scan::Other => Scan::Other,
    }
}

fn scan_attributes(text: &str) -> Scan<Vec<(String, String)>> {
    let Some(body) = text.strip_prefix('{') else {
        return Scan::Other;
    };
    let mut attributes = Vec::new();
    let mut rest = body;
    loop {
        rest = rest.trim_start_matches([' ', '\t']);
        if let Some(after) = rest.strip_prefix('}') {
            return Scan::Whole(attributes, text.len() - after.len());
        }
        let key_len = rest
            .bytes()
            .take_while(|byte| byte.is_ascii_alphanumeric() || matches!(byte, b'_' | b'-'))
            .count();
        let (key, after) = rest.split_at(key_len);
        if after.is_empty() {
            return Scan::Unfinished;
        }
        if key.is_empty() {
            return Scan::Other;
        }
        let Some(value) = after.strip_prefix('=') else {
            attributes.push((key.to_owned(), String::new()));
            rest = after;
            continue;
        };
        let (value, after) = match value.chars().next() {
            None => return Scan::Unfinished,
            Some(quote @ ('"' | '\'')) => {
                let value = &value[1..];
                let end = value
                    .char_indices()
                    .find(|(at, ch)| *ch == quote && !value[..*at].ends_with('\\'));
                let Some((end, _)) = end else {
                    return if value.contains('\n') {
                        Scan::Other
                    } else {
                        Scan::Unfinished
                    };
                };
                (&value[..end], &value[end + 1..])
            }
            Some(_) => {
                let Some(end) = value.find([' ', '\t', '\n', '}']) else {
                    return Scan::Unfinished;
                };
                value.split_at(end)
            }
        };
        attributes.push((key.to_owned(), decoded(value)));
        rest = after;
    }
}

fn decoded(value: &str) -> String {
    let value = value.replace("\\\"", "\"");
    if !value.contains('&') {
        return value;
    }
    let bytes = rushdown::util::resolve_numeric_references(value.as_bytes());
    let bytes = rushdown::util::resolve_entity_references(bytes);
    String::from_utf8_lossy(&bytes).into_owned()
}

fn scan_page(line: &str) -> Option<Written> {
    let target = line
        .trim()
        .strip_prefix(PAGE_OPEN)?
        .strip_suffix(PAGE_CLOSE)?;
    let mut attributes = Vec::new();
    match serde_json::from_str::<serde_json::Value>(target) {
        Ok(serde_json::Value::Object(fields)) => {
            for (key, value) in fields {
                if let serde_json::Value::String(value) = value {
                    attributes.push((key, value));
                }
            }
        }
        _ => attributes.push(("path".to_owned(), target.to_owned())),
    }
    Some(Written {
        name: "codex-inline-vis".to_owned(),
        attributes,
    })
}

fn scan_source_mark(text: &str) -> Option<(FileCitation, usize)> {
    let body = text.strip_prefix(SOURCE_OPEN)?;
    let (body, _) = body.split_once('】')?;
    let (path, lines) = body.split_once('†')?;
    let (start, end) = match lines.split_once('-') {
        Some((start, end)) => (start, Some(end)),
        None => (lines, None),
    };
    let number = |line: &str| {
        let digits = line.strip_prefix('L').unwrap_or(line);
        (!digits.is_empty() && digits.bytes().all(|byte| byte.is_ascii_digit()))
            .then(|| digits.to_owned())
    };
    let place = Place::Lines {
        start: number(start)?,
        end: match end {
            Some(end) => Some(number(end)?),
            None => None,
        },
    };
    let file = FileCitation {
        path: path.to_owned(),
        place: Some(place),
        live: false,
    };
    Some((file, SOURCE_OPEN.len() + body.len() + "】".len()))
}

pub(super) fn with_source_marks(nodes: Vec<InlineNode>) -> Vec<InlineNode> {
    let is_plain = |node: &InlineNode| {
        node.image.is_none()
            && node.math.is_none()
            && node.directive.is_none()
            && node
                .marks
                .iter()
                .all(|(_, mark)| *mark == TextMark::default())
    };
    let whole = |nodes: &[InlineNode]| {
        nodes
            .iter()
            .map(|node| node.text.as_ref())
            .collect::<String>()
    };
    if !whole(&nodes).contains(SOURCE_OPEN) {
        return nodes;
    }
    nodes
        .chunk_by(|left, right| is_plain(left) && is_plain(right))
        .flat_map(|run| {
            if is_plain(&run[0]) {
                split_source_marks(&whole(run))
            } else {
                run.to_vec()
            }
        })
        .collect()
}

fn split_source_marks(text: &str) -> Vec<InlineNode> {
    let plain = |text: &str| {
        InlineNode::new(text.to_owned()).marks(vec![(0..text.len(), TextMark::default())])
    };
    let mut nodes = Vec::new();
    let mut written = 0;
    let mut at = 0;
    while let Some(open) = text[at..].find(SOURCE_OPEN) {
        at += open;
        let Some((file, len)) = scan_source_mark(&text[at..]) else {
            at += SOURCE_OPEN.len();
            continue;
        };
        if written < at {
            nodes.push(plain(&text[written..at]));
        }
        nodes.push(DirectiveSpan(Directive::File(file)).node());
        at += len;
        written = at;
    }
    if written < text.len() || nodes.is_empty() {
        nodes.push(plain(&text[written..]));
    }
    nodes
}

pub(super) fn unfinished_from(text: &str) -> usize {
    let line = text.rfind('\n').map_or(0, |at| at + 1);
    let mut at = line;
    while let Some(colon) = text[at..].find(':') {
        at += colon;
        match scan(&text[at..]) {
            Scan::Unfinished => return at,
            Scan::Whole(_, len) => at += len,
            Scan::Other => {
                at += text[at..].bytes().take_while(|byte| *byte == b':').count();
            }
        }
    }
    text.len()
}

impl Written {
    fn get(&self, key: &str) -> Option<String> {
        self.attributes
            .iter()
            .find(|(name, value)| name == key && !value.trim().is_empty())
            .map(|(_, value)| value.clone())
    }

    fn any(&self, keys: &[&str]) -> Option<String> {
        keys.iter().find_map(|key| self.get(key))
    }

    fn file(&self) -> Option<FileCitation> {
        let place = self
            .get("line_range_start")
            .map(|start| Place::Lines {
                start,
                end: self.get("line_range_end"),
            })
            .or_else(|| {
                let sheet = self.get("sheet")?;
                Some(Place::Cells(
                    match self.any(&["range", "label", "object_id"]) {
                        Some(part) => format!("{sheet}!{part}"),
                        None => sheet,
                    },
                ))
            })
            .or_else(|| self.get("slide_number").map(Place::Slide))
            .or_else(|| self.get("page_number").map(Place::Page));
        Some(FileCitation {
            path: self.get("path")?,
            place,
            live: self.get("mode").as_deref() == Some("live"),
        })
    }

    fn inline(&self) -> Option<Directive> {
        match self.name.as_str() {
            FILE => self.file().map(Directive::File),
            "codex-annotation" => Some(Directive::Annotation {
                index: self.get("index")?,
            }),
            "codex-resource" => {
                let target = self.any(&["url", "uri", "path"]);
                Some(Directive::Resource {
                    label: self
                        .any(&["title", "name", "label"])
                        .or_else(|| target.clone())?,
                    target,
                })
            }
            _ => None,
        }
    }

    fn block(&self, body: &str) -> Option<BlockNode> {
        let drawn = |directive: Directive, text: &str| BlockNode::Directive {
            directive,
            children: vec![line(text, TextMark::default())],
        };
        let git = |step| {
            Some(BlockNode::Directive {
                directive: Directive::Git {
                    step,
                    cwd: self.get("cwd"),
                    branch: self.get("branch"),
                    url: self.get("url"),
                },
                children: Vec::new(),
            })
        };
        match self.name.as_str() {
            FILE => {
                let file = self.file()?;
                let name = file.name().to_owned();
                Some(drawn(Directive::File(file), &name))
            }
            "browser-complete" => Some(drawn(Directive::Completed, self.get("title")?.trim())),
            "code-comment" => {
                let title = self.get("title")?;
                let marked = title
                    .strip_prefix("[P")
                    .and_then(|rest| rest.split_once(']'))
                    .and_then(|(level, rest)| Some((level.parse::<u8>().ok()?, rest.trim())));
                let (level, title) = match marked {
                    Some((level, rest)) => (Some(level), rest),
                    None => (None, title.trim()),
                };
                let mut children = vec![line(title, TextMark::default().bold())];
                children.extend(markdown_blocks(&self.get("body")?));
                Some(BlockNode::Directive {
                    directive: Directive::Comment {
                        priority: self
                            .get("priority")
                            .and_then(|priority| priority.trim_start_matches('P').parse().ok())
                            .or(level),
                        file: FileCitation {
                            path: self.get("file")?,
                            place: self.get("start").map(|start| Place::Lines {
                                start,
                                end: self.get("end"),
                            }),
                            live: false,
                        },
                    },
                    children,
                })
            }
            "inbox-item" => {
                let mut children = vec![line(&self.get("title")?, TextMark::default().bold())];
                children.extend(
                    self.get("summary")
                        .map(|summary| line(&summary, TextMark::default())),
                );
                Some(BlockNode::Directive {
                    directive: Directive::Inbox,
                    children,
                })
            }
            "artifact-template" => {
                let name = self.any(&["display_name", "skill_name"])?;
                Some(drawn(
                    Directive::Template {
                        name: name.clone(),
                        kind: self.get("artifact_kind"),
                        directory: self.get("skill_directory")?,
                    },
                    &name,
                ))
            }
            "codex-inline-vis" | "codex-live-vis" => {
                let path = self.any(&["path", "file"]);
                if path.is_none() && self.name == "codex-inline-vis" {
                    return None;
                }
                Some(BlockNode::Directive {
                    directive: Directive::Page {
                        path,
                        title: self.get("title"),
                    },
                    children: Vec::new(),
                })
            }
            "codex-realtime-inline" => Some(BlockNode::Root {
                children: Vec::new(),
            }),
            "git-stage" => git(GitStep::Stage),
            "git-commit" => git(GitStep::Commit),
            "git-create-branch" => git(GitStep::CreateBranch),
            "git-push" => git(GitStep::Push),
            "git-create-pr" => git(GitStep::CreatePullRequest),
            "archive-thread" => Some(BlockNode::Directive {
                directive: Directive::ArchiveThread,
                children: Vec::new(),
            }),
            WRITING => Some(BlockNode::Directive {
                directive: Directive::Writing(Writing {
                    heading: self.any(&["subject", "title"]),
                    to: self.get("recipient"),
                    cc: self.get("cc"),
                    bcc: self.get("bcc"),
                    text: body.trim_matches('\n').to_owned(),
                }),
                children: markdown_blocks(body),
            }),
            _ => None,
        }
    }
}

fn line(text: &str, mark: TextMark) -> BlockNode {
    BlockNode::Paragraph(Paragraph {
        children: vec![InlineNode::new(text.to_owned()).marks(vec![(0..text.len(), mark)])],
        ..Default::default()
    })
}

fn markdown_blocks(source: &str) -> Vec<BlockNode> {
    match super::parse::parse_document(source).root {
        BlockNode::Root { children } => children,
        block => vec![block],
    }
}

#[derive(Debug)]
pub(super) struct DirectiveSpan(Directive);

impl DirectiveSpan {
    pub(super) fn node(&self) -> InlineNode {
        let label = match &self.0 {
            Directive::File(file) => file.name().to_owned(),
            Directive::Annotation { index } => format!("[{index}]"),
            Directive::Resource { label, .. } => label.clone(),
            _ => unreachable!("only these are written inside a line"),
        };
        let len = label.len();
        let mut node = InlineNode::new(label).marks(vec![(0..len, TextMark::default())]);
        node.directive = Some(self.0.clone());
        node
    }
}

impl NodeKind for DirectiveSpan {
    fn typ(&self) -> NodeType {
        NodeType::Inline
    }
    fn kind_name(&self) -> &'static str {
        "Directive"
    }
}

impl InlineChars for DirectiveSpan {}

impl PrettyPrint for DirectiveSpan {
    fn pretty_print(&self, _: &mut dyn std::fmt::Write, _: &str, _: usize) -> std::fmt::Result {
        Ok(())
    }
}

#[derive(Debug)]
pub(super) struct DirectiveParser;

impl ParserExtension for DirectiveParser {
    fn apply(self, parser: &mut Parser) {
        parser.add_inline_parser(
            || Box::new(DirectiveParser) as Box<dyn InlineParser>,
            NoParserOptions,
            50,
        );
        parser.add_block_parser(
            || Box::new(DirectiveParser) as Box<dyn BlockParser>,
            NoParserOptions,
            50,
        );
    }
}

impl InlineParser for DirectiveParser {
    fn trigger(&self) -> &[u8] {
        b":"
    }

    fn parse(
        &self,
        arena: &mut Arena,
        _: NodeRef,
        reader: &mut BlockReader,
        _: &mut Context,
    ) -> Option<NodeRef> {
        let (line, _) = reader.peek_line()?;
        let Scan::Whole(written, len) = scan(&line) else {
            return None;
        };
        let directive = written.inline()?;
        reader.advance(len);
        Some(arena.new_node(KindData::Extension(Box::new(DirectiveSpan(directive)))))
    }
}

#[derive(Debug)]
pub(super) struct DirectiveBlock {
    written: Vec<Written>,
}

impl DirectiveBlock {
    fn holds_text(&self) -> bool {
        self.written.iter().any(|written| written.name == WRITING)
    }

    pub(super) fn node(&self, lines: &[Cow<'_, str>]) -> Option<BlockNode> {
        let body = lines.get(1..).unwrap_or_default();
        let body = match body.split_last() {
            Some((last, body)) if closes(last) => body,
            _ => body,
        }
        .concat();
        let mut blocks = self
            .written
            .iter()
            .filter_map(|written| written.block(&body))
            .collect::<Vec<_>>();
        match blocks.len() {
            0 => None,
            1 => blocks.pop(),
            _ => Some(BlockNode::Root { children: blocks }),
        }
    }
}

fn closes(line: &str) -> bool {
    let line = line.trim();
    line.len() >= 3 && line.bytes().all(|byte| byte == b':')
}

impl NodeKind for DirectiveBlock {
    fn typ(&self) -> NodeType {
        NodeType::LeafBlock
    }
    fn kind_name(&self) -> &'static str {
        "DirectiveBlock"
    }
}

impl InlineChars for DirectiveBlock {}

impl PrettyPrint for DirectiveBlock {
    fn pretty_print(&self, _: &mut dyn std::fmt::Write, _: &str, _: usize) -> std::fmt::Result {
        Ok(())
    }
}

fn whole_line(line: &str, in_list_item: bool) -> Option<Vec<Written>> {
    if let Some(page) = scan_page(line) {
        return Some(vec![page]);
    }
    let mut written = Vec::new();
    let mut rest = line.trim();
    while !rest.is_empty() {
        let Scan::Whole(next, len) = scan(rest) else {
            return None;
        };
        if next.block("").is_none() || (in_list_item && next.name == FILE) {
            return None;
        }
        written.push(next);
        rest = rest[len..].trim_start();
    }
    (!written.is_empty()).then_some(written)
}

impl BlockParser for DirectiveParser {
    fn trigger(&self) -> &[u8] {
        b":\xee"
    }

    fn open(
        &self,
        arena: &mut Arena,
        parent: NodeRef,
        reader: &mut BasicReader,
        ctx: &mut Context,
    ) -> Option<(NodeRef, State)> {
        let (line, segment) = reader.peek_line()?;
        let in_list_item = matches!(arena[parent].kind_data(), KindData::ListItem(_));
        let written = whole_line(&line[ctx.block_offset()?..], in_list_item)?;
        let node_ref = arena.new_node(KindData::Extension(Box::new(DirectiveBlock { written })));
        as_type_data_mut!(arena, node_ref, Block).append_source_line(segment);
        reader.advance_to_eol();
        Some((node_ref, State::NO_CHILDREN))
    }

    fn cont(
        &self,
        arena: &mut Arena,
        node_ref: NodeRef,
        reader: &mut BasicReader,
        _: &mut Context,
    ) -> Option<State> {
        let KindData::Extension(extension) = arena[node_ref].kind_data() else {
            return None;
        };
        if !extension
            .as_any()
            .downcast_ref::<DirectiveBlock>()?
            .holds_text()
        {
            return None;
        }
        let (_, segment) = reader.peek_line()?;
        let block = as_type_data_mut!(arena, node_ref, Block);
        let lines = block.source();
        if lines.len() > 1 && closes(&lines.last()?.str(reader.source())) {
            return None;
        }
        block.append_source_line(segment);
        reader.advance_to_eol();
        Some(State::NO_CHILDREN)
    }

    fn can_interrupt_paragraph(&self) -> bool {
        true
    }
}
