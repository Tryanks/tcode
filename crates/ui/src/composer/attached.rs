use super::components::{
    files::PendingFile,
    images::{ImageUpload, PendingImage},
};
use crate::attachments::TransferLink;
use crate::session::WeakModel;
use crate::store::WorkspaceStore;
use crate::ui_prelude::*;
use std::collections::VecDeque;
use std::path::PathBuf;
use tcode_core::attachments::{is_image_attachment, mime_from_path};

pub(crate) struct Attached {
    pub(super) store: WeakModel<WorkspaceStore>,
    pub(super) session_id: Option<String>,
    pub(super) images: Vec<PendingImage>,
    pub(super) files: Vec<PendingFile>,
    pub(super) image_loads: usize,
    pub(super) uploads: VecDeque<ImageUpload>,
    pub(super) uploading: bool,
    pub(super) next_image_order: u64,
    pub(super) next_file_id: u64,
}

impl Attached {
    pub(crate) fn new(store: WeakModel<WorkspaceStore>, session_id: Option<String>) -> Self {
        Self {
            store,
            session_id,
            images: Vec::new(),
            files: Vec::new(),
            image_loads: 0,
            uploads: VecDeque::new(),
            uploading: false,
            next_image_order: 0,
            next_file_id: 0,
        }
    }

    pub(super) fn is_empty(&self) -> bool {
        self.images.is_empty() && self.files.is_empty()
    }

    pub(super) fn unsettled(&self) -> bool {
        self.image_loads > 0 || self.files_unsettled()
    }

    pub(super) fn dir(&self, cx: &ClientUi) -> Option<PathBuf> {
        let store = self.store.upgrade()?;
        let status = store
            .read(cx)
            .session_status_for(Some(self.session_id.as_deref()?), cx)?;
        Some(status.attachments_dir.clone())
    }

    pub(super) fn link(&self, cx: &ClientUi) -> TransferLink {
        self.store.upgrade().map_or(TransferLink::Unknown, |store| {
            store.read(cx).attachment_link()
        })
    }

    pub(super) fn carried(&self) -> (Vec<PathBuf>, Vec<String>) {
        let mut whole: Vec<_> = self.images.iter().map(|image| image.path.clone()).collect();
        let mut paths = Vec::new();
        for file in &self.files {
            let Some(path) = &file.path else {
                continue;
            };
            if file.whole {
                whole.push(path.clone());
            } else {
                paths.push(path.to_string_lossy().into_owned());
            }
        }
        (whole, paths)
    }

    pub(super) fn take_file_paths(&mut self, cx: &mut ModelCx<Self>) -> Vec<String> {
        cx.changed();
        self.files
            .drain(..)
            .filter_map(|file| file.path)
            .map(|path| path.to_string_lossy().into_owned())
            .collect()
    }

    pub(super) fn clear(&mut self, cx: &mut ModelCx<Self>) {
        self.images.clear();
        self.files.clear();
        cx.changed();
    }

    pub(super) fn restore(
        &mut self,
        paths: impl IntoIterator<Item = String>,
        cx: &mut ModelCx<Self>,
    ) {
        for path in paths {
            let path = PathBuf::from(path);
            if is_image_attachment(&mime_from_path(&path)) {
                self.restore_image(path);
            } else {
                self.restore_file(path);
            }
        }
        cx.changed();
    }

    fn restore_image(&mut self, path: PathBuf) {
        let name = path
            .file_name()
            .map(|name| name.to_string_lossy().into_owned())
            .unwrap_or_default();
        let order = self.next_image_order();
        self.insert_pending_image(PendingImage {
            path,
            name,
            sizes: None,
            order,
        });
    }
}
