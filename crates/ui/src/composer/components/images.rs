use super::super::*;
use crate::attachments::{TransferLink, TransferVerdict, transfer_verdict};
use crate::motion::STEP;
use crate::thread_export::format_size;
use crate::widgets::menu::ContextMenuExt as _;
use gpui::StyledImage as _;
use image::GenericImageView as _;
use std::cell::RefCell;
use std::sync::Arc;
use tcode_core::attachments::{MAX_BYTES, MAX_EDGE_PX};

#[derive(Clone)]
pub(in super::super) struct PendingImage {
    pub(in super::super) path: PathBuf,
    pub(in super::super) name: String,
    pub(in super::super) sizes: Option<SentSize>,
    pub(in super::super) order: u64,
}

#[derive(Clone)]
pub(in super::super) struct SentSize {
    fitted: Arc<Fitted>,
    original: bool,
}

impl SentSize {
    fn image(&self) -> &WireImage {
        match &self.fitted.shrunk {
            Some((image, _)) if !self.original => image,
            _ => &self.fitted.original,
        }
    }

    fn switched(&self) -> Self {
        Self {
            fitted: self.fitted.clone(),
            original: !self.original,
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(in super::super) struct Scaled {
    from: (u32, u32),
    to: (u32, u32),
}

#[derive(Debug, PartialEq, Eq)]
struct WireImage {
    mime: String,
    bytes: Vec<u8>,
}

#[derive(Debug, PartialEq, Eq)]
struct Fitted {
    original: WireImage,
    shrunk: Option<(WireImage, Scaled)>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in super::super) enum Sizing {
    ByLink,
    AsSent,
}

#[derive(Clone)]
enum StripItem {
    Image(usize, PendingImage),
    File(usize),
    Loading,
}

pub(in super::super) enum PendingImageSource {
    Bytes(Vec<u8>),
    Path(PathBuf),
}

pub(in super::super) enum AddImageError {
    Read {
        name: String,
        error: std::io::Error,
    },
    Decode {
        name: String,
        error: image::ImageError,
    },
    Persist(std::io::Error),
}

pub(in super::super) struct ImageUpload {
    dir: PathBuf,
    name: String,
    size: SentSize,
    order: u64,
    replaces: Option<PathBuf>,
}

fn image_extension(mime: &str, name: &str) -> String {
    let from_mime = match mime {
        "image/png" => "png",
        "image/jpeg" => "jpg",
        "image/webp" => "webp",
        "image/gif" => "gif",
        _ => "",
    };
    if !from_mime.is_empty() {
        return from_mime.to_string();
    }
    std::path::Path::new(name)
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.to_ascii_lowercase())
        .unwrap_or_else(|| "png".to_string())
}

fn pixels((width, height): (u32, u32)) -> String {
    format!("{width}×{height}")
}

fn no_session() -> AddImageError {
    AddImageError::Persist(std::io::Error::new(
        std::io::ErrorKind::NotFound,
        "no active session",
    ))
}

fn is_wire_ready_image(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp"
    )
}

fn encoded_as(mime: &str, image: &image::DynamicImage) -> image::ImageResult<WireImage> {
    let mut out = std::io::Cursor::new(Vec::new());
    let mime = if mime == "image/jpeg" {
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
        image.to_rgb8().write_with_encoder(encoder)?;
        "image/jpeg"
    } else {
        image.write_to(&mut out, image::ImageFormat::Png)?;
        "image/png"
    };
    Ok(WireImage {
        mime: mime.to_string(),
        bytes: out.into_inner(),
    })
}

fn fit_for_upload(mime: &str, bytes: Vec<u8>, shrinks: bool) -> image::ImageResult<Fitted> {
    let as_given = |bytes| WireImage {
        mime: mime.to_string(),
        bytes,
    };
    if mime == "image/gif" {
        return Ok(Fitted {
            original: as_given(bytes),
            shrunk: None,
        });
    }
    let decoded = image::load_from_memory(&bytes)?;
    let original = if is_wire_ready_image(mime) {
        as_given(bytes)
    } else {
        encoded_as(mime, &decoded)?
    };
    let from = decoded.dimensions();
    let oversized = from.0.max(from.1) > MAX_EDGE_PX;
    let shrunk = if oversized && (shrinks || original.bytes.len() as u64 > MAX_BYTES) {
        let image = decoded.resize(
            MAX_EDGE_PX,
            MAX_EDGE_PX,
            image::imageops::FilterType::Triangle,
        );
        let to = image.dimensions();
        Some((encoded_as(mime, &image)?, Scaled { from, to }))
    } else {
        None
    };
    Ok(Fitted { original, shrunk })
}

pub(super) fn confirm_large_transfer(
    attached: Entity<Attached>,
    name: String,
    size: u64,
    window: &mut Window,
    cx: &mut Context<Attached>,
    proceed: impl FnOnce(&mut Attached, &mut Window, &mut Context<Attached>) + 'static,
    release: impl FnOnce(&mut Attached, &mut Context<Attached>) + 'static,
) {
    let outcome = Rc::new(RefCell::new(Some((proceed, release))));
    window.open_alert_dialog(cx, move |alert, _, _| {
        let confirmed = attached.clone();
        let outcome_ok = outcome.clone();
        let release = {
            let attached = attached.clone();
            let outcome = outcome.clone();
            move |cx: &mut App| {
                if let Some((_, release)) = outcome.borrow_mut().take() {
                    attached.update(cx, |attached, cx| release(attached, cx));
                }
            }
        };
        let on_cancel = release.clone();
        alert
            .title(tr!("attach.tunnel_title"))
            .description(tr!(
                "attach.tunnel_body",
                name = name,
                size = format_size(size)
            ))
            .button_props(
                DialogButtons::default()
                    .ok_text(tr!("attach.tunnel_confirm"))
                    .cancel_text(tr!("mobile.cancel"))
                    .show_cancel(true),
            )
            .on_ok(move |_, window, cx| {
                if let Some((proceed, _)) = outcome_ok.borrow_mut().take() {
                    confirmed.update(cx, |attached, cx| proceed(attached, window, cx));
                }
                true
            })
            .on_cancel(move |_, _, cx| {
                on_cancel(cx);
                true
            })
            .on_close(move |_, _, cx| release(cx))
    });
}

impl Attached {
    pub(in super::super) fn add_image(
        &mut self,
        name: String,
        mime: String,
        source: PendingImageSource,
        sizing: Sizing,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        if let Err(err) = validate_attachment(&name, &mime, 0) {
            window.notify_error(attach_error_message(&err), cx);
            return false;
        }
        let attachments_dir = self.dir(cx);
        let shrinks = sizing == Sizing::ByLink
            && !matches!(self.link(cx), TransferLink::Local | TransferLink::Lan);
        self.image_loads += 1;
        let order = self.next_image_order();
        cx.notify();
        let result_name = name.clone();
        cx.spawn_in(window, async move |this, cx| {
            let prepared = cx
                .background_executor()
                .spawn(async move {
                    let bytes = match source {
                        PendingImageSource::Bytes(bytes) => bytes,
                        PendingImageSource::Path(path) => {
                            std::fs::read(path).map_err(|error| AddImageError::Read {
                                name: name.clone(),
                                error,
                            })?
                        }
                    };
                    let fitted = fit_for_upload(&mime, bytes, shrinks).map_err(|error| {
                        AddImageError::Decode {
                            name: name.clone(),
                            error,
                        }
                    })?;
                    let dir = attachments_dir.ok_or_else(no_session)?;
                    Ok::<_, AddImageError>((dir, fitted))
                })
                .await;
            let _ = this.update_in(cx, |attached, window, cx| {
                let (dir, fitted) = match prepared {
                    Ok(prepared) => prepared,
                    Err(error) => {
                        attached.image_load_ended(cx);
                        attached.notify_add_image_error(error, window, cx);
                        return;
                    }
                };
                let upload = ImageUpload {
                    dir,
                    name: result_name,
                    size: SentSize {
                        fitted: Arc::new(fitted),
                        original: false,
                    },
                    order,
                    replaces: None,
                };
                attached.admit_image(upload, window, cx);
            });
        })
        .detach();
        true
    }

    fn offer_size_switch(&self, index: usize, window: &mut Window, cx: &mut Context<Self>) {
        let Some(image) = self.images.get(index) else {
            return;
        };
        let Some(size) = &image.sizes else {
            self.open_image_preview(index, window, cx);
            return;
        };
        let Some((_, scaled)) = &size.fitted.shrunk else {
            return;
        };
        let switched = size.switched();
        let bytes = format_size(switched.image().bytes.len() as u64);
        let (from, to) = (pixels(scaled.from), pixels(scaled.to));
        let name = image.name.clone();
        let (title, body, confirm) = if switched.original {
            (
                tr!("attach.original_title"),
                tr!(
                    "attach.original_body",
                    name = name,
                    from = from,
                    to = to,
                    size = bytes
                ),
                tr!("attach.original_confirm"),
            )
        } else {
            (
                tr!("attach.scaled_title"),
                tr!(
                    "attach.scaled_body",
                    name = name,
                    from = from,
                    to = to,
                    size = bytes
                ),
                tr!("attach.scaled_confirm"),
            )
        };
        let attached = cx.entity();
        let order = image.order;
        window.confirm_dialog(
            cx,
            ConfirmSpec::new(title, body, confirm, move |window, cx| {
                attached.update(cx, |attached, cx| {
                    attached.switch_image_size(order, switched.clone(), window, cx);
                });
                true
            }),
        );
    }

    fn switch_image_size(
        &mut self,
        order: u64,
        size: SentSize,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(image) = self.images.iter().find(|image| image.order == order) else {
            return;
        };
        let Some(dir) = self.dir(cx) else {
            self.notify_add_image_error(no_session(), window, cx);
            return;
        };
        let upload = ImageUpload {
            dir,
            name: image.name.clone(),
            size,
            order,
            replaces: Some(image.path.clone()),
        };
        if let Some(refusal) = self.image_refusal(&upload, cx) {
            window.notify_error(refusal, cx);
            return;
        }
        self.image_loads += 1;
        cx.notify();
        self.persist_image(upload, window, cx);
    }

    fn image_load_ended(&mut self, cx: &mut Context<Self>) {
        self.image_loads = self.image_loads.saturating_sub(1);
        cx.notify();
    }

    fn image_verdict(&self, size: u64, cx: &App) -> TransferVerdict {
        transfer_verdict(
            self.link(cx),
            size,
            crate::device::DevicePreferences::remote_attachment_limit_bytes(cx),
        )
    }

    fn image_refusal(&self, upload: &ImageUpload, cx: &App) -> Option<gpui::SharedString> {
        let name = &upload.name;
        let image = upload.size.image();
        let size = image.bytes.len() as u64;
        if let Err(error) = validate_attachment(name, &image.mime, size) {
            return Some(attach_error_message(&error).into());
        }
        let link = self.link(cx);
        let limit = crate::device::DevicePreferences::remote_attachment_limit_bytes(cx);
        (transfer_verdict(link, size, limit) == TransferVerdict::Reject)
            .then(|| crate::attachments::transfer_rejected_message(link, name, size, limit).into())
    }

    fn admit_image(&mut self, upload: ImageUpload, window: &mut Window, cx: &mut Context<Self>) {
        if let Some(refusal) = self.image_refusal(&upload, cx) {
            self.image_load_ended(cx);
            window.notify_error(refusal, cx);
            return;
        }
        let size = upload.size.image().bytes.len() as u64;
        if self.image_verdict(size, cx) == TransferVerdict::Confirm {
            confirm_large_transfer(
                cx.entity(),
                upload.name.clone(),
                size,
                window,
                cx,
                move |attached, window, cx| attached.persist_image(upload, window, cx),
                |attached, cx| attached.image_load_ended(cx),
            );
        } else {
            self.persist_image(upload, window, cx);
        }
    }

    pub(in super::super) fn next_image_order(&mut self) -> u64 {
        let order = self.next_image_order;
        self.next_image_order += 1;
        order
    }

    pub(in super::super) fn insert_pending_image(&mut self, image: PendingImage) {
        let at = self
            .images
            .partition_point(|pending| pending.order < image.order);
        self.images.insert(at, image);
    }

    fn notify_add_image_error(
        &self,
        error: AddImageError,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let message = match error {
            AddImageError::Read { name, error } => {
                tr_s!("attach.read_failed", name = name, error = error)
            }
            AddImageError::Decode { name, error } => {
                tr_s!("attach.decode_failed", name = name, error = error)
            }
            AddImageError::Persist(err) => {
                tr_s!("errors.persist_event", error = err)
            }
        };
        window.notify_error(message, cx);
    }

    fn persist_image(&mut self, upload: ImageUpload, window: &mut Window, cx: &mut Context<Self>) {
        self.uploads.push_back(upload);
        if !self.uploading {
            self.persist_next_image(window, cx);
        }
    }

    fn persist_next_image(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let Some(upload) = self.uploads.pop_front() else {
            return;
        };
        let Some(store) = self.store.upgrade() else {
            return;
        };
        self.uploading = true;
        let image = upload.size.image();
        let (bytes, ext) = (
            image.bytes.clone(),
            image_extension(&image.mime, &upload.name),
        );
        let (dir, name) = (upload.dir.clone(), Some(upload.name.clone()));
        let task = store.update(cx, |store, cx| {
            store.save_attachment_to_dir(dir, bytes, ext, name, cx)
        });
        cx.spawn_in_then(window, task, move |attached, result, window, cx| {
            attached.uploading = false;
            attached.image_load_ended(cx);
            match result {
                Ok(path) => attached.place_image(path, upload, cx),
                Err(err) => {
                    attached.notify_add_image_error(AddImageError::Persist(err), window, cx)
                }
            }
            attached.persist_next_image(window, cx);
        });
    }

    fn place_image(&mut self, path: PathBuf, upload: ImageUpload, cx: &mut Context<Self>) {
        let ImageUpload {
            name,
            size,
            order,
            replaces,
            ..
        } = upload;
        let sizes = size.fitted.shrunk.is_some().then_some(size);
        let Some(replaced) = replaces else {
            self.insert_pending_image(PendingImage {
                path,
                name,
                sizes,
                order,
            });
            return;
        };
        let unused = match self.images.iter_mut().find(|image| image.path == replaced) {
            Some(image) => {
                image.path = path;
                image.sizes = sizes;
                replaced
            }
            None => path,
        };
        self.discard_image_file(unused, cx);
    }

    fn discard_image_file(&self, path: PathBuf, cx: &mut Context<Self>) {
        if let Some(store) = self.store.upgrade() {
            store
                .update(cx, |store, cx| store.remove_user_file(path, cx))
                .detach();
        }
    }

    pub(in super::super) fn add_image_bytes(
        &mut self,
        name: String,
        mime: String,
        bytes: Vec<u8>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        self.add_image(
            name,
            mime,
            PendingImageSource::Bytes(bytes),
            Sizing::ByLink,
            window,
            cx,
        )
    }

    pub(in super::super) fn add_paths(
        &mut self,
        paths: impl IntoIterator<Item = PathBuf>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut accepted = false;
        let mut files = Vec::new();
        for path in paths {
            if tcode_core::attachments::is_image_attachment(&mime_from_path(&path)) {
                accepted |= self.add_image_path(path, window, cx);
            } else {
                files.push(path);
            }
        }
        if !files.is_empty() {
            self.add_file_paths(files, window, cx);
            accepted = true;
        }
        accepted
    }

    pub(in super::super) fn add_image_path(
        &mut self,
        path: PathBuf,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let name = path
            .file_name()
            .map_or_else(|| path.to_string_lossy(), |name| name.to_string_lossy())
            .into_owned();
        let mime = mime_from_path(&path);
        self.add_image(
            name,
            mime,
            PendingImageSource::Path(path),
            Sizing::ByLink,
            window,
            cx,
        )
    }

    pub(in super::super) fn remove_image(&mut self, index: usize, cx: &mut Context<Self>) {
        if index < self.images.len() {
            let removed = self.images.remove(index);
            self.discard_image_file(removed.path, cx);
            cx.notify();
        }
    }

    pub(in super::super) fn open_image_preview(
        &self,
        index: usize,
        window: &mut Window,
        cx: &mut App,
    ) {
        let Some(image) = self.images.get(index) else {
            return;
        };
        let Some(store) = self.store.upgrade() else {
            return;
        };
        let host = store.read(cx).image_host();
        crate::image_viewer::open(
            crate::image_viewer::ViewerSource::original(
                host,
                tcode_protocol::OriginalTarget::File {
                    path: image.path.clone(),
                },
                crate::store::image_preview(host, image.path.clone(), 18., false),
            ),
            image.name.clone(),
            window,
            cx,
        );
    }
}

impl Composer {
    pub(in super::super) fn paste_clipboard_image(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut accepted_image = cx
            .read_from_clipboard()
            .is_some_and(|item| self.paste_images(&item, window, cx));
        if !accepted_image && let Some((mime, bytes)) = crate::pasteboard::read_pasteboard_image() {
            accepted_image = self.attached.update(cx, |attached, cx| {
                attached.add_image_bytes("pasted-image".to_string(), mime, bytes, window, cx)
            });
        }
        accepted_image
    }

    pub(in super::super) fn paste_images(
        &mut self,
        item: &gpui::ClipboardItem,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        let mut accepted_image = false;
        for entry in &item.entries {
            match entry {
                ClipboardEntry::Image(image) => {
                    let mime = image.format().mime_type().to_string();
                    let bytes = image.bytes().to_vec();
                    accepted_image |= self.attached.update(cx, |attached, cx| {
                        attached.add_image_bytes(
                            "pasted-image".to_string(),
                            mime,
                            bytes,
                            window,
                            cx,
                        )
                    });
                }
                ClipboardEntry::ExternalPaths(paths) => {
                    accepted_image |= self.attached.update(cx, |attached, cx| {
                        attached.add_paths(paths.paths().to_vec(), window, cx)
                    });
                }
                ClipboardEntry::String(_) => {}
            }
        }
        accepted_image
    }

    pub(in super::super) fn render_image_strip(
        &self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let attached = self.attached.read(cx);
        let mut thumbs: Vec<(gpui::SharedString, StripItem)> = attached
            .images
            .iter()
            .enumerate()
            .map(|(index, image)| {
                (
                    format!("image-{}", image.order).into(),
                    StripItem::Image(index, image.clone()),
                )
            })
            .collect();
        thumbs.extend(
            attached
                .files
                .iter()
                .enumerate()
                .map(|(index, file)| (file.key(), StripItem::File(index))),
        );
        thumbs.extend(
            (0..attached.image_loads)
                .map(|slot| (format!("loading-{slot}").into(), StripItem::Loading)),
        );
        let strip = (!thumbs.is_empty()).then(|| (gpui::SharedString::from("strip"), thumbs));
        crate::motion::keyed::keyed_owned(
            &self.motion,
            self.motion_key("image-strip"),
            crate::motion::keyed::Fold::Down,
            strip,
            window,
            cx,
            |_, thumbs, window, cx| {
                crate::motion::keyed::keyed_owned(
                    &self.motion,
                    self.motion_key("image-thumbs"),
                    crate::motion::keyed::Fold::Across(px(0.)),
                    thumbs.clone(),
                    window,
                    cx,
                    |key, thumb, window, cx| {
                        let thumb = match thumb {
                            StripItem::Image(index, image) => {
                                self.render_thumb(key, *index, image, window, cx)
                            }
                            StripItem::File(index) => self.render_file_chip(key, *index, cx),
                            StripItem::Loading => Button::new(gpui::ElementId::NamedChild(
                                std::sync::Arc::new("thumb".into()),
                                key.clone(),
                            ))
                            .secondary()
                            .small()
                            .chip()
                            .icon(IconName::Image)
                            .loading(true)
                            .aria_label(tr!("composer.loading"))
                            .into_any_element(),
                        };
                        div()
                            .min_w_0()
                            .pr_1()
                            .pt_1()
                            .child(thumb)
                            .into_any_element()
                    },
                )
                .render(h_flex().w_full().flex_wrap().pt_0p5())
            },
        )
        .render(v_flex().w_full())
    }

    fn render_thumb(
        &self,
        key: &gpui::SharedString,
        index: usize,
        image: &PendingImage,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let path = image.path.clone();
        let preview: gpui::ImageSource = crate::store::image_preview(
            self.workspace_store.read(cx).image_host(),
            path.clone(),
            18.,
            false,
        );
        let arrival = crate::motion::image_arrival(
            crate::motion::Clock::from(&self.motion),
            self.motion_key(format_args!("thumb-arrival-{key}")),
            &preview,
            STEP,
            window,
            cx,
        );
        let menu_path = path.to_string_lossy().into_owned();
        let image_host = self.workspace_store.read(cx).image_host();
        let name = image.name.clone();
        let sent_as = image.sizes.as_ref().and_then(|size| {
            let (_, scaled) = size.fitted.shrunk.as_ref()?;
            Some(if size.original {
                (
                    tr!("attach.original", size = pixels(scaled.from)),
                    tr!("attach.original_detail"),
                )
            } else {
                (
                    tr!("attach.scaled", size = pixels(scaled.to)),
                    tr!(
                        "attach.scaled_detail",
                        from = pixels(scaled.from),
                        to = pixels(scaled.to)
                    ),
                )
            })
        });
        let id = |part: &'static str| {
            gpui::ElementId::NamedChild(std::sync::Arc::new(part.into()), key.clone())
        };
        kids!(
            Button::new(id("thumb"))
                .debug_selector(move || format!("attached-image-{index}"))
                .secondary()
                .small()
                .chip()
                .aria_label(name.clone())
                .max_w(px(if sent_as.is_some() { 360. } else { 220. }))
                .overflow_hidden()
                .when_some(sent_as.clone(), |chip, (_, detail)| chip.tooltip(detail)),
            img(preview)
                .opacity(arrival)
                .id("attachment-image")
                .size(px(18.))
                .rounded(crate::material::radius_chip(cx))
                .with_fallback(crate::image_viewer::unpreviewed(false, false, cx)),
            div()
                .clip_min()
                .text_meta_mono(self.compact, cx)
                .child(fade_text(name))
        )
        .when_some(sent_as, |chip, (label, _)| {
            chip.child(
                div()
                    .flex_none()
                    .text_meta_mono(self.compact, cx)
                    .muted_fg(cx)
                    .child(fade_text(label)),
            )
        })
        .on_click({
            let attached = self.attached.clone();
            move |_, window, cx| {
                attached.update(cx, |attached, cx| {
                    attached.offer_size_switch(index, window, cx)
                });
            }
        })
        .child(
            Button::new(id("thumb-x"))
                .ghost_xs()
                .icon(IconName::Close)
                .aria_label(tr!("composer.remove_image"))
                .on_click({
                    let attached = self.attached.clone();
                    move |_, _, cx| {
                        cx.stop_propagation();
                        attached.update(cx, |attached, cx| attached.remove_image(index, cx));
                    }
                }),
        )
        .context_menu(move |menu, _, cx| {
            menu.menu(tr_s!("markdown.open_image"), ComposerMenu::ImageOpen(index))
                .image_items(
                    crate::image_save::SavableImage::file(image_host, &menu_path),
                    menu_path.clone(),
                    cx,
                )
                .separator()
                .path_items(&menu_path, None)
                .separator()
                .menu(
                    tr_s!("composer.remove_image"),
                    ComposerMenu::ImageRemove(index),
                )
        })
        .touch(crate::window_seam::is_mobile(cx))
        .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn encoded(image: image::DynamicImage, format: image::ImageFormat) -> Vec<u8> {
        let mut out = std::io::Cursor::new(Vec::new());
        image.write_to(&mut out, format).unwrap();
        out.into_inner()
    }

    #[test]
    fn fitting_bounds_the_long_edge_says_so_and_keeps_the_original_beside_it() {
        for (mime, format) in [
            ("image/png", image::ImageFormat::Png),
            ("image/jpeg", image::ImageFormat::Jpeg),
        ] {
            let tall = encoded(image::DynamicImage::new_rgb8(100, MAX_EDGE_PX * 2), format);
            let fitted = fit_for_upload(mime, tall.clone(), true).unwrap();
            let (shrunk, scaled) = fitted.shrunk.unwrap();
            assert_eq!(shrunk.mime, mime);
            assert_eq!(
                image::load_from_memory(&shrunk.bytes).unwrap().dimensions(),
                (50, MAX_EDGE_PX)
            );
            assert_eq!(
                scaled,
                Scaled {
                    from: (100, MAX_EDGE_PX * 2),
                    to: (50, MAX_EDGE_PX)
                }
            );
            assert_eq!(fitted.original.bytes, tall);
        }

        let unchanged = |mime: &str, bytes: Vec<u8>| {
            assert_eq!(
                fit_for_upload(mime, bytes.clone(), true).unwrap(),
                Fitted {
                    original: WireImage {
                        mime: mime.to_string(),
                        bytes
                    },
                    shrunk: None
                }
            );
        };
        unchanged(
            "image/png",
            encoded(
                image::DynamicImage::new_rgba8(10, 10),
                image::ImageFormat::Png,
            ),
        );
        unchanged(
            "image/gif",
            encoded(
                image::DynamicImage::new_rgba8(MAX_EDGE_PX * 2, 10),
                image::ImageFormat::Gif,
            ),
        );

        let bmp = encoded(
            image::DynamicImage::new_rgb8(10, 10),
            image::ImageFormat::Bmp,
        );
        let fitted = fit_for_upload("image/bmp", bmp, true).unwrap();
        assert_eq!(
            (fitted.original.mime.as_str(), fitted.shrunk),
            ("image/png", None)
        );
        assert_eq!(
            image::guess_format(&fitted.original.bytes).unwrap(),
            image::ImageFormat::Png
        );

        assert!(fit_for_upload("image/png", b"not an image".to_vec(), true).is_err());
    }

    #[test]
    fn an_original_over_the_attachment_limit_is_shrunk_on_any_link() {
        use image::ImageEncoder as _;
        use image::codecs::png::{CompressionType, FilterType, PngEncoder};

        let edge = MAX_EDGE_PX + 1;
        let pixels = image::RgbImage::from_fn(edge, edge, |x, y| {
            let mixed = (x.wrapping_mul(0x9E37_79B1) ^ y.wrapping_mul(0x85EB_CA77))
                .wrapping_mul(0xC2B2_AE3D);
            let [_, r, g, b] = (mixed ^ (mixed >> 15)).to_be_bytes();
            image::Rgb([r, g, b])
        });
        let mut noise = Vec::new();
        PngEncoder::new_with_quality(&mut noise, CompressionType::Fast, FilterType::NoFilter)
            .write_image(&pixels, edge, edge, image::ExtendedColorType::Rgb8)
            .unwrap();
        assert!(noise.len() as u64 > MAX_BYTES);
        assert!(
            fit_for_upload("image/png", noise, false)
                .unwrap()
                .shrunk
                .is_some()
        );
    }
}
