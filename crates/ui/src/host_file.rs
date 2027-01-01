use crate::ui_prelude::*;
use std::path::Path;

use tcode_protocol::OriginalTarget;

use crate::overlay::Notification;
use crate::save_file::Purpose;
use crate::store::{ImageHost, images::HostImages};
use crate::widgets::Button;

struct Download;

pub(crate) fn open(host: ImageHost, path: &Path, window: &mut Surface, cx: &mut ClientUi) {
    if !HostImages::link(host, cx).is_some_and(|link| link.is_remote()) {
        cx.open_with_system(path);
        return;
    }
    if crate::save_file::delivers(cx) {
        download(host, path, window, cx);
    }
}

#[cfg(not(target_os = "windows"))]
pub(crate) fn reveal(path: &Path, cx: &ClientUi) {
    cx.reveal_path(path);
}

// upstream: #1373
#[cfg(target_os = "windows")]
pub(crate) fn reveal(path: &Path, cx: &ClientUi) {
    let path = shell_path(path);
    if path.parent().is_some() {
        cx.reveal_path(&path);
    } else {
        cx.open_with_system(&path);
    }
}

#[cfg(target_os = "windows")]
fn shell_path(path: &Path) -> std::path::PathBuf {
    use std::path::{Component, PathBuf, Prefix};

    let mut components = path.components();
    let plain_prefix = match components.next() {
        Some(Component::Prefix(prefix)) => match prefix.kind() {
            Prefix::VerbatimDisk(disk) => Some(format!("{}:", char::from(disk)).into()),
            Prefix::VerbatimUNC(server, share) => {
                let mut prefix = std::ffi::OsString::from(r"\\");
                prefix.push(server);
                prefix.push(r"\");
                prefix.push(share);
                Some(prefix)
            }
            _ => None,
        },
        _ => None,
    };
    let path = match plain_prefix {
        Some(mut plain) => {
            plain.push(components.as_path());
            PathBuf::from(plain)
        }
        None => path.to_path_buf(),
    };
    std::path::absolute(&path)
        .unwrap_or(path)
        .components()
        .collect()
}

pub(crate) fn open_attachment(
    host: ImageHost,
    path: &Path,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    if HostImages::link(host, cx).is_some_and(|link| link.is_remote()) {
        fetch(host, path, Purpose::Open, window, cx);
    } else {
        cx.open_with_system(path);
    }
}

pub(crate) fn download(host: ImageHost, path: &Path, window: &mut Surface, cx: &mut ClientUi) {
    fetch(host, path, Purpose::Save, window, cx);
}

fn fetch(host: ImageHost, path: &Path, purpose: Purpose, _window: &mut Surface, cx: &mut ClientUi) {
    let name = crate::save_file::file_name(&path.to_string_lossy(), "file");
    let key = SmolStr::from(uuid::Uuid::new_v4().to_string());
    let link = HostImages::link(host, cx);
    let target = OriginalTarget::File {
        path: path.to_path_buf(),
    };
    let (cancel, cancelled) = async_channel::bounded::<()>(1);
    cx.spawn(async move |cx| {
        let started = {
            let (name, key) = (name.clone(), key.clone());
            move |length: u64, cx: &mut crate::session::AsyncUi| {
                let note = Notification::info(tr!(
                    "export.downloading",
                    name = name,
                    size = crate::thread_export::format_size(length)
                ))
                .id1::<Download>(key)
                .autohide(false)
                .action(move |_, _, _| {
                    let cancel = cancel.clone();
                    Button::new("cancel-download")
                        .label(tr!("export.cancel"))
                        .on_activate(move |_, _, _| {
                            let _ = cancel.try_send(());
                        })
                });
                let _ = cx.with_surface(|window, cx| window.push_notification(note, cx));
            }
        };
        let received = async {
            let link = link.ok_or("the machine is no longer connected")?;
            crate::save_file::receive(link, target, &name, purpose, started, cx).await
        };
        let stopped = async {
            if cancelled.recv().await.is_err() {
                std::future::pending::<()>().await;
            }
            Ok(None)
        };
        let outcome = futures_lite::future::or(stopped, received).await;
        let _ = cx.with_surface(|window, cx| {
            let note = match outcome {
                Ok(Some(saved)) => Notification::success(tr!("export.downloaded", name = saved)),
                Ok(None) => return window.remove_notification1::<Download>(key, cx),
                Err(error) => {
                    Notification::error(tr!("errors.download_file", name = name, error = error))
                }
            };
            window.push_notification(note.id1::<Download>(key), cx);
        });
    })
    .detach();
}

#[cfg(test)]
mod tests {
    use std::sync::Arc;

    use crate::test_frames::TestPage;
    use tcode_client::original::{
        OpenedOriginal, OriginalFuture, OriginalOpener, OriginalReader, error,
    };

    use super::*;

    struct Blocks {
        left: std::vec::IntoIter<&'static [u8]>,
        breaks: bool,
    }

    impl OriginalReader for Blocks {
        fn read(&mut self) -> OriginalFuture<'_, Option<Vec<u8>>> {
            let block = match self.left.next() {
                None if self.breaks => Err(error("the connection was lost")),
                block => Ok(block.map(<[u8]>::to_vec)),
            };
            Box::pin(async move { block })
        }
        fn cancel(&mut self) {}
    }

    struct Machine;

    impl OriginalOpener for Machine {
        fn open(&self, target: OriginalTarget) -> OriginalFuture<'static, OpenedOriginal> {
            let breaks = target
                == OriginalTarget::File {
                    path: "/host/broken.zip".into(),
                };
            Box::pin(async move {
                Ok(OpenedOriginal {
                    metadata: tcode_protocol::OriginalMetadata {
                        len: 10,
                        mime: None,
                        dimensions: None,
                    },
                    reader: Box::new(Blocks {
                        left: vec![&b"first"[..], b"later"].into_iter(),
                        breaks,
                    }),
                })
            })
        }
    }

    #[test]
    fn a_download_that_breaks_off_leaves_no_file() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        let (_, cx) = crate::test_client::open_empty_root(cx);
        let (to_host, _control) = async_channel::unbounded();
        let (_replies, from_host) = async_channel::unbounded();
        let link = tcode_client::HostLink::new_local(to_host, from_host, Some(Arc::new(Machine)));
        let host = cx.update(|_, cx| HostImages::open(link, cx));
        let directory = std::env::temp_dir().join(uuid::Uuid::new_v4().to_string());
        std::fs::create_dir(&directory).expect("a directory to download into");
        let destination = directory.join("saved.zip");
        let mut fetch = |path: &str| {
            cx.update(|window, cx| download(host, Path::new(path), window, cx));
            cx.flush();
            assert!(cx.did_prompt_for_new_path(), "a download asks where to");
            cx.simulate_new_path_selection(|_| Some(destination.clone()));
            cx.flush();
            std::fs::read(&destination).ok()
        };

        assert_eq!(
            fetch("/host/whole.zip").as_deref(),
            Some(&b"firstlater"[..])
        );
        assert_eq!(fetch("/host/broken.zip"), None);
        std::fs::remove_dir_all(&directory).expect("remove the directory");
    }

    #[test]
    fn a_phone_is_handed_only_whole_downloads() {
        let cx = &mut crate::test_frames::TestPage::new();
        cx.update(crate::test_client::init);
        let (scratch, kept) = cx.update(crate::test_client::PhoneFiles::attach);
        let (_, cx) = crate::test_client::open_empty_root(cx);
        let (to_host, _control) = async_channel::unbounded();
        let (_replies, from_host) = async_channel::unbounded();
        let link = tcode_client::HostLink::new_local(to_host, from_host, Some(Arc::new(Machine)));
        let host = cx.update(|_, cx| HostImages::open(link, cx));
        let mut fetch = |path: &str| {
            cx.update(|window, cx| download(host, Path::new(path), window, cx));
            cx.flush();
            assert_eq!(
                std::fs::read_dir(&scratch).expect("the scratch").count(),
                0,
                "nothing stays on the phone twice"
            );
            kept.try_recv().ok()
        };

        assert_eq!(
            fetch("/host/whole.zip"),
            Some(("whole.zip".into(), b"firstlater".to_vec()))
        );
        assert_eq!(fetch("/host/broken.zip"), None);
        std::fs::remove_dir(&scratch).expect("remove the scratch");
    }
}
