use crate::ui_prelude::*;
use std::path::{Path, PathBuf};
use std::rc::Rc;

use tcode_client::HostLink;
use tcode_client::host::FileSaver;
use tcode_protocol::OriginalTarget;

use crate::overlay::Notification;
use crate::remote::ClientAttachment;
use crate::store::Artifact;

const MAX_NAME_BYTES: usize = 200;

pub(crate) const NATIVE_SAVE_PANEL: bool = cfg!(feature = "native-dialogs");

pub(crate) fn supported(cx: &App) -> bool {
    NATIVE_SAVE_PANEL || delivers(cx)
}

pub(crate) fn delivers(cx: &App) -> bool {
    let host = cx.global::<ClientAttachment>().host();
    host.supports_artifact_delivery() || host.file_saver().is_some()
}

pub(crate) fn file_name(title: &str, unnamed: &str) -> String {
    let path = match url::Url::parse(title) {
        Ok(url) if url.has_host() => percent_encoding::percent_decode_str(url.path())
            .decode_utf8_lossy()
            .into_owned(),
        _ => title.to_owned(),
    };
    let name: String = path
        .trim()
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or(unnamed)
        .chars()
        .map(|c| match c {
            ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    name[..name.floor_char_boundary(MAX_NAME_BYTES)].to_owned()
}

pub(crate) fn save_text(name: &str, text: &str, window: &mut Window, cx: &mut App) {
    let artifact = Artifact {
        suggested_name: name.to_owned(),
        mime: tcode_core::attachments::mime_from_path(Path::new(name)),
        bytes: text.as_bytes().to_vec(),
    };
    save(artifact, window, cx);
}

#[cfg(feature = "native-dialogs")]
fn downloads() -> PathBuf {
    dirs::download_dir()
        .or_else(dirs::home_dir)
        .unwrap_or_default()
}

#[derive(Clone, Copy, PartialEq)]
pub(crate) enum Purpose {
    Save,
    Open,
}

struct Scratch {
    directory: Option<PathBuf>,
    file: PathBuf,
}

impl Scratch {
    fn create(root: &Path, name: &str) -> Result<Self, String> {
        let directory = root.join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir_all(&directory).map_err(|error| error.to_string())?;
        let file = directory.join(file_name(name, "file"));
        Ok(Self {
            directory: Some(directory),
            file,
        })
    }

    async fn hand_over(self, saver: &dyn FileSaver) -> Result<bool, String> {
        saver
            .save(&self.file)
            .await
            .map_err(|failure| crate::i18n::device_failure(&failure))
    }
}

impl Drop for Scratch {
    fn drop(&mut self) {
        if let Some(directory) = &self.directory {
            let _ = std::fs::remove_dir_all(directory);
        }
    }
}

fn hand_over(artifact: Artifact, saver: Rc<dyn FileSaver>, window: &mut Window, cx: &mut App) {
    let handle = window.window_handle();
    cx.spawn(async move |cx| {
        let Artifact {
            suggested_name: name,
            bytes,
            ..
        } = artifact;
        let saved = async {
            let scratch = Scratch::create(&saver.scratch(), &name)?;
            let file = scratch.file.clone();
            cx.background_executor()
                .spawn(async move { std::fs::write(file, bytes) })
                .await
                .map_err(|error| error.to_string())?;
            scratch.hand_over(&*saver).await
        }
        .await;
        let _ = handle.update(cx, |_, window, cx| match saved {
            Ok(true) => window
                .push_notification(Notification::success(tr!("export.saved", name = name)), cx),
            Ok(false) => {}
            Err(error) => {
                window.notify_error(tr!("errors.save_file", name = name, error = error), cx)
            }
        });
    })
    .detach();
}

pub(crate) fn save(artifact: Artifact, window: &mut Window, cx: &mut App) {
    if let Some(saver) = cx.global::<ClientAttachment>().host().file_saver() {
        return hand_over(artifact, saver, window, cx);
    }
    #[cfg(feature = "native-dialogs")]
    {
        let name = artifact.suggested_name.clone();
        to_disk(
            artifact,
            downloads(),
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

#[cfg(not(target_family = "wasm"))]
struct Unfinished(Option<PathBuf>);

#[cfg(not(target_family = "wasm"))]
impl Unfinished {
    fn create(destination: PathBuf) -> std::io::Result<(Self, std::fs::File)> {
        let file = std::fs::File::create(&destination)?;
        Ok((Self(Some(destination)), file))
    }
}

#[cfg(not(target_family = "wasm"))]
impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(feature = "native-dialogs")]
async fn choose(name: &str, cx: &mut gpui::AsyncApp) -> Result<Option<PathBuf>, String> {
    let chosen = cx
        .update(|cx| cx.prompt_for_new_path(&downloads(), Some(name)))
        .await;
    match chosen {
        Ok(chosen) => chosen.map_err(|error| error.to_string()),
        Err(_) => Ok(None),
    }
}

#[cfg(not(any(feature = "native-dialogs", target_family = "wasm")))]
async fn choose(_: &str, _: &mut gpui::AsyncApp) -> Result<Option<PathBuf>, String> {
    Err(crate::i18n::device_failure(
        &tcode_client::host::DeviceFailure::Unsupported,
    ))
}

#[cfg(not(target_family = "wasm"))]
pub(crate) async fn receive(
    link: HostLink,
    target: OriginalTarget,
    name: &str,
    purpose: Purpose,
    started: impl FnOnce(u64, &mut gpui::AsyncApp),
    cx: &mut gpui::AsyncApp,
) -> Result<Option<String>, String> {
    use std::io::Write as _;
    let length = match link.read_original(target.clone()).metadata().await {
        Ok(metadata) => metadata.len,
        Err(error) if error.code == tcode_client::original::DECLINED => return Ok(None),
        Err(error) => return Err(error.message),
    };
    let saver = cx.update(|cx| cx.global::<ClientAttachment>().host().file_saver());
    let scratch = match &saver {
        Some(saver) => Some(Scratch::create(&saver.scratch(), name)?),
        None if purpose == Purpose::Open => Some(Scratch::create(&std::env::temp_dir(), name)?),
        None => None,
    };
    let destination = match &scratch {
        Some(scratch) => scratch.file.clone(),
        None => match choose(name, cx).await? {
            Some(destination) => destination,
            None => return Ok(None),
        },
    };
    let saved = file_name(&destination.to_string_lossy(), name);
    started(length, cx);
    let mut transfer = link.read_original(target).agreed();
    cx.background_executor()
        .spawn(async move {
            let (mut unfinished, mut file) =
                Unfinished::create(destination).map_err(|error| error.to_string())?;
            while let Some(block) = transfer.read().await.map_err(|error| error.message)? {
                file.write_all(&block).map_err(|error| error.to_string())?;
            }
            unfinished.0 = None;
            Ok::<_, String>(())
        })
        .await?;
    let kept = match (scratch, saver) {
        (Some(scratch), Some(saver)) => scratch.hand_over(&*saver).await?,
        (Some(mut scratch), None) => {
            scratch.directory = None;
            cx.update(|cx| cx.open_with_system(&scratch.file));
            false
        }
        (None, _) => true,
    };
    Ok(kept.then_some(saved))
}

#[cfg(target_family = "wasm")]
pub(crate) async fn receive(
    link: HostLink,
    target: OriginalTarget,
    name: &str,
    _: Purpose,
    started: impl FnOnce(u64, &mut gpui::AsyncApp),
    cx: &mut gpui::AsyncApp,
) -> Result<Option<String>, String> {
    let mut transfer = link.read_original(target);
    let metadata = match transfer.metadata().await {
        Ok(metadata) => metadata,
        Err(error) if error.code == tcode_client::original::DECLINED => return Ok(None),
        Err(error) => return Err(error.message),
    };
    let mime = metadata.mime.clone();
    started(metadata.len, cx);
    let bytes = transfer
        .read_to_end()
        .await
        .map_err(|error| error.message)?;
    cx.update(|cx| {
        cx.global::<ClientAttachment>().host().deliver_artifact(
            name,
            mime.as_deref().unwrap_or("application/octet-stream"),
            &bytes,
        )
    })?;
    Ok(Some(name.to_owned()))
}
