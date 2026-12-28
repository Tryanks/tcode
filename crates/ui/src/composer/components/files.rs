use super::super::*;
use super::images::confirm_large_transfer;
use crate::attachments::{TransferLink, TransferVerdict, transfer_verdict};
use crate::thread_export::format_size;
use crate::widgets::menu::ContextMenuExt as _;
use gpui::WeakEntity;
use std::io::{Read as _, Seek as _};
use std::path::Path;
use std::sync::Arc;
use tcode_client::host::PickedEntry;
use tcode_core::attachments::{
    MAX_BYTES, MAX_UPLOAD_BYTES, UPLOAD_CHUNK_BYTES, is_image_attachment,
};

#[derive(Clone, Copy)]
pub(super) enum Picker {
    Library,
    Files,
}

#[derive(Clone)]
enum FileSource {
    Open(Arc<std::fs::File>),
    Path(PathBuf),
    Bytes(Arc<Vec<u8>>),
}

enum ChunkReader {
    File(std::fs::File),
    Bytes { bytes: Arc<Vec<u8>>, at: usize },
}

impl ChunkReader {
    fn open(source: &FileSource) -> std::io::Result<Self> {
        Ok(match source {
            FileSource::Open(file) => {
                let mut reader = file.try_clone()?;
                reader.rewind()?;
                Self::File(reader)
            }
            FileSource::Path(path) => Self::File(std::fs::File::open(path)?),
            FileSource::Bytes(bytes) => Self::Bytes {
                bytes: bytes.clone(),
                at: 0,
            },
        })
    }

    fn next_chunk(&mut self) -> std::io::Result<Vec<u8>> {
        match self {
            Self::File(file) => {
                let mut chunk = Vec::with_capacity(UPLOAD_CHUNK_BYTES);
                file.take(UPLOAD_CHUNK_BYTES as u64)
                    .read_to_end(&mut chunk)?;
                Ok(chunk)
            }
            Self::Bytes { bytes, at } => {
                let end = (*at + UPLOAD_CHUNK_BYTES).min(bytes.len());
                let chunk = bytes[*at..end].to_vec();
                *at = end;
                Ok(chunk)
            }
        }
    }
}

enum FileState {
    Existing,
    Uploading {
        sent: u64,
        size: u64,
    },
    Failed {
        error: String,
        source: FileSource,
        size: u64,
    },
    Uploaded,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum UploadStatus {
    Uploading,
    Uploaded,
    Failed,
    Removed,
}

pub(in super::super) struct PendingFile {
    id: u64,
    name: String,
    directory: bool,
    pub(in super::super) whole: bool,
    pub(in super::super) path: Option<PathBuf>,
    state: FileState,
    transfer: Option<Task<()>>,
}

impl PendingFile {
    fn into_upload_path(self) -> Option<PathBuf> {
        match self.state {
            FileState::Existing => None,
            _ => self.path,
        }
    }

    pub(in super::super) fn key(&self) -> gpui::SharedString {
        format!("file-{}", self.id).into()
    }
}

pub(super) fn file_name_of(path: &Path) -> String {
    path.file_name().map_or_else(
        || path.to_string_lossy().into_owned(),
        |name| name.to_string_lossy().into_owned(),
    )
}

async fn upload(
    attached: WeakEntity<Attached>,
    store: Entity<WorkspaceStore>,
    (session_id, id, name): (String, u64, String),
    source: FileSource,
    size: u64,
    cx: &mut gpui::AsyncApp,
) -> std::io::Result<()> {
    let path = store
        .update(cx, |store, cx| {
            store.begin_upload(session_id.clone(), name, size, cx)
        })
        .await?;
    attached
        .update(cx, |attached, _| {
            attached.set_file_path(id, path.clone());
        })
        .ok();
    let executor = cx.background_executor().clone();
    let mut reader = executor
        .spawn(async move { ChunkReader::open(&source) })
        .await?;
    let mut sent = 0;
    loop {
        let (returned, chunk) = executor
            .spawn(async move {
                let chunk = reader.next_chunk();
                (reader, chunk)
            })
            .await;
        reader = returned;
        let chunk = chunk?;
        if chunk.is_empty() {
            return Ok(());
        }
        let length = chunk.len() as u64;
        store
            .update(cx, |store, cx| {
                store.write_upload(session_id.clone(), path.clone(), sent, chunk, cx)
            })
            .await?;
        sent += length;
        attached
            .update(cx, |attached, cx| attached.set_upload_sent(id, sent, cx))
            .ok();
    }
}

impl Attached {
    pub(in super::super) fn add_file_paths(
        &mut self,
        paths: Vec<PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        cx.spawn_in(window, async move |this, cx| {
            let probed = cx
                .background_executor()
                .spawn(async move {
                    paths
                        .into_iter()
                        .map(|path| {
                            let metadata = std::fs::metadata(&path);
                            (path, metadata)
                        })
                        .collect::<Vec<_>>()
                })
                .await;
            let _ = this.update_in(cx, |attached, window, cx| {
                for (path, metadata) in probed {
                    let name = file_name_of(&path);
                    match metadata {
                        Ok(metadata) => attached.admit_file(path, name, metadata, window, cx),
                        Err(error) => window.notify_error(
                            tr!("attach.read_failed", name = name, error = error),
                            cx,
                        ),
                    }
                }
            });
        })
        .detach();
    }

    fn admit_file(
        &mut self,
        path: PathBuf,
        name: String,
        metadata: std::fs::Metadata,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let local = self.link(cx) == TransferLink::Local;
        if local {
            if !self
                .files
                .iter()
                .any(|file| file.path.as_ref() == Some(&path))
            {
                let whole = !metadata.is_dir() && metadata.len() <= MAX_BYTES;
                self.push_file(
                    name,
                    metadata.is_dir(),
                    whole,
                    Some(path),
                    FileState::Existing,
                );
                cx.notify();
            }
        } else if metadata.is_dir() {
            window.notify_error(tr!("attach.directory_remote", name = name), cx);
        } else {
            self.admit_upload(name, FileSource::Path(path), metadata.len(), window, cx);
        }
    }

    fn admit_upload(
        &mut self,
        name: String,
        source: FileSource,
        size: u64,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if size > MAX_UPLOAD_BYTES {
            window.notify_error(
                tr!(
                    "attach.file_too_large",
                    name = name,
                    limit = format_size(MAX_UPLOAD_BYTES)
                ),
                cx,
            );
            return;
        }
        let link = self.link(cx);
        let limit = crate::device::DevicePreferences::remote_attachment_limit_bytes(cx);
        match transfer_verdict(link, size, limit) {
            TransferVerdict::Send => {
                self.start_new_upload(name, source, size, cx);
            }
            TransferVerdict::Reject => window.notify_error(
                crate::attachments::transfer_rejected_message(link, &name, size, limit),
                cx,
            ),
            TransferVerdict::Confirm => {
                confirm_large_transfer(
                    cx.entity(),
                    name.clone(),
                    size,
                    window,
                    cx,
                    move |attached, _, cx| {
                        attached.start_new_upload(name, source, size, cx);
                    },
                    |_, _| {},
                );
            }
        }
    }

    fn push_file(
        &mut self,
        name: String,
        directory: bool,
        whole: bool,
        path: Option<PathBuf>,
        state: FileState,
    ) -> u64 {
        self.next_file_id += 1;
        let id = self.next_file_id;
        self.files.push(PendingFile {
            id,
            name,
            directory,
            whole,
            path,
            state,
            transfer: None,
        });
        id
    }

    fn start_new_upload(
        &mut self,
        name: String,
        source: FileSource,
        size: u64,
        cx: &mut Context<Self>,
    ) -> u64 {
        let id = self.push_file(
            name,
            false,
            size <= MAX_BYTES,
            None,
            FileState::Uploading { sent: 0, size },
        );
        self.run_upload(id, source, size, cx);
        cx.notify();
        id
    }

    pub(super) fn attach_recording(&mut self, wav: Vec<u8>, cx: &mut Context<Self>) -> u64 {
        let name = format!(
            "voice-{}.wav",
            crate::time::now_local(cx).format("%Y%m%d-%H%M%S")
        );
        let size = wav.len() as u64;
        self.start_new_upload(name, FileSource::Bytes(Arc::new(wav)), size, cx)
    }

    pub(super) fn upload_status(&self, id: u64) -> UploadStatus {
        match self.files.iter().find(|file| file.id == id) {
            None => UploadStatus::Removed,
            Some(file) => match file.state {
                FileState::Uploading { .. } => UploadStatus::Uploading,
                FileState::Failed { .. } => UploadStatus::Failed,
                FileState::Existing | FileState::Uploaded => UploadStatus::Uploaded,
            },
        }
    }

    fn run_upload(&mut self, id: u64, source: FileSource, size: u64, cx: &mut Context<Self>) {
        let Some(store) = self.store.upgrade() else {
            return;
        };
        let Some(file) = self.files.iter_mut().find(|file| file.id == id) else {
            return;
        };
        let session_id = self.session_id.clone().unwrap_or_default();
        let name = file.name.clone();
        file.transfer = Some(cx.spawn(async move |this, cx| {
            let result = upload(
                this.clone(),
                store,
                (session_id, id, name),
                source.clone(),
                size,
                cx,
            )
            .await;
            let _ = this.update(cx, |attached, cx| {
                let state = match result {
                    Ok(()) => FileState::Uploaded,
                    Err(error) => FileState::Failed {
                        error: error.to_string(),
                        source,
                        size,
                    },
                };
                attached.finish_upload(id, state, cx);
            });
        }));
    }

    fn set_file_path(&mut self, id: u64, path: PathBuf) {
        if let Some(file) = self.files.iter_mut().find(|file| file.id == id) {
            file.path = Some(path);
        }
    }

    fn set_upload_sent(&mut self, id: u64, sent: u64, cx: &mut Context<Self>) {
        if let Some(file) = self.files.iter_mut().find(|file| file.id == id)
            && let FileState::Uploading { sent: progress, .. } = &mut file.state
        {
            *progress = sent;
            cx.notify();
        }
    }

    fn finish_upload(&mut self, id: u64, state: FileState, cx: &mut Context<Self>) {
        if let Some(file) = self.files.iter_mut().find(|file| file.id == id) {
            file.transfer = None;
            file.state = state;
            cx.notify();
        }
    }

    fn retry_upload(&mut self, index: usize, cx: &mut Context<Self>) {
        let Some(file) = self.files.get_mut(index) else {
            return;
        };
        let FileState::Failed { source, size, .. } = &file.state else {
            return;
        };
        let (source, size) = (source.clone(), *size);
        let id = file.id;
        let reserved = file.path.take();
        file.state = FileState::Uploading { sent: 0, size };
        if let Some(path) = reserved {
            self.discard_host_copy(path, cx);
        }
        self.run_upload(id, source, size, cx);
        cx.notify();
    }

    fn discard_host_copy(&self, path: PathBuf, cx: &mut Context<Self>) {
        let session_id = self.session_id.clone().unwrap_or_default();
        if let Some(store) = self.store.upgrade() {
            store
                .update(cx, |store, cx| store.discard_upload(session_id, path, cx))
                .detach();
        }
    }

    pub(in super::super) fn remove_file(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.files.len() {
            let file = self.files.remove(index);
            if let Some(path) = file.into_upload_path() {
                self.discard_host_copy(path, cx);
            }
            cx.notify();
        }
    }

    pub(in super::super) fn files_unsettled(&self) -> bool {
        self.files.iter().any(|file| {
            matches!(
                file.state,
                FileState::Uploading { .. } | FileState::Failed { .. }
            )
        })
    }

    pub(in super::super) fn restore_file(&mut self, path: PathBuf) {
        if self
            .files
            .iter()
            .any(|file| file.path.as_ref() == Some(&path))
        {
            return;
        }
        let name = file_name_of(&path);
        self.push_file(name, false, true, Some(path), FileState::Existing);
    }

    fn add_picked_file(
        &mut self,
        file: tcode_client::host::PickedFile,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mime = if is_image_attachment(&file.mime) {
            file.mime
        } else {
            mime_from_path(Path::new(&file.name))
        };
        if is_image_attachment(&mime) {
            self.add_image_bytes(file.name, mime, file.bytes, window, cx);
        } else {
            let size = file.bytes.len() as u64;
            self.admit_upload(
                file.name,
                FileSource::Bytes(Arc::new(file.bytes)),
                size,
                window,
                cx,
            );
        }
    }

    fn add_picked_entries(
        &mut self,
        entries: Vec<PickedEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        for entry in entries {
            match entry {
                PickedEntry::OpenFile { name, file, size } => {
                    self.admit_upload(name, FileSource::Open(Arc::new(file)), size, window, cx);
                }
                PickedEntry::Bytes(file) => {
                    self.add_picked_file(file, window, cx);
                }
                PickedEntry::Directory { name } => {
                    window.notify_error(tr!("attach.directory_remote", name = name), cx);
                }
                PickedEntry::TooLarge { name } => {
                    window.notify_error(
                        tr!(
                            "attach.file_too_large",
                            name = name,
                            limit = format_size(MAX_UPLOAD_BYTES)
                        ),
                        cx,
                    );
                }
                PickedEntry::Unreadable { name, error } => {
                    window.notify_error(
                        tr!(
                            "attach.read_failed",
                            name = name,
                            error = crate::i18n::device_failure(&error)
                        ),
                        cx,
                    );
                }
            }
        }
    }
}

impl Composer {
    pub(crate) fn add_dropped_entries(
        &mut self,
        entries: Vec<PickedEntry>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if !self.interactive(cx) {
            return;
        }
        self.attached.update(cx, |attached, cx| {
            attached.add_picked_entries(entries, window, cx)
        });
        self.focus(window, cx);
    }

    pub(super) fn pick_attachments(
        &mut self,
        picker: Picker,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let attached = self.attached.clone();
        let host = cx.global::<crate::remote::ClientAttachment>().host();
        cx.spawn_in(window, async move |this, cx| {
            let picked = match picker {
                Picker::Library => host.pick_media().await,
                Picker::Files => host.pick_files().await,
            };
            let _ = this.update_in(cx, |composer, window, cx| {
                if composer.attached == attached && !composer.interactive(cx) {
                    return;
                }
                match picked {
                    Ok(entries) => attached.update(cx, |attached, cx| {
                        attached.add_picked_entries(entries, window, cx)
                    }),
                    Err(error) => {
                        let error = crate::i18n::device_failure(&error);
                        let message = match picker {
                            Picker::Library => tr!("attach.pick_failed", error = error),
                            Picker::Files => tr!("attach.files_failed", error = error),
                        };
                        window.notify_error(message, cx);
                    }
                }
            });
        })
        .detach();
    }

    #[cfg(feature = "native-dialogs")]
    pub(in super::super) fn pick_paths(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let picked = cx.prompt_for_paths(gpui::PathPromptOptions {
            files: true,
            directories: false,
            multiple: true,
            prompt: None,
        });
        let attached = self.attached.clone();
        cx.spawn_in(window, async move |this, cx| {
            let paths = match picked.await {
                Ok(Ok(Some(paths))) => paths,
                Ok(Ok(None)) | Err(_) => return,
                Ok(Err(error)) => {
                    let _ = this.update_in(cx, |_, window, cx| {
                        window.notify_error(tr!("attach.files_failed", error = error), cx);
                    });
                    return;
                }
            };
            let _ = this.update_in(cx, |composer, window, cx| {
                attached.update(cx, |attached, cx| attached.add_paths(paths, window, cx));
                composer.focus(window, cx);
            });
        })
        .detach();
    }

    pub(in super::super) fn render_file_chip(
        &self,
        key: &gpui::SharedString,
        index: usize,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let Some(file) = self.attached.read(cx).files.get(index) else {
            return crate::empty();
        };
        let id = |part: &'static str| {
            gpui::ElementId::NamedChild(std::sync::Arc::new(part.into()), key.clone())
        };
        let path = file
            .path
            .as_ref()
            .map(|path| path.to_string_lossy().into_owned());
        let folder = file
            .path
            .as_ref()
            .and_then(|path| path.parent())
            .map(|parent| parent.to_string_lossy().into_owned());
        let (status, tooltip) = match &file.state {
            FileState::Existing | FileState::Uploaded => {
                (None, path.clone().unwrap_or_else(|| file.name.clone()))
            }
            FileState::Uploading { sent, size } => {
                let percent = sent.saturating_mul(100).checked_div(*size).unwrap_or(0);
                (
                    Some(format!("{percent}%")),
                    tr_s!("attach.uploading", name = file.name),
                )
            }
            FileState::Failed { error, .. } => (
                Some(tr_s!("attach.upload_failed")),
                tr_s!(
                    "attach.upload_failed_detail",
                    name = file.name,
                    error = error
                ),
            ),
        };
        let failed = matches!(file.state, FileState::Failed { .. });
        let open = match file.state {
            FileState::Existing | FileState::Uploaded => file.path.clone(),
            FileState::Uploading { .. } | FileState::Failed { .. } => None,
        };
        let image_host = self.workspace_store.read(cx).image_host();
        let muted = cx.theme().muted_foreground;
        let mut chip = Button::new(id("file"))
            .secondary()
            .small()
            .chip()
            .dbg(format!("attached-file-{index}"))
            .aria_label(file.name.clone())
            .max_w(px(420.))
            .overflow_hidden()
            .tooltip(tooltip)
            .icon(if file.directory {
                IconName::Folder
            } else {
                IconName::File
            })
            .loading(matches!(file.state, FileState::Uploading { .. }))
            .child(
                div()
                    .flex_none()
                    .max_w(px(220.))
                    .overflow_hidden()
                    .text_meta_mono(self.compact, cx)
                    .child(fade_text(file.name.clone())),
            );
        if let Some(folder) = folder {
            chip = chip.child(
                div()
                    .clip_min()
                    .text_meta_mono(self.compact, cx)
                    .text_color(muted)
                    .child(fade_text(folder)),
            );
        }
        if let Some(status) = status {
            chip = chip.child(
                div()
                    .flex_none()
                    .text_meta_mono(self.compact, cx)
                    .when(failed, |status| {
                        status.text_color(cx.theme().danger_foreground)
                    })
                    .child(fade_text(status)),
            );
        }
        if failed {
            chip = chip.child(
                Button::new(id("file-retry"))
                    .ghost_xs()
                    .dbg(format!("attached-file-retry-{index}"))
                    .icon(IconName::Redo)
                    .aria_label(tr!("attach.retry"))
                    .on_click({
                        let attached = self.attached.clone();
                        move |_, _, cx| {
                            cx.stop_propagation();
                            attached.update(cx, |attached, cx| attached.retry_upload(index, cx));
                        }
                    }),
            );
        }
        let remove = tr_s!("attach.remove_file");
        chip.child(
            Button::new(id("file-x"))
                .ghost_xs()
                .dbg(format!("attached-file-remove-{index}"))
                .icon(IconName::Close)
                .aria_label(remove.clone())
                .on_click({
                    let attached = self.attached.clone();
                    move |_, _, cx| {
                        cx.stop_propagation();
                        attached.update(cx, |attached, cx| attached.remove_file(index, cx));
                    }
                }),
        )
        .when_some(open, |chip, open| {
            chip.on_click(move |_, window, cx| {
                crate::host_file::open_attachment(image_host, &open, window, cx);
            })
        })
        .context_menu(move |menu, _, _| {
            menu.when_some(path.as_deref(), |menu, path| {
                menu.path_items(path, None).separator()
            })
            .menu(remove.clone(), ComposerMenu::FileRemove(index))
        })
        .touch(crate::window_seam::is_mobile(cx))
        .into_any_element()
    }
}
