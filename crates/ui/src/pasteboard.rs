use crate::session::ClientUi;
#[cfg(any(
    test,
    all(feature = "native", not(any(target_os = "android", target_os = "ios")))
))]
use std::path::PathBuf;
use std::{future::Future, pin::Pin};
use tcode_client::host::PickedEntry;

pub(crate) enum Contents {
    #[cfg(any(
        test,
        all(feature = "native", not(any(target_os = "android", target_os = "ios")))
    ))]
    Paths(Vec<PathBuf>),
    Files(Pin<Box<dyn Future<Output = Vec<PickedEntry>>>>),
}

pub(crate) struct Attachments(pub Box<dyn FnMut() -> Option<Contents>>);

pub(crate) fn read(cx: &mut ClientUi) -> Option<Contents> {
    if !cx.has_global::<Attachments>() {
        return None;
    }
    (cx.global_mut::<Attachments>().0)()
}

#[cfg(feature = "native")]
pub(crate) fn native(cx: &mut ClientUi) {
    use tcode_client::host::PickedFile;
    #[cfg(target_os = "linux")]
    cx.set_global(fuju::native::Clipboard::default());
    let mut clipboard = fuju::native::Clipboard::default();
    cx.set_global(Attachments(Box::new(move || {
        #[cfg(not(any(target_os = "ios", target_os = "android")))]
        if let Some(paths) = clipboard.read_files() {
            return Some(Contents::Paths(paths));
        }
        #[cfg(target_os = "android")]
        if let Some(docs) = clipboard.read_documents() {
            return Some(Contents::Files(Box::pin(crate::session::blocking(
                move || {
                    docs.into_iter()
                        .map(|doc| {
                            let bytes =
                                doc.read(tcode_core::attachments::MAX_UPLOAD_BYTES as usize);
                            let name = doc.name;
                            match bytes {
                                Some(bytes) => PickedEntry::Bytes(PickedFile {
                                    name,
                                    mime: doc.mime,
                                    bytes,
                                }),
                                None => PickedEntry::Unreadable {
                                    name,
                                    error: tcode_client::host::DeviceFailure::Unreadable,
                                },
                            }
                        })
                        .collect()
                },
            ))));
        }
        let (mime, bytes) = clipboard.read_encoded_image()?;
        let file = PickedFile {
            name: "pasted-image".to_owned(),
            mime: mime.to_owned(),
            bytes,
        };
        Some(Contents::Files(Box::pin(async move {
            vec![PickedEntry::Bytes(file)]
        })))
    })));
}

#[cfg(feature = "browser")]
pub(crate) fn browser(cx: &mut ClientUi, browser: fuju::remote::Browser) {
    cx.set_global(Attachments(Box::new(move || {
        let browser = browser.clone();
        Some(Contents::Files(Box::pin(async move {
            let files = browser.pasted_files().await.unwrap_or_default();
            browser_files(files).await
        })))
    })));
}

#[cfg(feature = "browser")]
pub async fn browser_files(files: Vec<fuju::remote::BrowserFile>) -> Vec<PickedEntry> {
    use tcode_client::host::{DeviceFailure, PickedFile};
    use tcode_core::attachments::MAX_UPLOAD_BYTES;
    let mut result = Vec::new();
    for file in files {
        let name = file.name().to_owned();
        if file.kind() == fuju::remote::FileKind::Directory {
            result.push(PickedEntry::Directory { name });
            continue;
        }
        let read = async { file.open().await?.read(MAX_UPLOAD_BYTES as usize).await }.await;
        result.push(match read {
            Ok(bytes) => PickedEntry::Bytes(PickedFile {
                name,
                mime: String::new(),
                bytes,
            }),
            Err(e) if e.kind() == std::io::ErrorKind::FileTooLarge => {
                PickedEntry::TooLarge { name }
            }
            Err(_) => PickedEntry::Unreadable {
                name,
                error: DeviceFailure::Unreadable,
            },
        });
    }
    result
}
