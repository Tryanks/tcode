use crate::ui_prelude::*;
use std::path::PathBuf;

use gpui::ClipboardItem;
use tcode_protocol::ThreadExportFormat;

use crate::overlay::{DialogActions, Notification};
use crate::save_file::NATIVE_SAVE_PANEL;
use crate::store::{Artifact, WorkspaceStore};

pub(crate) fn prompt_thread_export<V: 'static>(
    store: Entity<WorkspaceStore>,
    session_id: String,
    directory: PathBuf,
    format: ThreadExportFormat,
    window: &mut Window,
    cx: &mut Context<V>,
) {
    let start_directory = if store.read(cx).is_remote() {
        std::env::current_dir().unwrap_or_default()
    } else {
        directory
    };
    let request = store.update(cx, |store, cx| {
        store.render_thread_export(session_id, format, cx)
    });
    cx.spawn_in_then(
        window,
        request,
        move |_view, result, window, cx| match result {
            Ok(artifact) => open_delivery_dialog(store, artifact, start_directory, window, cx),
            Err(error) => window.notify_error(tr!("errors.export_thread", error = error), cx),
        },
    );
}

fn open_delivery_dialog(
    store: Entity<WorkspaceStore>,
    artifact: Artifact,
    directory: PathBuf,
    window: &mut Window,
    cx: &mut App,
) {
    let name = artifact.suggested_name.clone();
    let summary = tr_s!(
        "export.ready",
        name = name.clone(),
        size = format_size(artifact.bytes.len() as u64)
    );
    let can_download = store.read(cx).supports_artifact_delivery();
    window.open_dialog(cx, move |builder, _, _| {
        let summary = summary.clone();
        let copy_artifact = artifact.clone();
        let download_artifact = artifact.clone();
        let save_artifact = artifact.clone();
        let download_store = store.clone();
        let directory = directory.clone();
        builder
            .sheet()
            .title(tr_s!("export.title"))
            .content(move |content, _, cx| {
                content.child(
                    v_flex().gap_1().child(
                        div()
                            .text_body(false, cx)
                            .muted_fg(cx)
                            .child(summary.clone()),
                    ),
                )
            })
            .footer(
                DialogActions::new()
                    .cancel("export-cancel", tr!("export.cancel"))
                    .child(
                        Button::new("export-copy")
                            .label(tr!("export.copy"))
                            .on_click(move |_, window, cx| {
                                cx.write_to_clipboard(ClipboardItem::new_string(
                                    String::from_utf8_lossy(&copy_artifact.bytes).into_owned(),
                                ));
                                window.close_dialog(cx);
                                window.push_notification(
                                    Notification::success(tr!("export.copied")),
                                    cx,
                                );
                            }),
                    )
                    .when(can_download, |actions| {
                        let artifact = download_artifact.clone();
                        let store = download_store.clone();
                        actions.child(
                            Button::new("export-download")
                                .label(tr!("export.download"))
                                .on_click(move |_, window, cx| {
                                    let result = store.read(cx).deliver_artifact(
                                        &artifact.suggested_name,
                                        &artifact.mime,
                                        &artifact.bytes,
                                    );
                                    window.close_dialog(cx);
                                    match result {
                                        Ok(()) => window.push_notification(
                                            Notification::success(tr!(
                                                "export.downloaded",
                                                name = artifact.suggested_name.clone()
                                            )),
                                            cx,
                                        ),
                                        Err(error) => window.notify_error(
                                            tr!("errors.export_thread", error = error),
                                            cx,
                                        ),
                                    }
                                }),
                        )
                    })
                    .when(NATIVE_SAVE_PANEL, |actions| {
                        let artifact = save_artifact.clone();
                        let directory = directory.clone();
                        actions.child(
                            Button::new("export-save")
                                .primary()
                                .label(tr!("export.save"))
                                .on_click(move |_, window, cx| {
                                    window.close_dialog(cx);
                                    crate::save_file::to_disk(
                                        artifact.clone(),
                                        directory.clone(),
                                        |error| tr_s!("errors.export_thread", error = error),
                                        window,
                                        cx,
                                    );
                                }),
                        )
                    })
                    .into_any_element(),
            )
    });
}

pub fn format_size(bytes: u64) -> String {
    if bytes < 1024 {
        format!("{bytes} B")
    } else if bytes < 1024 * 1024 {
        format!("{:.1} KB", bytes as f64 / 1024.)
    } else if bytes < 1024 * 1024 * 1024 {
        format!("{:.1} MB", bytes as f64 / (1024. * 1024.))
    } else {
        format!("{:.1} GB", bytes as f64 / (1024. * 1024. * 1024.))
    }
}
