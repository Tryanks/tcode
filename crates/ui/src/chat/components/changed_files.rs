use crate::ui_prelude::*;
use std::path::Path;

use crate::material::event_card;
use crate::scene::Activation;
use crate::widgets::menu::ContextMenuExt as _;
use agent::{ChangeCompleteness, FileChange};
use fuju::Role;

use super::super::model::{ChangeTotals, live_edit_counts};

pub(crate) type ClickHandler = Box<dyn Fn(&Activation, &mut Surface, &mut ClientUi) + 'static>;

pub(crate) struct ChangedFilesHandlers {
    pub(crate) view_diff: ClickHandler,
    pub(crate) toggle_more: ClickHandler,
    pub(crate) open_files: Vec<ClickHandler>,
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn changed_files(
    index: usize,
    cwd: &Path,
    changes: &[FileChange],
    completeness: ChangeCompleteness,
    show_all: bool,
    handlers: ChangedFilesHandlers,
    motion: &crate::motion::owned::Owned,
    cx: &ClientUi,
) -> Widget {
    let ChangedFilesHandlers {
        view_diff,
        toggle_more,
        open_files,
    } = handlers;

    let totals = ChangeTotals::of(changes);
    let theme = cx.theme();
    let mut title = tr_s!("chat.changed_files", count = changes.len());
    if completeness == ChangeCompleteness::Partial {
        title = format!("{title} {}", tr!("chat.changed_files_partial"));
    }
    let counts = kids!(
        hstack()
            .fixed()
            .items_center()
            .gap(4.0)
            .single_line()
            .text_token(&theme.tokens.typography.xs)
            .font_family(theme.mono_font_family.clone()),
        block()
            .ink(theme.success_foreground)
            .child(format!("+{}", totals.added)),
        block()
            .ink(theme.danger_foreground)
            .child(format!("\u{2212}{}", totals.deleted)),
        ..totals.uncounted_label().map(|label| {
            block()
                .ink(theme.muted_foreground)
                .child(format!("· {label}"))
        })
    );

    let header = kids!(
        event_card::header(true, cx),
        event_card::icon_tile(IconName::Files, cx),
        event_card::header_text(title, None, cx),
        counts,
        quiet_control(
            ("view-diff", index),
            tr!("chat.view_diff").into(),
            view_diff,
            cx,
        )
        .motion(motion)
        .dbg(format!("view-diff-{index}"))
        .tooltip(tr!("chat.view_diff_tooltip"))
    );

    let content = event_card::event_card(cx)
        .dbg(format!("changed-files-card-{index}"))
        .child(header);

    let visible = if show_all {
        changes.len()
    } else {
        changes.len().min(3)
    };
    let mut chips: Vec<(SmolStr, Chip)> = changes
        .iter()
        .take(visible)
        .map(|change| {
            let display = crate::workspace_walk::relativize_to_workspace(&change.path, cwd);
            let name = Path::new(&display)
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| display.clone());
            let counts = live_edit_counts(change.diff.as_deref());
            (
                ss!("file-{}", change.path),
                Chip::File {
                    name,
                    display,
                    path: change.path.clone(),
                    counts,
                },
            )
        })
        .collect();
    if changes.len() > 3 {
        chips.push((
            SmolStr::from("more"),
            Chip::More(
                if show_all {
                    tr!("chat.show_fewer_files")
                } else {
                    tr!("chat.more_files", count = changes.len() - 3)
                }
                .into_owned()
                .into(),
            ),
        ));
    }
    let mut handlers: std::collections::HashMap<SmolStr, ClickHandler> = chips
        .iter()
        .map(|(key, _)| key.clone())
        .zip(open_files)
        .collect();
    handlers.insert(SmolStr::from("more"), toggle_more);
    let count = chips.len() as u64;
    let cwd = cwd.to_path_buf();
    let motion = motion.clone();
    let body = crate::motion::Sampled::new(move |window, cx| {
        let glide = motion.glide_state("changed-files-glide");
        let row = crate::motion::keyed::keyed_owned(
            &motion,
            "changed-files",
            crate::motion::keyed::Fold::Across(0.),
            chips,
            window,
            cx,
            |key, chip, _, cx| {
                let on_click = handlers
                    .remove(key)
                    .unwrap_or_else(|| Box::new(|_, _, _| {}));
                chip_element(index, &cwd, key, chip, on_click, &motion, cx)
            },
        )
        .render(hstack().fill_width().gap(6.0).flex_wrap());
        crate::motion::SizeGlide::new(&glide, row)
            .on_change(count)
            .widget()
    });
    content.child(event_card::section(cx).child(body)).widget()
}

const RAIL_SHOWN: usize = 3;

#[allow(clippy::too_many_arguments)]
pub(crate) fn changed_file_rows(
    index: usize,
    cwd: &Path,
    changes: &[FileChange],
    show_all: bool,
    open_files: Vec<ClickHandler>,
    toggle_more: ClickHandler,
    motion: &crate::motion::owned::Owned,
    cx: &ClientUi,
) -> Widget {
    let visible = if show_all {
        changes.len()
    } else {
        changes.len().min(RAIL_SHOWN)
    };
    let rows: Vec<(SmolStr, RailRow)> = changes
        .iter()
        .take(visible)
        .zip(open_files)
        .map(|(change, open)| {
            let display = crate::workspace_walk::relativize_to_workspace(&change.path, cwd);
            let path = Path::new(&display);
            let name = path
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_else(|| display.clone());
            let folder = path
                .parent()
                .map(|parent| parent.to_string_lossy().into_owned())
                .filter(|parent| !parent.is_empty());
            let counts = live_edit_counts(change.diff.as_deref());
            (
                ss!("file-{}", change.path),
                RailRow {
                    name,
                    folder,
                    display,
                    path: change.path.clone(),
                    counts,
                    open: std::rc::Rc::new(open),
                },
            )
        })
        .collect();
    let more = (changes.len() > RAIL_SHOWN).then(|| {
        let label: SmolStr = if show_all {
            tr!("chat.show_fewer_files")
        } else {
            tr!("chat.more_files", count = changes.len() - RAIL_SHOWN)
        }
        .into_owned()
        .into();
        quiet_control(("changed-files-more", index), label, toggle_more, cx)
            .motion(motion)
            .mono(cx)
    });
    let cwd = cwd.to_path_buf();
    let motion = motion.clone();
    let rows = crate::motion::Sampled::new(move |window, cx| {
        crate::motion::keyed::keyed_owned(
            &motion,
            format!("changed-file-rows-{index}"),
            crate::motion::keyed::Fold::Down,
            rows,
            window,
            cx,
            |key, row, _, cx| rail_row(index, &cwd, key, row, cx),
        )
        .render(vstack().full_min())
    });
    kids!(vstack().full_min(), rows, ..more).widget()
}

#[derive(Clone)]
struct RailRow {
    name: String,
    folder: Option<String>,
    display: String,
    path: String,
    counts: Option<(u32, u32)>,
    open: std::rc::Rc<ClickHandler>,
}

fn rail_row(
    index: usize,
    cwd: &Path,
    key: &SmolStr,
    row: &RailRow,
    cx: &ClientUi,
) -> impl crate::scene::IntoWidget + use<> {
    let theme = cx.theme();
    let radius = crate::material::radius_card(cx);
    let open = row.open.clone();
    let selector = key.clone();
    kids!(
        crate::material::accessible_clickable(
            hstack(),
            ss!("changed-file-row-{index}-{key}"),
            Role::Button,
            format!("{}: {}", tr!("chat.view_diff"), row.display),
            cx,
        )
        .dbg(format!("changed-file-row-{selector}"))
        .on_press(
            crate::scene::PointerButton::Primary,
            crate::chat::header::stop_press
        )
        .full_min()
        .pad_x(4.0)
        .pad_y(4.0)
        .gap(8.0)
        .items_center()
        .round(radius)
        .pointer()
        .text_meta_mono(false, cx),
        crate::material::row_hover(radius, cx),
        kids!(
            hstack().grow_min().gap(6.0).clip(),
            block()
                .clip_min()
                .ink(theme.foreground)
                .child(fade_text(row.name.clone())),
            ..row.folder.clone().map(crate::widgets::fade_flex)
        ),
        ..row.counts.map(|(added, deleted)| {
            kids!(
                hstack().fixed().gap(4.0).single_line(),
                block()
                    .ink(theme.success_foreground)
                    .child(format!("+{added}")),
                block()
                    .ink(theme.danger_foreground)
                    .child(format!("-{deleted}"))
            )
        })
    )
    .on_activate(move |event, window, cx| open(event, window, cx))
    .context_menu({
        let path = row.path.clone();
        let cwd = cwd.to_path_buf();
        move |menu, _, _| {
            menu.menu(
                tr_s!("chat.view_diff"),
                super::super::OpenFileDiff {
                    turn: index,
                    path: path.clone(),
                },
            )
            .separator()
            .path_items(&path, Some(&cwd))
        }
    })
    .touch(crate::window_seam::is_mobile(cx))
}

#[derive(Clone)]
enum Chip {
    File {
        name: String,
        display: String,
        path: String,
        counts: Option<(u32, u32)>,
    },
    More(SmolStr),
}

fn chip_element(
    index: usize,
    cwd: &Path,
    key: &SmolStr,
    chip: &Chip,
    on_click: ClickHandler,
    motion: &crate::motion::owned::Owned,
    cx: &ClientUi,
) -> Widget {
    match chip {
        Chip::File {
            name,
            display,
            path,
            counts,
        } => kids!(
            Button::new(ss!("changed-file-chip-{index}-{key}"))
                .motion(motion)
                .test_id(clone_move!(key => move || format!("changed-file-chip-{key}")))
                .ghost()
                .outline()
                .chip()
                .aria_label(format!("{}: {display}", tr!("chat.view_diff")))
                .mono(cx)
                .text_xs_tok(cx),
            fade_text(name.clone()),
            ..counts.map(|(added, _)| {
                block()
                    .ink(cx.theme().success_foreground)
                    .child(format!("+{added}"))
            }),
            ..counts.map(|(_, deleted)| {
                block()
                    .ink(cx.theme().danger_foreground)
                    .child(format!("-{deleted}"))
            })
        )
        .on_activate(on_click)
        .context_menu({
            let path = path.clone();
            let cwd = cwd.to_path_buf();
            move |menu, _, _| {
                menu.menu(
                    tr_s!("chat.view_diff"),
                    super::super::OpenFileDiff {
                        turn: index,
                        path: path.clone(),
                    },
                )
                .separator()
                .path_items(&path, Some(&cwd))
            }
        })
        .touch(crate::window_seam::is_mobile(cx))
        .widget(),
        Chip::More(label) => {
            quiet_control(("changed-files-more", index), label.clone(), on_click, cx)
                .motion(motion)
                .mono(cx)
                .widget()
        }
    }
}

pub(crate) fn quiet_control(
    id: impl Into<ViewKey>,
    label: SmolStr,
    on_click: ClickHandler,
    cx: &ClientUi,
) -> Button {
    Button::new(id)
        .ghost_sm()
        .aria_label(label.clone())
        .text_xs_tok(cx)
        .on_activate(on_click)
        .child(block().muted_fg(cx).child(fade_text(label)))
}
