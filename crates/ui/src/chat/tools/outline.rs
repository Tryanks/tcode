use crate::scroll::AutoscrollTarget as _;
use crate::ui_prelude::*;

use super::window::section;
use super::{Call, ToolCtx};

const MAX_ROWS: usize = 400;

#[derive(Debug, Default, PartialEq)]
pub(in crate::chat) struct Node {
    pub(in crate::chat) depth: usize,
    pub(in crate::chat) role: String,
    pub(in crate::chat) name: Option<String>,
    pub(in crate::chat) value: Option<String>,
    pub(in crate::chat) detail: Option<String>,
    pub(in crate::chat) reference: Option<String>,
    pub(in crate::chat) mark: Option<char>,
}

pub(in crate::chat) fn parse_line(line: &str) -> Option<Node> {
    let trimmed = line.trim_start_matches(' ');
    let depth = (line.len() - trimmed.len()) / 2;
    let mut rest = trimmed;
    let mut node = Node {
        depth,
        ..Node::default()
    };
    if let Some(scored) = rest.strip_prefix("score=") {
        rest = scored.split_once(' ')?.1;
    }
    if let Some((mark, marked)) = rest
        .split_once(' ')
        .filter(|(mark, _)| matches!(*mark, "+" | "~" | "-"))
    {
        node.mark = mark.chars().next();
        rest = marked;
        if let Some((old, new)) = rest.split_once(" -> ")
            && !old.contains(' ')
        {
            rest = new;
        }
    }
    let (reference, after) = rest.split_once(' ')?;
    let digits = reference.strip_prefix("@e")?;
    if digits.is_empty() || !digits.bytes().all(|byte| byte.is_ascii_digit()) {
        return None;
    }
    node.reference = Some(reference.to_owned());
    describe(node, after)
}

fn describe(mut node: Node, text: &str) -> Option<Node> {
    let (role, mut after) = text.split_once(' ').unwrap_or((text, ""));
    if role.is_empty() {
        return None;
    }
    node.role = role.to_owned();
    if let Some((name, tail)) = quoted(after) {
        node.name = Some(name);
        after = tail.trim_start();
    }
    if let Some((value, tail)) = after.strip_prefix("value=").and_then(quoted) {
        node.value = Some(value);
        after = tail.trim_start();
    }
    node.detail = Some(after.trim().to_owned()).filter(|detail| !detail.is_empty());
    Some(node)
}

fn quoted(text: &str) -> Option<(String, &str)> {
    let body = text.strip_prefix('"')?;
    let mut value = String::new();
    let mut chars = body.char_indices();
    while let Some((index, ch)) = chars.next() {
        match ch {
            '"' => return Some((value, &body[index + 1..])),
            '\\' => match chars.next()?.1 {
                'n' => value.push('\n'),
                't' => value.push('\t'),
                'r' => value.push('\r'),
                other => value.push(other),
            },
            other => value.push(other),
        }
    }
    None
}

pub(in crate::chat) fn page_nodes(outline: &str) -> Vec<Node> {
    outline
        .lines()
        .filter_map(|line| {
            parse_line(line).or_else(|| {
                let text = line.trim_start_matches(' ');
                let node = Node {
                    depth: (line.len() - text.len()) / 2,
                    ..Node::default()
                };
                describe(node, text)
            })
        })
        .collect()
}

const NOTES_OPEN: &str = "<computer_use_harness>";
const NOTES_CLOSE: &str = "</computer_use_harness>";

pub(in crate::chat) fn nodes(text: &str) -> Vec<Node> {
    let mut nodes = Vec::new();
    let mut in_notes = false;
    for line in text.lines() {
        match line.trim() {
            NOTES_OPEN => in_notes = true,
            NOTES_CLOSE => in_notes = false,
            _ if !in_notes => nodes.extend(parse_line(line)),
            _ => {}
        }
    }
    nodes
}

pub(in crate::chat) fn section_of(
    call: &Call<'_>,
    nodes: &[Node],
    caption: &str,
    count: String,
    ctx: &mut ToolCtx<'_, '_>,
) -> Option<AnyElement> {
    if nodes.is_empty() {
        return None;
    }
    let key = format!("tool-tree-{}", call.id());
    let open = ctx.is_open(&key);
    let on_click = ctx.toggle(call.entry, key.clone());
    let rows = open.then(|| {
        let cx = ctx.app();
        let theme = cx.theme();
        let mono = theme.mono_font_family.clone();
        let shown = &nodes[..nodes.len().min(MAX_ROWS)];
        let rows = shown.iter().enumerate().map(|(index, node)| {
            let selector = format!("{key}-{index}");
            let mark_color = match node.mark {
                Some('+') => theme.success_foreground,
                Some('-') => theme.danger_foreground,
                _ => theme.warning_foreground,
            };
            h_flex()
                .full_min()
                .gap_1p5()
                .pl(px(node.depth as f32 * 12.))
                .dbg(selector)
                .when_some(node.mark, |row, mark| {
                    row.child(
                        div()
                            .flex_none()
                            .font_family(mono.clone())
                            .text_color(mark_color)
                            .child(mark.to_string()),
                    )
                })
                .child(
                    div()
                        .flex_none()
                        .font_family(mono.clone())
                        .text_color(theme.muted_foreground)
                        .child(node.role.clone()),
                )
                .when_some(node.name.clone(), |row, name| {
                    row.child(
                        div()
                            .clip_min()
                            .text_color(theme.foreground.opacity(0.9))
                            .child(fade_text(name)),
                    )
                })
                .when_some(node.value.clone(), |row, value| {
                    row.child(
                        div()
                            .min_w_0()
                            .max_w(px(220.))
                            .overflow_hidden()
                            .text_color(theme.muted_foreground)
                            .child(fade_text(format!("= {value}"))),
                    )
                })
                .when_some(node.detail.clone(), |row, detail| {
                    row.child(
                        div()
                            .flex_none()
                            .max_w(px(200.))
                            .overflow_hidden()
                            .font_family(mono.clone())
                            .text_color(theme.muted_foreground.opacity(0.6))
                            .child(fade_text(detail)),
                    )
                })
                .when_some(node.reference.clone(), |row, reference| {
                    row.child(
                        div()
                            .flex_none()
                            .max_w(px(180.))
                            .overflow_hidden()
                            .font_family(mono.clone())
                            .text_color(theme.muted_foreground.opacity(0.45))
                            .child(fade_text(reference)),
                    )
                })
                .into_any_element()
        });
        let beyond = (nodes.len() > MAX_ROWS).then(|| {
            div()
                .text_color(theme.muted_foreground)
                .child(tr!(
                    "tools.elements_not_shown",
                    count = nodes.len() - MAX_ROWS
                ))
                .into_any_element()
        });
        kids!(
            v_flex()
                .id(SharedString::from(key.clone()))
                .dbg(key.clone())
                .full_min()
                .max_h(px(360.))
                .overflow_y_scroll()
                .text_secondary(false, cx),
            ..rows,
            ..beyond
        )
        .autoscroll_target()
    });
    let body = super::toggle_section(
        key,
        count,
        rows.map(|rows| rows.into_any_element()),
        on_click,
        ctx.app(),
    );
    Some(section(caption, body, ctx.app()).into_any_element())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_changed_line_reads_with_or_without_the_ref_it_had_before() {
        for line in [
            "~ @e3 button \"Copy -> Paste\" [press]",
            "~ @e2 -> @e3 button \"Copy -> Paste\" [press]",
        ] {
            let node = parse_line(line).expect("an element line");
            assert_eq!(node.mark, Some('~'));
            assert_eq!(node.reference.as_deref(), Some("@e3"));
            assert_eq!(node.name.as_deref(), Some("Copy -> Paste"));
        }
    }

    #[test]
    fn a_page_outline_shows_the_lines_that_carry_no_ref() {
        let nodes =
            page_nodes("main\n  heading \"Orders\" level=1\n  @e4 link \"All\" value=\"/orders\"");
        let named = |name: &str| Some(name.to_owned());
        assert_eq!(
            nodes,
            [
                Node {
                    role: "main".into(),
                    ..Node::default()
                },
                Node {
                    depth: 1,
                    role: "heading".into(),
                    name: named("Orders"),
                    detail: named("level=1"),
                    ..Node::default()
                },
                Node {
                    depth: 1,
                    role: "link".into(),
                    name: named("All"),
                    value: named("/orders"),
                    reference: named("@e4"),
                    ..Node::default()
                },
            ]
        );
    }
}
