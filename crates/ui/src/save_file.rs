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

pub(crate) fn native_panel(cx: &ClientUi) -> bool {
    cfg!(any(feature = "native-dialogs", test)) && !cx.is_browser()
}

pub(crate) fn supported(cx: &ClientUi) -> bool {
    native_panel(cx) || delivers(cx)
}

pub(crate) fn delivers(cx: &ClientUi) -> bool {
    let host = cx.global::<ClientAttachment>().host();
    cx.is_browser() || host.file_saver().is_some()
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

pub(crate) fn save_text(name: &str, text: &str, window: &mut Surface, cx: &mut ClientUi) {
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

#[cfg(all(test, not(feature = "native-dialogs")))]
fn downloads() -> PathBuf {
    std::env::temp_dir()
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

fn hand_over(
    artifact: Artifact,
    saver: Rc<dyn FileSaver>,
    _window: &mut Surface,
    cx: &mut ClientUi,
) {
    cx.spawn(async move |cx| {
        let Artifact {
            suggested_name: name,
            bytes,
            ..
        } = artifact;
        let saved = async {
            let scratch = Scratch::create(&saver.scratch(), &name)?;
            let file = scratch.file.clone();
            crate::session::blocking(move || std::fs::write(file, bytes))
                .await
                .map_err(|error| error.to_string())?;
            scratch.hand_over(&*saver).await
        }
        .await;
        let _ = cx.with_surface(|window, cx| match saved {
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

pub(crate) fn save(artifact: Artifact, window: &mut Surface, cx: &mut ClientUi) {
    if let Some(saver) = cx.global::<ClientAttachment>().host().file_saver() {
        return hand_over(artifact, saver, window, cx);
    }
    #[cfg(any(feature = "native-dialogs", test))]
    if native_panel(cx) {
        let name = artifact.suggested_name.clone();
        return to_disk(
            artifact,
            downloads(),
            move |error| tr_s!("errors.save_file", name = name, error = error),
            window,
            cx,
        );
    }
    #[cfg(feature = "browser")]
    if let Some(browser) = cx.try_global::<fuju::remote::Browser>().cloned() {
        cx.spawn(async move |cx| {
            let name = artifact.suggested_name;
            let saved: std::io::Result<()> = async {
                let mut download = browser.download(&name).await?;
                download.write_all(&artifact.bytes).await?;
                download.finish().await
            }
            .await;
            let _ = cx.with_surface(|window, cx| match saved {
                Ok(()) => window.push_notification(
                    Notification::success(tr!("export.downloaded", name = name)),
                    cx,
                ),
                Err(error) => window.notify_error(
                    tr!(
                        "errors.download_file",
                        name = name,
                        error = error.to_string()
                    ),
                    cx,
                ),
            });
        })
        .detach();
        return;
    }
    window.notify_error(
        crate::i18n::device_failure(&tcode_client::host::DeviceFailure::Unsupported),
        cx,
    );
}

#[cfg(any(feature = "native-dialogs", test))]
pub(crate) fn to_disk(
    artifact: Artifact,
    directory: PathBuf,
    failed: impl FnOnce(String) -> String + 'static,
    _window: &mut Surface,
    cx: &mut ClientUi,
) {
    let receiver = cx.pick(crate::session::files::Picker::Save {
        directory,
        name: artifact.suggested_name,
    });
    cx.spawn(async move |cx| {
        let Some(destination) = receiver.recv().await.ok().and_then(|mut files| files.pop()) else {
            return;
        };
        let outcome = crate::session::blocking(move || {
            std::fs::write(&destination, &artifact.bytes)
                .map(|()| destination)
                .map_err(|error| error.to_string())
        })
        .await;
        let _ = cx.with_surface(|window, cx| match outcome {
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

#[cfg(not(any(feature = "native-dialogs", test)))]
pub(crate) fn to_disk(
    _artifact: Artifact,
    _directory: PathBuf,
    _failed: impl FnOnce(String) -> String + 'static,
    _window: &mut Surface,
    _cx: &mut ClientUi,
) {
}

struct Unfinished(Option<PathBuf>);

impl Unfinished {
    fn create(destination: PathBuf) -> std::io::Result<(Self, std::fs::File)> {
        let file = std::fs::File::create(&destination)?;
        Ok((Self(Some(destination)), file))
    }
}

impl Drop for Unfinished {
    fn drop(&mut self) {
        if let Some(path) = self.0.take() {
            let _ = std::fs::remove_file(path);
        }
    }
}

#[cfg(any(feature = "native-dialogs", test))]
async fn choose(name: &str, cx: &mut crate::session::AsyncUi) -> Result<Option<PathBuf>, String> {
    let answer = cx.update(|cx| {
        cx.pick(crate::session::files::Picker::Save {
            directory: downloads(),
            name: name.to_owned(),
        })
    });
    Ok(answer.recv().await.ok().and_then(|mut paths| paths.pop()))
}

#[cfg(not(any(feature = "native-dialogs", test)))]
async fn choose(_: &str, _: &mut crate::session::AsyncUi) -> Result<Option<PathBuf>, String> {
    Err(crate::i18n::device_failure(
        &tcode_client::host::DeviceFailure::Unsupported,
    ))
}

pub(crate) async fn receive(
    link: HostLink,
    target: OriginalTarget,
    name: &str,
    purpose: Purpose,
    started: impl FnOnce(u64, &mut crate::session::AsyncUi),
    cx: &mut crate::session::AsyncUi,
) -> Result<Option<String>, String> {
    use std::io::Write as _;
    let length = match link.read_original(target.clone()).metadata().await {
        Ok(metadata) => metadata.len,
        Err(error) if error.code == tcode_client::original::DECLINED => return Ok(None),
        Err(error) => return Err(error.message),
    };
    #[cfg(feature = "browser")]
    if let Some(browser) = cx.update(|cx| cx.try_global::<fuju::remote::Browser>().cloned()) {
        let mut download = browser
            .download(name)
            .await
            .map_err(|error| error.to_string())?;
        started(length, cx);
        let mut transfer = link.read_original(target).agreed();
        while let Some(block) = transfer.read().await.map_err(|error| error.message)? {
            download
                .write_all(&block)
                .await
                .map_err(|error| error.to_string())?;
        }
        download.finish().await.map_err(|error| error.to_string())?;
        return Ok(Some(name.to_owned()));
    }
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
    let writing = async move {
        let (mut unfinished, mut file) =
            Unfinished::create(destination).map_err(|error| error.to_string())?;
        while let Some(block) = transfer.read().await.map_err(|error| error.message)? {
            file.write_all(&block).map_err(|error| error.to_string())?;
        }
        unfinished.0 = None;
        Ok::<_, String>(())
    };
    cx.update(|cx| cx.worker(writing)).await?;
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
