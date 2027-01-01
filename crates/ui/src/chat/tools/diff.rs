use crate::ui_prelude::*;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::Arc;

use crate::scene::RichText;
use crate::scene::RunStyle;
use crate::scene::{RowList, Scroller};
use agent::{FileChangeKind, ItemContent, ItemStatus};
use fuju::Color;
use tcode_core::session::{EntryContent, TimelineEntry};

use super::copy;
use super::window::{Argument, Chip, Header, Verb};
use crate::chat::model::{LiveEditRow, live_edit_rows};
use crate::diff::model::{DiffColors, FileDiffInput, RenderedRow, build_file, display_columns};
use crate::diff::parse::{RowKind, parse_hunk_header};
use crate::theme::HighlightTheme;

#[derive(Clone, Debug, PartialEq)]
pub(in crate::chat) struct EditedFile {
    pub(in crate::chat) row: LiveEditRow,
    pub(in crate::chat) numbered: bool,
}

pub(in crate::chat) struct Edit<'a> {
    pub(in crate::chat) files: Vec<EditedFile>,
    pub(in crate::chat) status: ItemStatus,
    pub(in crate::chat) output: Option<&'a str>,
    pub(in crate::chat) by_command: bool,
}

pub(in crate::chat) fn edit<'a>(entry: &'a TimelineEntry, cwd: &Path) -> Option<Edit<'a>> {
    let EntryContent::Item(ItemContent::FileChange {
        changes,
        status,
        output,
        command,
    }) = &entry.content
    else {
        return None;
    };
    Some(Edit {
        files: live_edit_rows(changes, cwd)
            .into_iter()
            .map(|row| EditedFile {
                numbered: row
                    .diff
                    .as_deref()
                    .is_some_and(|diff| diff.lines().any(|line| parse_hunk_header(line).is_some())),
                row,
            })
            .collect(),
        status: *status,
        output: output.as_deref().filter(|output| !output.trim().is_empty()),
        by_command: command.is_some(),
    })
}

pub(in crate::chat) fn files_header(edit: &Edit) -> Header {
    let (added, deleted) = edit
        .files
        .iter()
        .filter_map(|file| file.row.counts)
        .fold((0, 0), |(added, deleted), (more, fewer)| {
            (added + more, deleted + fewer)
        });
    Header::new(IconName::Files, Verb("change"))
        .argument(Argument::plain(super::counted(
            "diff.files_changed",
            edit.files.len(),
        )))
        .chip((added != 0 || deleted != 0).then_some(Chip::Lines { added, deleted }))
}

pub(in crate::chat) fn edit_output(
    entry: &TimelineEntry,
    output: &str,
    status: ItemStatus,
    ctx: &mut super::ToolCtx<'_, '_>,
) -> Widget {
    if status == ItemStatus::Failed {
        super::text_section(entry, output, true, super::Bound::OUTPUT, None, ctx)
    } else {
        super::raw_section(entry, output, ctx)
    }
}

pub(in crate::chat) fn file_header(file: &EditedFile, status: ItemStatus) -> Header {
    let (icon, verb) = match file.row.kind {
        FileChangeKind::Create => (IconName::FileText, Verb("create")),
        FileChangeKind::Modify => (IconName::Pencil, Verb("edit")),
        FileChangeKind::Delete => (IconName::Trash, Verb("delete")),
        FileChangeKind::Rename => (IconName::Replace, Verb("rename")),
        FileChangeKind::Changed => (IconName::File, Verb("change")),
    };
    let applied = !matches!(status, ItemStatus::Failed | ItemStatus::Declined);
    Header::new(icon, verb)
        .undone_when_failed()
        .argument(Argument::mono(file.row.path.clone()))
        .chip(
            file.row
                .counts
                .filter(|_| applied)
                .map(|(added, deleted)| Chip::Lines { added, deleted }),
        )
}

pub(in crate::chat) fn file_copy_items(file: &EditedFile) -> Vec<(String, String)> {
    let mut items = Vec::new();
    copy(&mut items, "chat.copy_path", &file.row.path);
    copy(
        &mut items,
        "tools.copy_diff",
        file.row.diff.as_deref().unwrap_or_default(),
    );
    items
}

pub(in crate::chat) struct InlineDiffCache {
    diffs: HashMap<String, InlineDiff>,
}

struct InlineDiff {
    path: String,
    numbered: bool,
    kind: FileChangeKind,
    patch: Option<String>,
    theme: InlineDiffTheme,
    rows: Rc<[RenderedRow]>,
    widest: usize,
    gutter_width: f32,
    scroll: RowList,
    horizontal: Scroller,
    rendered: bool,
}

struct InlineDiffTheme {
    highlight: Arc<HighlightTheme>,
    added_word_bg: Color,
    removed_word_bg: Color,
}

impl InlineDiffTheme {
    fn from_theme(cx: &ClientUi) -> Self {
        Self {
            highlight: cx.theme().highlight_theme.clone(),
            added_word_bg: cx.theme().success_border,
            removed_word_bg: cx.theme().danger_border,
        }
    }

    fn matches(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.highlight, &other.highlight)
            && self.added_word_bg == other.added_word_bg
            && self.removed_word_bg == other.removed_word_bg
    }
}

impl InlineDiffCache {
    pub(in crate::chat) fn new() -> Self {
        Self {
            diffs: HashMap::new(),
        }
    }

    pub(in crate::chat) fn clear(&mut self) {
        self.diffs.clear();
    }

    pub(in crate::chat) fn sweep(&mut self) {
        self.diffs
            .retain(|_, diff| std::mem::take(&mut diff.rendered));
    }

    pub(in crate::chat) fn render(
        &mut self,
        key: &str,
        file: &EditedFile,
        cx: &ClientUi,
    ) -> Widget {
        let row = &file.row;
        let theme = InlineDiffTheme::from_theme(cx);
        let current = self.diffs.get(key).is_some_and(|diff| {
            diff.path == row.path
                && diff.numbered == file.numbered
                && diff.kind == row.kind
                && diff.patch == row.diff
                && diff.theme.matches(&theme)
        });
        if !current {
            let rendered = build_file(
                &FileDiffInput {
                    path: &row.path,
                    kind: row.kind,
                    old_text: None,
                    new_text: None,
                    patch: row.diff.as_deref(),
                    ignore_whitespace: false,
                    show_invisibles: false,
                },
                row.path.clone(),
                crate::highlight::language_name_for_path(&row.path),
                &theme.highlight,
                &DiffColors {
                    added_word_bg: theme.added_word_bg,
                    removed_word_bg: theme.removed_word_bg,
                },
                &RunStyle::default(),
            );
            let widest = rendered
                .all_rows
                .iter()
                .enumerate()
                .max_by_key(|(_, row)| display_columns(&row.text))
                .map_or(0, |(index, _)| index);
            let gutter_width = gutter_width(&rendered.all_rows);
            let count = rendered.all_rows.len();
            let (scroll, horizontal) = self.diffs.remove(key).map_or_else(
                || (RowList::new(count, 80.), Scroller::new()),
                |diff| (diff.scroll, diff.horizontal),
            );
            if scroll.len() != count {
                let shared = scroll.len().min(count);
                scroll.splice(shared..scroll.len(), count - shared);
            }
            self.diffs.insert(
                key.to_string(),
                InlineDiff {
                    path: row.path.clone(),
                    numbered: file.numbered,
                    kind: row.kind,
                    patch: row.diff.clone(),
                    theme,
                    rows: rendered.all_rows.into(),
                    widest,
                    gutter_width,
                    scroll,
                    horizontal,
                    rendered: false,
                },
            );
        }
        let diff = self.diffs.get_mut(key).expect("built above");
        diff.rendered = true;
        render_inline_diff(key, diff, cx)
    }
}

fn gutter_width(rows: &[RenderedRow]) -> f32 {
    let max_line = rows
        .iter()
        .flat_map(|row| [row.old, row.new])
        .flatten()
        .max()
        .unwrap_or(0);
    let digits = max_line.max(1).ilog10() + 1;
    (digits.max(3) * 8 + 12) as f32
}

fn render_inline_diff(key: &str, diff: &InlineDiff, cx: &ClientUi) -> Widget {
    let id = ViewKey::from(ss!("file-edit-diff-{key}"));
    let rows = diff.rows.clone();
    let numbered = diff.numbered;
    let gutter_width = diff.gutter_width;
    let width = rows.get(diff.widest).map(|row| row.text.clone());
    let scroll = diff.scroll.clone();
    let horizontal = diff.horizontal.clone();
    let scale = &cx.theme().tokens.typography.xs;
    let line_height = scale.line_height;
    scroll.estimate(line_height);
    let font = fuju::Font {
        family: cx.theme().mono_font_family.as_str().into(),
        size: scale.size,
        fallbacks: crate::i18n::cjk_font_fallbacks(),
        ..Default::default()
    };
    Widget::build(move |window, _| {
        let width = width
            .as_ref()
            .map_or(0., |text| window.fonts.measure(text.as_str(), &font).width)
            + 18.
            + if numbered { gutter_width * 2. } else { 0. };
        let height = (rows.len() as f32 * line_height).min(240.);
        let lines = crate::scene::list(scroll.clone(), move |index, _, cx| {
            render_inline_diff_row(index, &rows[index], numbered, gutter_width, cx).widget()
        })
        .min_width(width)
        .height(height);
        use crate::widgets::scrollbar::Scrollbar;
        block()
            .id(id.clone())
            .dbg("file-edit-diff")
            .full_min()
            .height(height)
            .child(
                block()
                    .fill()
                    .overflow_x_scroll()
                    .track_scroll(&horizontal)
                    .child(lines),
            )
            .child(Scrollbar::vertical(&scroll).id((id.clone(), "vertical")))
            .child(Scrollbar::horizontal(&horizontal).id((id, "horizontal")))
            .widget()
    })
}

fn render_inline_diff_row(
    index: usize,
    row: &RenderedRow,
    numbered: bool,
    gutter_width: f32,
    cx: &ClientUi,
) -> impl crate::scene::IntoWidget + use<> {
    let (background, accent) = match row.kind {
        RowKind::Added => (Some(cx.theme().success_subtle), Some(cx.theme().success)),
        RowKind::Removed => (Some(cx.theme().danger_subtle), Some(cx.theme().danger)),
        RowKind::Context => (None, None),
    };
    let gutter = |line: Option<u32>| {
        block()
            .fixed()
            .width(gutter_width)
            .pad_x(4.0)
            .text_right()
            .single_line()
            .text_secondary(false, cx)
            .child(line.map(|line| line.to_string()).unwrap_or_default())
    };

    crate::scene::hstack()
        .dbg(format!("file-edit-diff-line-{index}"))
        .min_width(crate::scene::fraction(1.))
        .mono(cx)
        .text_xs_tok(cx)
        .items_start()
        .border_left(2.)
        .border_color(accent.unwrap_or(fuju::Color::TRANSPARENT))
        .when_some(background, |line, background| line.background(background))
        .when(numbered, |line| {
            kids!(
                line,
                gutter(row.old).dbg(format!("file-edit-diff-gutter-{index}")),
                gutter(row.new)
            )
        })
        .child(
            block()
                .grow()
                .pad_x(8.0)
                .single_line()
                .fg(cx)
                .child(RichText::new(row.text.clone()).with_highlights(row.runs.iter().cloned())),
        )
}
