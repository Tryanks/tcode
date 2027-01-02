use crate::ui_prelude::*;
use std::rc::Rc;
use std::sync::Arc;

use agent::{
    ItemContent, LaterHistory, RewindConflictKind, RewindFailure, RewindFailureReason, RewindMode,
    RewindPreview,
};

use tcode_core::notice::HostNotice;
use tcode_core::session::{EntryContent, Rewound, TimelineEntry};

use super::disclosure::notice_label;
use crate::chat::model::user_notice;
use crate::overlay::{Dialog, DialogActions};
use crate::store::RewindTarget;

crate::tr_scope!("rewind.");
const LIST_MAX_HEIGHT: f32 = 160.;
const REMOVED_MAX_HEIGHT: f32 = 320.;

pub(crate) type Handler = Rc<dyn Fn(&mut Surface, &mut ClientUi)>;
pub(crate) type SelectHandler = Rc<dyn Fn(RewindMode, &mut Surface, &mut ClientUi)>;

#[derive(Debug, Clone, PartialEq)]
pub(crate) enum PreviewState {
    Checking,
    Ready(RewindPreview),
    Refused(RewindFailure),
    Failed(String),
}

impl PreviewState {
    pub(crate) fn finds_no_files(&self) -> bool {
        match self {
            Self::Ready(preview) => preview.files.files.is_empty() && preview.conflicts.is_empty(),
            Self::Refused(failure) => failure.reason == RewindFailureReason::NothingToRestore,
            Self::Checking | Self::Failed(_) => false,
        }
    }
}

pub(crate) struct Panel {
    pub(crate) target: RewindTarget,
    pub(crate) steer: bool,
    pub(crate) choices: Vec<RewindMode>,
    pub(crate) selected: RewindMode,
    pub(crate) preview: Option<PreviewState>,
    pub(crate) no_files: bool,
    pub(crate) files_expanded: bool,
}

pub(crate) struct PanelActions {
    pub(crate) select: SelectHandler,
    pub(crate) toggle_files: Handler,
    pub(crate) confirm: Handler,
    pub(crate) cancel: Handler,
    pub(crate) closed: Handler,
}

pub(crate) fn mode_label(mode: RewindMode) -> String {
    match mode {
        RewindMode::FilesAndConversation => t!("mode.files_and_conversation"),
        RewindMode::Conversation => t!("mode.conversation"),
        RewindMode::Files => t!("mode.files"),
    }
    .into_owned()
}

pub(crate) fn blocked_reason(blocked: tcode_protocol::RewindBlocked, harness: &str) -> String {
    match blocked {
        tcode_protocol::RewindBlocked::InProgress => t!("blocked.in_progress"),
        tcode_protocol::RewindBlocked::Delivering => {
            t!("blocked.delivering", harness = harness)
        }
    }
    .into_owned()
}

use crate::counted;

fn summary(panel: &Panel) -> String {
    let target = &panel.target;
    if !panel.selected.includes_conversation() {
        return ts!("summary.files_only");
    }
    if target.rewind.later_history == LaterHistory::Branch {
        return ts!("summary.branch");
    }
    if panel.steer {
        return ts!("summary.steer");
    }
    let count = target.later_turns.max(1);
    if target.returns {
        let key = if count == 1 {
            "rewind.summary.returns_one"
        } else {
            "rewind.summary.returns"
        };
        return crate::i18n::translate_with_args(
            key,
            &["count", "harness"],
            &[count.to_string(), target.harness.clone()],
        )
        .into_owned();
    }
    match target.rewind.later_history {
        LaterHistory::HiddenUntilNextSend if target.undo_open => counted(
            "rewind.summary.hidden_final_one",
            "rewind.summary.hidden_final",
            count,
        ),
        LaterHistory::HiddenUntilNextSend => {
            counted("rewind.summary.hidden_one", "rewind.summary.hidden", count)
        }
        _ => counted(
            "rewind.summary.truncated_one",
            "rewind.summary.truncated",
            count,
        ),
    }
}

pub(crate) fn dialog(
    dialog: Dialog,
    panel: Option<Panel>,
    actions: PanelActions,
    compact: bool,
    cx: &ClientUi,
) -> Dialog {
    let destructive = panel.as_ref().is_some_and(|panel| {
        panel.selected.includes_conversation()
            && panel.target.rewind.later_history == LaterHistory::Truncated
    });
    let cancel = Button::new("rewind-cancel")
        .label(t!("cancel"))
        .touch(compact)
        .on_activate(
            clone_move!(cancel = actions.cancel => move |_, window, cx| cancel(window, cx)),
        );
    let confirm = panel.is_some().then(|| {
        Button::new("rewind-confirm")
            .label(t!("confirm"))
            .touch(compact)
            .when(destructive, |button| button.danger())
            .when(!destructive, |button| button.primary())
            .on_activate(
                clone_move!(confirm = actions.confirm => move |_, window, cx| confirm(window, cx)),
            )
    });
    let body = panel.map(|panel| panel_body(panel, &actions, compact, cx));
    let body = Rc::new(std::cell::Cell::new(body));
    let closed = actions.closed.clone();
    dialog
        .sheet()
        .title(ts!("title"))
        .content(move |content, _, _| content.children(body.take()))
        .footer(kids!(DialogActions::new(), cancel, ..confirm))
        .on_close(move |_, window, cx| closed(window, cx))
}

fn panel_body(panel: Panel, actions: &PanelActions, compact: bool, cx: &ClientUi) -> Widget {
    let harness = panel.target.harness.clone();
    let note = |text: String| block().fill_width().text_secondary(compact, cx).child(text);
    let choices = (panel.choices.len() > 1).then(|| {
        let count = panel.choices.len();
        let group = panel.choices.iter().enumerate().fold(
            vstack()
                .id("rewind-choices")
                .role(fuju::Role::RadioGroup)
                .aria_label(t!("restore")),
            |group, (index, &mode)| {
                let select = actions.select.clone();
                let checked = mode == panel.selected;
                group.child(choice_row(mode, checked, index, count, select, compact, cx))
            },
        );
        kids!(
            vstack().gap(4.0),
            crate::typography::caption(fade_text(t!("restore")), cx),
            group
        )
        .widget()
    });
    let choices = choices.or_else(|| {
        let mode = panel.selected;
        Some(
            kids!(
                hstack().gap(4.0).dbg(format!("rewind-option-{mode:?}")),
                crate::typography::caption(fade_text(t!("restore")), cx),
                crate::typography::secondary(fade_text(mode_label(mode)), compact, cx,)
            )
            .widget(),
        )
    });
    let preview = panel
        .preview
        .as_ref()
        .map(|preview| preview_block(preview, &harness, panel.files_expanded, actions, cx));
    let includes_files = panel.selected.includes_files();
    let target = &panel.target;
    let notes = [
        target.undoes_hand_over.then(|| ts!("note.hand_over")),
        (panel.no_files).then(|| ts!("preview.no_files")),
        (includes_files && !target.rewind.restores_command_edits)
            .then(|| ts!("note.command_edits", harness = harness.as_str())),
        (includes_files && target.worktree).then(|| ts!("note.worktree")),
        target.turn_running.then(|| ts!("note.running")),
        (target.queued > 0).then(|| {
            counted(
                "rewind.note.queued_one",
                "rewind.note.queued",
                target.queued,
            )
        }),
        (target.delegated_after > 0).then(|| {
            counted(
                "rewind.note.delegated_one",
                "rewind.note.delegated",
                target.delegated_after,
            )
        }),
        panel
            .selected
            .includes_conversation()
            .then(|| ts!("summary.prompt_back")),
    ];
    kids!(
        vstack().id_dbg("rewind-panel").fill_width().gap(12.0),
        block()
            .fill_width()
            .text_body(compact, cx)
            .child(summary(&panel)),
        ..choices,
        ..preview,
        vstack()
            .gap(4.0)
            .children(notes.into_iter().flatten().map(note))
    )
    .widget()
}

fn choice_row(
    mode: RewindMode,
    checked: bool,
    index: usize,
    count: usize,
    select: SelectHandler,
    compact: bool,
    cx: &ClientUi,
) -> crate::scene::Block {
    let ring = if checked {
        cx.theme().primary
    } else {
        cx.theme().border
    };
    let indicator = block()
        .size(14.)
        .fixed()
        .pill()
        .border(1.)
        .border_color(ring)
        .center()
        .child_if(checked, || block().size(6.).pill().background(ring));
    block()
        .role(fuju::Role::RadioButton)
        .id(ss!("rewind-option-{mode:?}"))
        .checked(checked)
        .set_position(index + 1, count)
        .aria_label(mode_label(mode))
        .on_activate(move |_, window, cx| select(mode, window, cx))
        .dbg(format!("rewind-option-{mode:?}"))
        .fill_width()
        .pointer()
        .round(crate::material::radius_button(cx))
        .pad_x(8.0)
        .pad_y(if compact { 8. } else { 4. })
        .hover(|row| row.background(cx.theme().muted))
        .child(kids!(
            hstack().gap(8.0).items_center().text_body(compact, cx),
            indicator,
            fade_text(mode_label(mode))
        ))
}

fn line_counts(insertions: Option<u64>, deletions: Option<u64>, cx: &ClientUi) -> Option<Widget> {
    (insertions.is_some() || deletions.is_some()).then(|| {
        kids!(
            hstack().gap(4.0).fixed().text_xs_tok(cx),
            ..insertions.map(|count| {
                block()
                    .ink(cx.theme().success_foreground)
                    .child(format!("+{count}"))
            }),
            ..deletions.map(|count| {
                block()
                    .ink(cx.theme().danger_foreground)
                    .child(format!("−{count}"))
            })
        )
        .widget()
    })
}

fn conflict_label(kind: RewindConflictKind) -> String {
    match kind {
        RewindConflictKind::ModifiedExternally => {
            t!("preview.conflict.modified_externally")
        }
        RewindConflictKind::CreatedExternally => {
            t!("preview.conflict.created_externally")
        }
        RewindConflictKind::DeletedExternally => {
            t!("preview.conflict.deleted_externally")
        }
        RewindConflictKind::Other => t!("preview.conflict.other"),
    }
    .into_owned()
}

fn path_list(rows: Vec<Widget>, id: &'static str) -> impl crate::scene::IntoWidget {
    block()
        .id(id)
        .fill_width()
        .max_height(LIST_MAX_HEIGHT)
        .overflow_y_scroll_area()
        .child(vstack().fill_width().gap(2.0).children(rows))
}

fn preview_block(
    preview: &PreviewState,
    harness: &str,
    expanded: bool,
    actions: &PanelActions,
    cx: &ClientUi,
) -> Widget {
    let muted = cx.theme().muted_foreground;
    let xs = &cx.theme().tokens.typography.xs;
    let mono = cx.theme().mono_font_family.clone();
    match preview {
        PreviewState::Checking => kids!(
            hstack()
                .gap(8.0)
                .items_center()
                .dbg("rewind-preview-checking")
                .text_token(xs)
                .ink(muted),
            crate::widgets::Spinner::new().xsmall().color(muted),
            fade_text(t!("preview.checking"))
        )
        .widget(),
        PreviewState::Refused(failure) => block()
            .text_token(xs)
            .ink(cx.theme().warning_foreground)
            .child(t!(
                "preview.unavailable",
                reason = super::dividers::rewind_reason(failure, harness)
            ))
            .widget(),
        PreviewState::Failed(error) => block()
            .text_token(xs)
            .ink(cx.theme().warning_foreground)
            .child(t!("preview.unavailable", reason = error))
            .widget(),
        PreviewState::Ready(preview) => {
            let files = &preview.files;
            let summary = (!files.files.is_empty()).then(|| {
                let toggle = Button::new("rewind-preview-files")
                    .text()
                    .xsmall()
                    .aria_expanded(expanded)
                    .label(if expanded {
                        ts!("preview.hide_files")
                    } else {
                        ts!("preview.show_files")
                    })
                    .on_activate(clone_move!(toggle = actions.toggle_files => move |_, window, cx| toggle(window, cx)));
                kids!(
                    hstack()
                        .fill_width()
                        .gap(8.0)
                        .items_center()
                        .dbg("rewind-preview-files")
                        .text_token(xs),
                    fade_text(counted(
                        "rewind.preview.files_one",
                        "rewind.preview.files",
                        files.files.len(),
                    )),
                    ..line_counts(files.insertions, files.deletions, cx)
                )
                .spacer()
                .child(toggle)
            });
            let list = (expanded && !files.files.is_empty()).then(|| {
                path_list(
                    files
                        .files
                        .iter()
                        .map(|file| {
                            kids!(
                                hstack().fill_width().gap(8.0).text_token(xs),
                                block()
                                    .min_width(0.0)
                                    .grow()
                                    .clip()
                                    .font_family(mono.clone())
                                    .ink(muted)
                                    .child(fade_text(file.path.clone())),
                                ..line_counts(file.insertions, file.deletions, cx)
                            )
                            .widget()
                        })
                        .collect(),
                    "rewind-preview-file-list",
                )
            });
            let conflicts = (!preview.conflicts.is_empty()).then(|| {
                kids!(
                    vstack()
                        .fill_width()
                        .gap(2.0)
                        .dbg("rewind-preview-conflicts"),
                    block()
                        .text_token(xs)
                        .ink(cx.theme().warning_foreground)
                        .child(fade_text(counted(
                            "rewind.preview.conflicts_one",
                            "rewind.preview.conflicts",
                            preview.conflicts.len(),
                        )),),
                    path_list(
                        preview
                            .conflicts
                            .iter()
                            .map(|conflict| {
                                kids!(
                                    hstack().fill_width().gap(8.0).text_token(xs),
                                    block()
                                        .min_width(0.0)
                                        .grow()
                                        .clip()
                                        .font_family(mono.clone())
                                        .child(fade_text(conflict.path.clone())),
                                    block()
                                        .fixed()
                                        .ink(muted)
                                        .child(fade_text(conflict_label(conflict.kind)))
                                )
                                .widget()
                            })
                            .collect(),
                        "rewind-preview-conflict-list",
                    )
                )
            });
            let skipped = (files.skipped_links > 0).then(|| {
                block().text_token(xs).ink(muted).child(counted(
                    "rewind.preview.skipped_links_one",
                    "rewind.preview.skipped_links",
                    files.skipped_links as usize,
                ))
            });
            kids!(
                vstack().fill_width().gap(4.0),
                ..summary,
                ..list,
                ..conflicts,
                ..skipped
            )
            .widget()
        }
    }
}

pub(crate) enum DividerUndo {
    Available(Handler),
    InProgress,
    OpenBranch(Handler),
    Failed(String, Option<Handler>),
}

pub(crate) fn rewound_divider(
    entry: &TimelineEntry,
    expanded: bool,
    on_toggle: Handler,
    undo: Option<DividerUndo>,
    (harness, writer): (String, String),
    motion: &crate::motion::owned::Owned,
    cx: &ClientUi,
) -> Widget {
    let EntryContent::Rewound(rewound) = &entry.content else {
        unreachable!("a rewound divider is drawn for a rewind the harness made");
    };
    let key = entry.id.clone();
    let label = super::dividers::rewound_label(rewound, &harness);
    let tint = if rewound.incomplete.is_some() {
        cx.theme().warning_foreground
    } else {
        cx.theme().muted_foreground
    };
    let removable = !rewound.removed.is_empty();
    let branch = rewound.later_history == LaterHistory::Branch;
    let rewound = Arc::new((**rewound).clone());
    let motion = motion.clone();
    crate::motion::Sampled::new(move |window, cx| {
        let label_element = if removable {
            Button::new(ss!("rewound-toggle-{key}"))
                .motion(&motion)
                .ghost_sm()
                .height(crate::scene::Length::Auto)
                .min_height(24.0)
                .min_width(0.0)
                .flex_shrink(1.)
                .aria_expanded(expanded)
                .text_xs_tok(cx)
                .icon(
                    crate::widgets::Chevron::owned_icon(
                        &motion,
                        ss!("rewound-chevron-{key}"),
                        expanded,
                        window,
                        cx,
                    )
                    .ink(tint),
                )
                .child(block().min_width(0.0).ink(tint).child(label.clone()))
                .on_activate(clone_move!(on_toggle => move |_, window, cx| on_toggle(window, cx)))
                .dbg(format!("rewound-toggle-{key}"))
                .widget()
        } else {
            block()
                .min_width(0.0)
                .text_xs_tok(cx)
                .ink(tint)
                .child(label.clone())
                .widget()
        };
        let undo_button = |on_undo: &Handler| {
            Button::new(ss!("rewound-undo-{key}"))
                .text()
                .xsmall()
                .label(if branch {
                    ts!("return_to_branch")
                } else {
                    ts!("undo")
                })
                .on_activate(clone_move!(on_undo => move |_, window, cx| on_undo(window, cx)))
                .test_id({
                    let selector = if branch {
                        format!("rewound-return-{key}")
                    } else {
                        format!("rewound-undo-{key}")
                    };
                    move || selector
                })
                .widget()
        };
        let undo = undo.as_ref().map(|undo| match undo {
            DividerUndo::Available(on_undo) => undo_button(on_undo),
            DividerUndo::Failed(failure, on_undo) => kids!(
                hstack().min_width(0.0).gap(8.0).items_center(),
                super::notices::rewind_failure(&key, failure.clone(), cx),
                ..on_undo.as_ref().map(undo_button)
            )
            .widget(),
            DividerUndo::OpenBranch(on_open) => Button::new(ss!("rewound-open-branch-{key}"))
                .text()
                .xsmall()
                .label(t!("open_branch"))
                .on_activate(clone_move!(on_open => move |_, window, cx| on_open(window, cx)))
                .dbg(format!("rewound-open-branch-{key}"))
                .widget(),
            DividerUndo::InProgress => block()
                .text_xs_tok(cx)
                .muted_fg(cx)
                .child(fade_text(t!("undoing")))
                .widget(),
        });
        let row = kids!(
            hstack()
                .id(ss!("rewound-{key}"))
                .dbg(format!("rewound-{key}"))
                .fill_width()
                .flex_wrap()
                .items_center()
                .justify_center()
                .gap(6.0),
            block()
                .fixed()
                .text_xs_tok(cx)
                .ink(tint)
                .child(Icon::new(IconName::Undo2)),
            label_element
        )
        .when_some(undo, |row, undo| {
            kids!(row, block().text_xs_tok(cx).muted_fg(cx).child("·"), undo)
        });
        let body = motion.fold_if(
            format!("rewound-fold-{key}"),
            expanded,
            window,
            cx,
            |_, cx| removed_turns(&key, &rewound, &writer, cx),
        );
        kids!(vstack().fill_width().gap(4.0), row, ..body).widget()
    })
    .widget()
}

fn removed_turns(key: &str, rewound: &Rewound, mut writer: &str, cx: &ClientUi) -> Widget {
    let muted = cx.theme().muted_foreground;
    let mut rows: Vec<Widget> = Vec::new();
    let mut work = 0usize;
    let flush = |work: &mut usize, rows: &mut Vec<Widget>| {
        if *work > 0 {
            rows.push(
                block()
                    .text_xs_tok(cx)
                    .ink(muted)
                    .child(if *work == 1 {
                        tr_s!("chat.work_log_tool_one")
                    } else {
                        tr_s!("chat.work_log_tools", count = work)
                    })
                    .widget(),
            );
            *work = 0;
        }
    };
    let said = |who: String, text: &str| {
        kids!(
            vstack().fill_width().gap(2.0),
            block().text_xs_tok(cx).ink(muted).child(who),
            if !text.is_empty() => block().fill_width().text_body(false, cx).child(text.to_owned())
        )
        .widget()
    };
    for entry in &rewound.removed {
        if let Some(notice @ HostNotice::HandOver { note, .. }) = &user_notice(&entry.content) {
            flush(&mut work, &mut rows);
            rows.push(said(
                notice_label(notice),
                note.as_deref().unwrap_or_default(),
            ));
            continue;
        }
        match &entry.content {
            EntryContent::ProviderRelay { to_provider, .. } => writer = to_provider.display_name(),
            EntryContent::Item(ItemContent::UserMessage { text, .. })
            | EntryContent::Steer { text, .. }
            | EntryContent::Feedback { text } => {
                flush(&mut work, &mut rows);
                rows.push(said(ts!("you"), text.trim()));
            }
            EntryContent::Item(ItemContent::AssistantMessage { text, .. })
            | EntryContent::Item(ItemContent::Plan { markdown: text })
            | EntryContent::Item(ItemContent::PlanModeEntered { reason: Some(text) })
                if !text.trim().is_empty() =>
            {
                flush(&mut work, &mut rows);
                rows.push(said(writer.to_owned(), text.trim()));
            }
            EntryContent::Item(
                ItemContent::CommandExecution { .. }
                | ItemContent::FileChange { .. }
                | ItemContent::ToolCall { .. }
                | ItemContent::Subagent { .. }
                | ItemContent::ImageRead { .. }
                | ItemContent::WebSearch { .. }
                | ItemContent::Other { .. },
            ) => work += 1,
            _ => {}
        }
    }
    flush(&mut work, &mut rows);
    crate::material::card(cx)
        .fill_width()
        .child(
            block()
                .id(ss!("rewound-removed-{key}"))
                .dbg(format!("rewound-removed-{key}"))
                .fill_width()
                .max_height(REMOVED_MAX_HEIGHT)
                .overflow_y_scroll_area()
                .child(vstack().fill_width().gap(12.0).opacity(0.8).children(rows)),
        )
        .widget()
}
