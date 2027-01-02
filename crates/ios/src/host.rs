use std::{
    cell::RefCell,
    collections::HashMap,
    os::{fd::BorrowedFd, unix::ffi::OsStrExt as _},
    path::{Path, PathBuf},
    ptr,
    rc::{Rc, Weak},
    slice,
    sync::{
        Arc, OnceLock,
        atomic::{AtomicU64, Ordering},
    },
};

use tcode_client::host::{DeviceFailure, FileSaver, HostFuture, PickedEntry, PickedFile};
use tcode_traverse::{NativeClientHost, lan::SystemBrowser};

type ScanDone = Box<dyn FnOnce(Result<Option<String>, DeviceFailure>)>;

struct PickRequest {
    entries: Vec<PickedEntry>,
    done: async_channel::Sender<Result<Vec<PickedEntry>, DeviceFailure>>,
}

thread_local! {
    static CAMERA_CALLBACKS: RefCell<HashMap<u64, ScanDone>> = RefCell::new(HashMap::new());
    static PICK_REQUESTS: RefCell<HashMap<u64, PickRequest>> = RefCell::new(HashMap::new());
    static SAVE_REQUESTS: RefCell<HashMap<u64, async_channel::Sender<Result<bool, DeviceFailure>>>> =
        RefCell::new(HashMap::new());
    static HOST: RefCell<Weak<NativeClientHost>> = const { RefCell::new(Weak::new()) };
}

static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);
static BROWSER: OnceLock<Arc<SystemBrowser>> = OnceLock::new();

unsafe extern "C" {
    fn tcode_ios_host_set_app_background_dark(dark: u8);
    fn tcode_ios_host_haptic_long_press();
    fn tcode_ios_host_haptic_threshold();
    fn tcode_ios_host_haptic_selection();
    fn tcode_ios_host_open_url(bytes: *const u8, len: usize);
    fn tcode_ios_host_device_name(destination: *mut u8, capacity: usize) -> usize;
    fn tcode_ios_host_device_platform(destination: *mut u8, capacity: usize) -> usize;
    fn tcode_ios_host_system_locale(destination: *mut u8, capacity: usize) -> usize;
    fn tcode_ios_host_start_camera_scan(
        request_id: u64,
        cancel_bytes: *const u8,
        cancel_length: usize,
        hint_bytes: *const u8,
        hint_length: usize,
    );
    fn tcode_ios_host_pick_media(request_id: u64);
    fn tcode_ios_host_pick_files(request_id: u64);
    fn tcode_ios_host_save_image(
        request_id: u64,
        name_bytes: *const u8,
        name_length: usize,
        data: *const u8,
        data_length: usize,
    );
    fn tcode_ios_host_save_file(request_id: u64, path_bytes: *const u8, path_length: usize);
    fn tcode_ios_host_browse_start(request: u64);
    fn tcode_ios_host_browse_stop(request: u64);
}

fn system_browser() -> Arc<SystemBrowser> {
    BROWSER
        .get_or_init(|| {
            Arc::new(SystemBrowser::new(
                // SAFETY: Swift hops to the main queue and keeps the browse
                // until the matching stop.
                |request| unsafe { tcode_ios_host_browse_start(request) },
                // SAFETY: as above; an unknown request is ignored.
                |request| unsafe { tcode_ios_host_browse_stop(request) },
            ))
        })
        .clone()
}

fn native_string(read: unsafe extern "C" fn(*mut u8, usize) -> usize) -> Option<String> {
    // SAFETY: Swift writes no more than `capacity` bytes during the call.
    let length = unsafe { read(ptr::null_mut(), 0) };
    if length == 0 {
        return None;
    }
    let mut bytes = vec![0_u8; length];
    // SAFETY: Swift writes no more than `capacity` bytes during the call.
    let written = unsafe { read(bytes.as_mut_ptr(), bytes.len()) };
    if written > bytes.len() {
        return None;
    }
    bytes.truncate(written);
    String::from_utf8(bytes)
        .ok()
        .filter(|value| !value.trim().is_empty())
}

fn reply<T: 'static>(
    receiver: async_channel::Receiver<Result<T, DeviceFailure>>,
) -> HostFuture<'static, Result<T, DeviceFailure>> {
    Box::pin(async move {
        receiver
            .recv()
            .await
            .unwrap_or_else(|error| Err(DeviceFailure::Platform(error.to_string())))
    })
}

fn pick(
    start: unsafe extern "C" fn(u64),
) -> HostFuture<'static, Result<Vec<PickedEntry>, DeviceFailure>> {
    let (done, receiver) = async_channel::bounded(1);
    let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    PICK_REQUESTS.with(|requests| {
        requests.borrow_mut().insert(
            request_id,
            PickRequest {
                entries: Vec::new(),
                done,
            },
        );
    });
    // SAFETY: UIKit retains the id and finishes the request exactly once.
    unsafe { start(request_id) };
    reply(receiver)
}

fn begin_save() -> (u64, HostFuture<'static, Result<bool, DeviceFailure>>) {
    let (done, receiver) = async_channel::bounded(1);
    let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
    SAVE_REQUESTS.with(|requests| requests.borrow_mut().insert(request_id, done));
    (request_id, reply(receiver))
}

struct Files;

impl FileSaver for Files {
    fn scratch(&self) -> PathBuf {
        std::env::temp_dir()
    }

    fn save(&self, file: &Path) -> HostFuture<'static, Result<bool, DeviceFailure>> {
        let (request_id, saved) = begin_save();
        let path = file.as_os_str().as_bytes();
        // SAFETY: Swift copies the path before returning and finishes the
        // request exactly once.
        unsafe { tcode_ios_host_save_file(request_id, path.as_ptr(), path.len()) };
        saved
    }
}

fn save_image(
    name: &str,
    _mime: &str,
    bytes: &[u8],
) -> HostFuture<'static, Result<(), DeviceFailure>> {
    let (request_id, saved) = begin_save();
    // SAFETY: Swift copies both buffers before returning and finishes the
    // request exactly once.
    unsafe {
        tcode_ios_host_save_image(
            request_id,
            name.as_ptr(),
            name.len(),
            bytes.as_ptr(),
            bytes.len(),
        )
    };
    Box::pin(async move { saved.await.map(|_| ()) })
}

#[derive(Default)]
pub(crate) struct Chrome {
    pub(crate) dark: std::cell::Cell<Option<bool>>,
    pub(crate) paste: std::cell::Cell<Option<fuju::NodeId>>,
}

impl Chrome {
    pub(crate) fn system(&self, request: tcode_ui::session::SystemRequest) {
        use tcode_ui::session::{Haptic, SystemRequest};

        // SAFETY: The window dispatches on the UIKit main thread. Swift copies the URL inside this call.
        unsafe {
            match request {
                SystemRequest::Haptic(Haptic::LongPress) => tcode_ios_host_haptic_long_press(),
                SystemRequest::Haptic(Haptic::Threshold) => tcode_ios_host_haptic_threshold(),
                SystemRequest::Haptic(Haptic::Selection) => tcode_ios_host_haptic_selection(),
                SystemRequest::Url(url) => tcode_ios_host_open_url(url.as_ptr(), url.len()),
                SystemRequest::PasteControl(id) => self.paste.set(Some(id)),
                SystemRequest::DarkAppearance(dark) => {
                    self.dark.set(Some(dark));
                    tcode_ios_host_set_app_background_dark(u8::from(dark))
                }
                SystemRequest::Notify(_)
                | SystemRequest::Withdraw(_)
                | SystemRequest::Bell
                | SystemRequest::Reveal(_)
                | SystemRequest::Open(_) => {}
            }
        }
    }
}

pub(crate) fn native_host() -> (Rc<NativeClientHost>, Option<String>) {
    let device_name = native_string(tcode_ios_host_device_name).unwrap_or_else(|| "iPhone".into());
    let platform = native_string(tcode_ios_host_device_platform).unwrap_or_else(|| "iOS".into());
    let system_locale = native_string(tcode_ios_host_system_locale);
    let data_dir = dirs::data_dir()
        .expect("iOS gives every app container a home directory")
        .join("tcode");
    let host = NativeClientHost::new(data_dir, device_name);
    let host = match crate::update::IosUpdate::start() {
        Some(update) => host.with_app_update(update),
        None => host,
    };
    let host = host
        .with_speech_recognizer(crate::speech::IosRecognizer)
        .with_voice_recorder(tcode_client::speech::MicrophoneRecorder::new(
            crate::microphone::IosMicrophone,
        ))
        .with_platform(platform)
        .with_system_browser(system_browser())
        .with_qr_scanner(|| {
            let (sender, receiver) = async_channel::bounded(1);
            let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
            CAMERA_CALLBACKS.with(|callbacks| {
                callbacks.borrow_mut().insert(
                    request_id,
                    Box::new(move |result| {
                        let _ = sender.try_send(result);
                    }),
                );
            });
            let cancel = tcode_ui::tr!("mobile.cancel");
            let hint = tcode_ui::tr!("device.scan_hint");
            // SAFETY: UIKit retains the id and completes the request exactly
            // once; Swift copies both strings before returning.
            unsafe {
                tcode_ios_host_start_camera_scan(
                    request_id,
                    cancel.as_ptr(),
                    cancel.len(),
                    hint.as_ptr(),
                    hint.len(),
                )
            };
            reply(receiver)
        })
        .with_media_picker(|| pick(tcode_ios_host_pick_media))
        .with_file_picker(|| pick(tcode_ios_host_pick_files))
        .with_image_saver(save_image)
        .with_file_saver(Files);
    let host = Rc::new(host);
    HOST.with(|slot| *slot.borrow_mut() = Rc::downgrade(&host));
    (host, system_locale)
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_network_changed() {
    HOST.with(|slot| {
        if let Some(host) = slot.borrow().upgrade() {
            host.network_changed();
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_browse_found(
    request: u64,
    id_bytes: *const u8,
    id_length: usize,
    address_bytes: *const u8,
    address_length: usize,
) {
    let Some(browser) = BROWSER.get() else {
        return;
    };
    if id_length > 64 || address_length > 64 {
        return;
    }
    // SAFETY: Swift keeps both temporary buffers alive through this call.
    let id = unsafe { ffi_string(id_bytes, id_length) };
    // SAFETY: same as above.
    let address = unsafe { ffi_string(address_bytes, address_length) };
    if let (Some(id), Some(address)) = (id, address)
        && let Ok(address) = address.parse::<std::net::SocketAddr>()
    {
        browser.found(request, &id, [address]);
    }
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_camera_scan_completed(
    request_id: u64,
    value_bytes: *const u8,
    value_length: usize,
    error_bytes: *const u8,
    error_length: usize,
) {
    let callback = CAMERA_CALLBACKS.with(|callbacks| callbacks.borrow_mut().remove(&request_id));
    let Some(callback) = callback else {
        log::warn!("unknown iOS camera request {request_id}");
        return;
    };
    // SAFETY: Swift keeps both temporary buffers alive through this call.
    let value = unsafe { ffi_string(value_bytes, value_length) };
    // SAFETY: same as above.
    let error = unsafe { ffi_string(error_bytes, error_length) };
    let result = match (value.filter(|value| !value.is_empty()), error) {
        (Some(value), _) => Ok(Some(value)),
        (None, Some(error)) => Err(DeviceFailure::from_native(error)),
        (None, None) => Ok(None),
    };
    callback(result);
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_picked_bytes(
    request_id: u64,
    name_bytes: *const u8,
    name_length: usize,
    mime_bytes: *const u8,
    mime_length: usize,
    data: *const u8,
    data_length: usize,
) {
    // SAFETY: Swift keeps all three temporary buffers alive through this call.
    let name = unsafe { ffi_string(name_bytes, name_length) }.unwrap_or_else(|| "image".into());
    // SAFETY: same as above.
    let mime =
        unsafe { ffi_string(mime_bytes, mime_length) }.unwrap_or_else(|| "image/jpeg".into());
    let bytes = if data.is_null() || data_length == 0 {
        Vec::new()
    } else {
        // SAFETY: same as above.
        unsafe { slice::from_raw_parts(data, data_length) }.to_vec()
    };
    picked(
        request_id,
        PickedEntry::Bytes(PickedFile { name, mime, bytes }),
    );
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_picked_file(
    request_id: u64,
    name_bytes: *const u8,
    name_length: usize,
    fd: BorrowedFd<'_>,
    size: u64,
) {
    // SAFETY: Swift keeps the name buffer alive through this call.
    let name = unsafe { ffi_string(name_bytes, name_length) }.unwrap_or_else(|| "file".into());
    let entry = match fd.try_clone_to_owned() {
        Ok(fd) => PickedEntry::OpenFile {
            name,
            file: fd.into(),
            size,
        },
        Err(error) => PickedEntry::Unreadable {
            name,
            error: DeviceFailure::Platform(error.to_string()),
        },
    };
    picked(request_id, entry);
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_pick_failed(
    request_id: u64,
    name_bytes: *const u8,
    name_length: usize,
    error_bytes: *const u8,
    error_length: usize,
) {
    // SAFETY: Swift keeps both buffers alive through this call.
    let name = unsafe { ffi_string(name_bytes, name_length) }.unwrap_or_else(|| "file".into());
    // SAFETY: same as above.
    let error = unsafe { ffi_string(error_bytes, error_length) }
        .map_or(DeviceFailure::Unreadable, DeviceFailure::from_native);
    picked(request_id, PickedEntry::Unreadable { name, error });
}

fn picked(request_id: u64, entry: PickedEntry) {
    PICK_REQUESTS.with(|requests| {
        if let Some(request) = requests.borrow_mut().get_mut(&request_id) {
            request.entries.push(entry);
        } else {
            log::warn!("file for unknown iOS picker request {request_id}");
        }
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_pick_finished(
    request_id: u64,
    error_bytes: *const u8,
    error_length: usize,
) {
    let request = PICK_REQUESTS.with(|requests| requests.borrow_mut().remove(&request_id));
    let Some(request) = request else {
        log::warn!("unknown iOS picker request {request_id}");
        return;
    };
    // SAFETY: Swift keeps the temporary buffer alive through this call.
    let error = unsafe { ffi_string(error_bytes, error_length) };
    let _ = request.done.try_send(match error {
        Some(error) => Err(DeviceFailure::from_native(error)),
        None => Ok(request.entries),
    });
}

#[unsafe(no_mangle)]
pub extern "C" fn tcode_ios_save_finished(
    request_id: u64,
    saved: u8,
    error_bytes: *const u8,
    error_length: usize,
) {
    let done = SAVE_REQUESTS.with(|requests| requests.borrow_mut().remove(&request_id));
    let Some(done) = done else {
        log::warn!("unknown iOS save {request_id}");
        return;
    };
    // SAFETY: Swift keeps the temporary buffer alive through this call.
    let error = unsafe { ffi_string(error_bytes, error_length) };
    let _ = done.try_send(match error {
        Some(error) => Err(DeviceFailure::from_native(error)),
        None => Ok(saved != 0),
    });
}

unsafe fn ffi_string(bytes: *const u8, length: usize) -> Option<String> {
    if length == 0 || bytes.is_null() {
        return None;
    }
    // SAFETY: the caller guarantees `bytes` is readable for `length` bytes.
    let bytes = unsafe { slice::from_raw_parts(bytes, length) };
    String::from_utf8(bytes.to_vec()).ok()
}
