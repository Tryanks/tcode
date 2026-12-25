use crate::ui_prelude::*;
use std::path::PathBuf;

use crate::overlay::Notification;
use crate::remote::ClientAttachment;
use crate::store::Artifact;

pub(crate) const NATIVE_SAVE_PANEL: bool = cfg!(feature = "native-dialogs");

pub(crate) fn supported(cx: &App) -> bool {
    NATIVE_SAVE_PANEL
        || cx
            .global::<ClientAttachment>()
            .host()
            .supports_artifact_delivery()
}

pub(crate) fn save(artifact: Artifact, window: &mut Window, cx: &mut App) {
    #[cfg(feature = "native-dialogs")]
    {
        let directory = dirs::download_dir()
            .or_else(dirs::home_dir)
            .unwrap_or_default();
        let name = artifact.suggested_name.clone();
        to_disk(
            artifact,
            directory,
            move |error| tr_s!("errors.save_file", name = name, error = error),
            window,
            cx,
        );
    }
    #[cfg(not(feature = "native-dialogs"))]
    {
        let delivered = cx.global::<ClientAttachment>().host().deliver_artifact(
            &artifact.suggested_name,
            &artifact.mime,
            &artifact.bytes,
        );
        match delivered {
            Ok(()) => window.push_notification(
                Notification::success(tr!("export.downloaded", name = artifact.suggested_name)),
                cx,
            ),
            Err(error) => window.notify_error(
                tr!(
                    "errors.download_file",
                    name = artifact.suggested_name,
                    error = error
                ),
                cx,
            ),
        }
    }
}

#[cfg(feature = "native-dialogs")]
pub(crate) fn to_disk(
    artifact: Artifact,
    directory: PathBuf,
    failed: impl FnOnce(String) -> String + 'static,
    window: &mut Window,
    cx: &mut App,
) {
    let receiver = cx.prompt_for_new_path(&directory, Some(&artifact.suggested_name));
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let Ok(chosen) = receiver.await else {
            return;
        };
        let outcome = match chosen {
            Ok(Some(destination)) => {
                cx.background_executor()
                    .spawn(async move {
                        std::fs::write(&destination, &artifact.bytes)
                            .map(|()| destination)
                            .map_err(|error| error.to_string())
                    })
                    .await
            }
            Ok(None) => return,
            Err(error) => Err(error.to_string()),
        };
        let _ = handle.update(cx, |_, window, cx| match outcome {
            Ok(destination) => window.push_notification(
                Notification::success(tr!(
                    "export.saved",
                    name = destination
                        .file_name()
                        .map(|name| name.to_string_lossy().into_owned())
                        .unwrap_or_else(|| destination.display().to_string())
                )),
                cx,
            ),
            Err(error) => window.notify_error(failed(error), cx),
        });
    })
    .detach();
}

#[cfg(not(feature = "native-dialogs"))]
pub(crate) fn to_disk(
    _artifact: Artifact,
    _directory: PathBuf,
    _failed: impl FnOnce(String) -> String + 'static,
    _window: &mut Window,
    _cx: &mut App,
) {
}
