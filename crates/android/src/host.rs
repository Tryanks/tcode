use std::{
    cell::RefCell,
    collections::HashMap,
    path::{Path, PathBuf},
    rc::Rc,
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
};

use crate::scroll_capture::ScrollCapture;
use android_activity::AndroidApp;
use futures::{StreamExt as _, channel::mpsc};
use jni::{
    Env, JavaVM, jni_sig, jni_str,
    objects::{JIntArray, JObject, JString, JValue},
    refs::Global,
    strings::JNIStr,
};
use tcode_client::host::{DeviceFailure, FileSaver, HostFuture, PickedEntry, PickedFile};
use tcode_client::speech::{Microphone, MicrophoneRecorder, Opening, SpeechError};
use tcode_traverse::NativeClientHost;
use tcode_ui::session::{ClientUi, Haptic, SystemRequest};

const RESULT_OK: i32 = 0;
const RESULT_CANCELLED: i32 = 1;

static NEXT_REQUEST_ID: AtomicU64 = AtomicU64::new(1);
static EVENT_SENDER: Mutex<Option<mpsc::UnboundedSender<BridgeEvent>>> = Mutex::new(None);

enum BridgeEvent {
    Back,
    Scroll(ScrollCapture),
    CameraResult {
        request_id: u64,
        status: i32,
        value: Option<String>,
    },
    ImagePicked {
        request_id: u64,
        image: PickedFile,
    },
    ImagesPicked {
        request_id: u64,
        status: i32,
        error: Option<String>,
    },
    NetworkChanged,
    MicrophoneAnswered {
        request_id: u64,
        allowed: bool,
    },
    SaveFinished {
        request_id: u64,
        error: Option<String>,
    },
}

struct PickRequest {
    images: Vec<PickedEntry>,
    done: async_channel::Sender<Result<Vec<PickedEntry>, DeviceFailure>>,
}

type PickRequests = Rc<RefCell<HashMap<u64, PickRequest>>>;
type SaveRequests = Rc<RefCell<HashMap<u64, async_channel::Sender<Result<(), DeviceFailure>>>>>;
type MicrophoneRequests = Rc<RefCell<HashMap<u64, async_channel::Sender<bool>>>>;

#[derive(Clone)]
struct JniObject {
    vm: JavaVM,
    activity: Arc<Global<JObject<'static>>>,
}

impl JniObject {
    fn call_string(&self, method: &'static JNIStr) -> Result<Option<String>, String> {
        self.with_env(|env, activity| {
            let object = env
                .call_method(activity, method, jni_sig!("()Ljava/lang/String;"), &[])?
                .l()?;
            if object.is_null() {
                return Ok(None);
            }
            JString::cast_local(env, object)?
                .try_to_string(env)
                .map(Some)
        })
    }

    fn with_env<T>(
        &self,
        callback: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> jni::errors::Result<T>,
    ) -> Result<T, String> {
        self.vm
            .attach_current_thread(|env| {
                callback(env, self.activity.as_obj()).inspect_err(|_| {
                    if env.exception_check() {
                        env.exception_describe();
                        env.exception_clear();
                    }
                })
            })
            .map_err(|error: jni::errors::Error| error.to_string())
    }
}

struct SystemWords(JniObject);

impl tcode_client::words::WordSegmenter for SystemWords {
    fn breaks(&self, text: &str) -> Vec<usize> {
        let units = self.0.with_env(|env, activity| {
            let string = env.new_string(text)?;
            let array = env
                .call_method(
                    activity,
                    jni_str!("tcodeWordBreaks"),
                    jni_sig!("(Ljava/lang/String;)[I"),
                    &[JValue::Object(&string)],
                )?
                .l()?;
            let array = JIntArray::cast_local(env, array)?;
            let mut units = vec![0; array.len(env)?];
            array.get_region(env, 0, &mut units)?;
            Ok(units)
        });
        match units {
            Ok(units) => tcode_client::words::breaks_from_utf16(
                text,
                units.into_iter().map(|unit| unit.max(0) as usize),
            ),
            Err(error) => {
                log::warn!("Android word breaks unavailable: {error}");
                tcode_client::words::breaks_from_utf16(text, [])
            }
        }
    }
}

#[derive(Clone)]
pub(crate) struct JavaBridge {
    app: AndroidApp,
    object: JniObject,
}

impl JavaBridge {
    pub(crate) fn new(app: AndroidApp) -> Result<Self, String> {
        // SAFETY: Android owns the VM and activity for the NativeActivity process lifetime.
        let vm = unsafe { JavaVM::from_raw(app.vm_as_ptr().cast()) };
        let activity = vm
            .attach_current_thread(|env| {
                // SAFETY: `activity_as_ptr` is the live TcodeActivity reference.
                let activity = unsafe { JObject::from_raw(env, app.activity_as_ptr().cast()) };
                env.new_global_ref(&activity)
            })
            .map_err(|error: jni::errors::Error| {
                format!("failed retaining TcodeActivity: {error}")
            })?;
        Ok(Self {
            app,
            object: JniObject {
                vm,
                activity: Arc::new(activity),
            },
        })
    }

    pub(crate) fn on_main_thread(
        &self,
        call: impl FnOnce(&mut Env<'_>, &JObject<'_>) -> jni::errors::Result<()> + Send + 'static,
        failed: impl FnOnce(String) + Send + 'static,
    ) {
        let object = self.object.clone();
        self.app.run_on_java_main_thread(Box::new(move || {
            if let Err(error) = object.with_env(call) {
                failed(error);
            }
        }));
    }

    pub(crate) fn system(&self, request: SystemRequest) {
        match request {
            SystemRequest::Haptic(feedback) => {
                let method = match feedback {
                    Haptic::LongPress => jni_str!("tcodeHapticLongPress"),
                    Haptic::Threshold => jni_str!("tcodeHapticThreshold"),
                    Haptic::Selection => jni_str!("tcodeHapticSelection"),
                };
                self.on_main_thread(
                    move |env, activity| {
                        env.call_method(activity, method, jni_sig!("()V"), &[])?;
                        Ok(())
                    },
                    |error| log::warn!("Android haptic feedback: {error}"),
                );
            }
            SystemRequest::DarkAppearance(dark) => self.set_app_background_dark(dark),
            SystemRequest::Url(url) => {
                self.on_main_thread(
                    move |env, activity| {
                        let url = env.new_string(url)?;
                        env.call_method(
                            activity,
                            jni_str!("tcodeOpenUrl"),
                            jni_sig!("(Ljava/lang/String;)V"),
                            &[JValue::Object(&url)],
                        )?;
                        Ok(())
                    },
                    |error| log::warn!("Opening Android link: {error}"),
                );
            }
            SystemRequest::Notify(_)
            | SystemRequest::Withdraw(_)
            | SystemRequest::Bell
            | SystemRequest::Reveal(_)
            | SystemRequest::Open(_) => {}
        }
    }

    pub(crate) fn first_frame(&self) {
        self.on_main_thread(
            |env, activity| {
                env.call_method(
                    activity,
                    jni_str!("tcodeFirstFrameRendered"),
                    jni_sig!("()V"),
                    &[],
                )?;
                Ok(())
            },
            |error| log::error!("Android splash dismissal failed: {error}"),
        );
    }

    fn set_app_background_dark(&self, dark: bool) {
        self.on_main_thread(
            move |env, activity| {
                env.call_method(
                    activity,
                    jni_str!("tcodeSetAppBackgroundDark"),
                    jni_sig!("(Z)V"),
                    &[JValue::Bool(dark)],
                )?;
                Ok(())
            },
            |error| log::error!("Android system bar appearance JNI call failed: {error}"),
        );
    }

    fn install_apk(&self, apk: PathBuf) {
        self.on_main_thread(
            move |env, activity| {
                let apk = env.new_string(apk.to_string_lossy())?;
                env.call_method(
                    activity,
                    jni_str!("tcodeInstallApk"),
                    jni_sig!("(Ljava/lang/String;)V"),
                    &[JValue::Object(&apk)],
                )?;
                Ok(())
            },
            |error| log::error!("Android update install JNI call failed: {error}"),
        );
    }

    fn request_microphone(&self, request_id: u64) {
        self.on_main_thread(
            move |env, activity| {
                env.call_method(
                    activity,
                    jni_str!("tcodeRequestMicrophone"),
                    jni_sig!("(J)V"),
                    &[JValue::Long(request_id as i64)],
                )?;
                Ok(())
            },
            move |error| {
                log::error!("Android microphone permission JNI call failed: {error}");
                deliver_microphone_answer(request_id, false);
            },
        );
    }

    fn pick(&self, method: &'static JNIStr, what: &'static str, request_id: u64) {
        self.on_main_thread(
            move |env, activity| {
                env.call_method(
                    activity,
                    method,
                    jni_sig!("(J)V"),
                    &[JValue::Long(request_id as i64)],
                )?;
                Ok(())
            },
            move |error| {
                log::error!("Android {what} picker JNI call failed: {error}");
                deliver_images_picked(request_id, 2, Some(error));
            },
        );
    }

    fn save_image(
        &self,
        request_id: u64,
        name: &str,
        mime: &str,
        bytes: &[u8],
    ) -> Result<(), String> {
        self.object.with_env(|env, activity| {
            let name = env.new_string(name)?;
            let mime = env.new_string(mime)?;
            let bytes = env.byte_array_from_slice(bytes)?;
            env.call_method(
                activity,
                jni_str!("tcodeSaveImage"),
                jni_sig!("(JLjava/lang/String;Ljava/lang/String;[B)V"),
                &[
                    JValue::Long(request_id as i64),
                    JValue::Object(&name),
                    JValue::Object(&mime),
                    JValue::Object(&bytes),
                ],
            )?;
            Ok(())
        })
    }

    fn save_file(&self, request_id: u64, file: &Path) -> Result<(), String> {
        self.object.with_env(|env, activity| {
            let file = env.new_string(file.to_string_lossy())?;
            env.call_method(
                activity,
                jni_str!("tcodeSaveFile"),
                jni_sig!("(JLjava/lang/String;)V"),
                &[JValue::Long(request_id as i64), JValue::Object(&file)],
            )?;
            Ok(())
        })
    }

    fn start_camera(&self, request_id: u64) {
        let cancel = tcode_ui::tr!("mobile.cancel").into_owned();
        let hint = tcode_ui::tr!("device.scan_hint").into_owned();
        self.on_main_thread(
            move |env, activity| {
                let cancel = env.new_string(&cancel)?;
                let hint = env.new_string(&hint)?;
                env.call_method(
                    activity,
                    jni_str!("tcodeStartCameraScan"),
                    jni_sig!("(JLjava/lang/String;Ljava/lang/String;)V"),
                    &[
                        JValue::Long(request_id as i64),
                        JValue::Object(&cancel),
                        JValue::Object(&hint),
                    ],
                )?;
                Ok(())
            },
            move |error| {
                log::error!("Android camera JNI call failed: {error}");
                deliver_result(request_id, 2, Some(error));
            },
        );
    }
}

#[derive(Clone)]
struct AndroidMicrophone {
    bridge: JavaBridge,
    requests: MicrophoneRequests,
}

impl Microphone for AndroidMicrophone {
    fn open(&self) -> Opening {
        let (answer, answered) = async_channel::bounded(1);
        let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        self.requests.borrow_mut().insert(request_id, answer);
        self.bridge.request_microphone(request_id);
        Box::pin(async move {
            if !answered.recv().await.unwrap_or(false) {
                return Err(SpeechError::PermissionDenied);
            }
            tcode_speech::DeviceMicrophone.open().await
        })
    }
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

#[derive(Clone)]
struct Downloads {
    bridge: JavaBridge,
    requests: SaveRequests,
    scratch: PathBuf,
}

impl Downloads {
    fn begin(
        &self,
        start: impl FnOnce(&JavaBridge, u64) -> Result<(), String>,
    ) -> HostFuture<'static, Result<(), DeviceFailure>> {
        let (done, receiver) = async_channel::bounded(1);
        let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        match start(&self.bridge, request_id) {
            Ok(()) => {
                self.requests.borrow_mut().insert(request_id, done);
            }
            Err(error) => {
                let _ = done.try_send(Err(DeviceFailure::Platform(error)));
            }
        }
        reply(receiver)
    }
}

impl FileSaver for Downloads {
    fn scratch(&self) -> PathBuf {
        self.scratch.clone()
    }

    fn save(&self, file: &Path) -> HostFuture<'static, Result<bool, DeviceFailure>> {
        let saved = self.begin(|bridge, request_id| bridge.save_file(request_id, file));
        Box::pin(async move { saved.await.map(|()| true) })
    }
}

fn picker(
    bridge: JavaBridge,
    picks: PickRequests,
    method: &'static JNIStr,
    what: &'static str,
) -> impl Fn() -> HostFuture<'static, Result<Vec<PickedEntry>, DeviceFailure>> {
    move || {
        let (done, receiver) = async_channel::bounded(1);
        let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
        picks.borrow_mut().insert(
            request_id,
            PickRequest {
                images: Vec::new(),
                done,
            },
        );
        bridge.pick(method, what, request_id);
        reply(receiver)
    }
}

pub(crate) fn native_host(
    bridge: JavaBridge,
    capture: crate::scroll_capture::Capture,
    cx: &mut ClientUi,
) -> Result<(Rc<NativeClientHost>, Option<String>), String> {
    let preview = bridge.clone();
    tcode_ui::android_preview::install(cx, move |command| {
        crate::preview::dispatch(&preview, command)
    });
    let string = |method| -> Result<Option<String>, String> {
        Ok(bridge
            .object
            .call_string(method)?
            .filter(|value| !value.trim().is_empty()))
    };
    let data_dir = bridge
        .object
        .call_string(jni_str!("tcodeDataDir"))?
        .map(PathBuf::from)
        .ok_or_else(|| "Android filesDir is unavailable".to_string())?;
    let device_name = string(jni_str!("tcodeDeviceModel"))?.unwrap_or_else(|| "Android".into());
    let platform = string(jni_str!("tcodeDevicePlatform"))?.unwrap_or_else(|| "Android".into());
    let system_locale = string(jni_str!("tcodeSystemLocale"))?;

    let callbacks = Rc::new(RefCell::new(HashMap::<
        u64,
        async_channel::Sender<Result<Option<String>, DeviceFailure>>,
    >::new()));
    let pending = callbacks.clone();
    let picks = PickRequests::default();
    let saves = SaveRequests::default();
    let downloads = Downloads {
        bridge: bridge.clone(),
        requests: saves.clone(),
        scratch: bridge
            .object
            .call_string(jni_str!("tcodeCacheDir"))?
            .map(PathBuf::from)
            .ok_or_else(|| "Android cacheDir is unavailable".to_string())?,
    };
    let photos = downloads.clone();
    let microphone_requests = MicrophoneRequests::default();
    let microphone = AndroidMicrophone {
        bridge: bridge.clone(),
        requests: microphone_requests.clone(),
    };
    let speech = tcode_speech::model_speech(&data_dir, microphone.clone());
    let multicast = bridge.object.clone();
    let camera = bridge.clone();
    let installer = bridge.clone();
    let update = crate::update::AndroidUpdate::start(data_dir.clone(), move |apk| {
        installer.install_apk(apk)
    });
    let host = Rc::new(
        NativeClientHost::new(data_dir, device_name)
            .with_platform(platform)
            .with_word_segmenter(SystemWords(bridge.object.clone()))
            .with_model_speech(speech)
            .with_voice_recorder(MicrophoneRecorder::new(microphone))
            .with_app_update(update)
            .with_multicast_lock(move |acquire| {
                if let Err(error) = multicast.with_env(|env, activity| {
                    env.call_method(
                        activity,
                        jni_str!("tcodeMulticastLock"),
                        jni_sig!("(Z)V"),
                        &[JValue::Bool(acquire)],
                    )?;
                    Ok(())
                }) {
                    log::warn!("Android multicast lock unavailable: {error}");
                }
            })
            .with_qr_scanner(move || {
                let (sender, receiver) = async_channel::bounded(1);
                let request_id = NEXT_REQUEST_ID.fetch_add(1, Ordering::Relaxed);
                callbacks.borrow_mut().insert(request_id, sender);
                camera.start_camera(request_id);
                reply(receiver)
            })
            .with_media_picker(picker(
                bridge.clone(),
                picks.clone(),
                jni_str!("tcodePickImages"),
                "image",
            ))
            .with_file_picker(picker(
                bridge,
                picks.clone(),
                jni_str!("tcodePickFiles"),
                "file",
            ))
            .with_image_saver(move |name, mime, bytes| {
                photos.begin(|bridge, request_id| bridge.save_image(request_id, name, mime, bytes))
            })
            .with_file_saver(downloads),
    );

    let (sender, mut receiver) = mpsc::unbounded();
    *EVENT_SENDER.lock().expect("Android event sender poisoned") = Some(sender);
    let events_host = host.clone();
    cx.spawn(async move |cx| {
        while let Some(event) = receiver.next().await {
            let _ = cx.with_surface(|window, cx| match event {
                BridgeEvent::Back => cx.native(|host| {
                    if !host.app.go_back() {
                        host.quit();
                    }
                }),
                BridgeEvent::Scroll(request) => capture.handle(request, window, cx),
                BridgeEvent::NetworkChanged => events_host.network_changed(),
                BridgeEvent::MicrophoneAnswered {
                    request_id,
                    allowed,
                } => {
                    if let Some(answer) = microphone_requests.borrow_mut().remove(&request_id) {
                        let _ = answer.try_send(allowed);
                    }
                }
                BridgeEvent::SaveFinished { request_id, error } => {
                    if let Some(done) = saves.borrow_mut().remove(&request_id) {
                        let _ = done.try_send(match error {
                            Some(error) => Err(DeviceFailure::from_native(error)),
                            None => Ok(()),
                        });
                    }
                }
                BridgeEvent::ImagePicked { request_id, image } => {
                    if let Some(request) = picks.borrow_mut().get_mut(&request_id) {
                        request.images.push(PickedEntry::Bytes(image));
                    } else {
                        log::warn!("image for unknown Android picker request {request_id}");
                    }
                }
                BridgeEvent::ImagesPicked {
                    request_id,
                    status,
                    error,
                } => {
                    let request = picks.borrow_mut().remove(&request_id);
                    let Some(request) = request else {
                        log::warn!("result for unknown Android picker request {request_id}");
                        return;
                    };
                    let result = match status {
                        RESULT_OK | RESULT_CANCELLED => Ok(request.images),
                        _ => Err(DeviceFailure::from_native(error.unwrap_or_default())),
                    };
                    let _ = request.done.try_send(result);
                }
                BridgeEvent::CameraResult {
                    request_id,
                    status,
                    value,
                } => {
                    let sender = pending.borrow_mut().remove(&request_id);
                    let Some(sender) = sender else {
                        log::warn!(
                            "received result for unknown Android camera request {request_id}"
                        );
                        return;
                    };
                    let result = match (status, value) {
                        (RESULT_OK, Some(value)) if !value.is_empty() => Ok(Some(value)),
                        (RESULT_CANCELLED, _) => Ok(None),
                        (_, value) => Err(DeviceFailure::from_native(value.unwrap_or_default())),
                    };
                    let _ = sender.try_send(result);
                }
            });
        }
    })
    .detach();
    Ok((host, system_locale))
}

pub(crate) fn back() {
    send_event(BridgeEvent::Back, "back");
}
pub(crate) fn scroll(request: ScrollCapture) {
    send_event(BridgeEvent::Scroll(request), "scroll capture");
}

fn send_event(event: BridgeEvent, dropped: &str) {
    let sender = EVENT_SENDER
        .lock()
        .expect("Android event sender poisoned")
        .clone();
    if let Some(sender) = sender {
        let _ = sender.unbounded_send(event);
    } else {
        log::warn!("dropping Android {dropped} before host initialization");
    }
}

pub(crate) fn deliver_image_picked(request_id: u64, image: PickedFile) {
    send_event(
        BridgeEvent::ImagePicked { request_id, image },
        "picked image",
    );
}

pub(crate) fn deliver_images_picked(request_id: u64, status: i32, error: Option<String>) {
    send_event(
        BridgeEvent::ImagesPicked {
            request_id,
            status,
            error,
        },
        "image picker result",
    );
}

pub(crate) fn deliver_result(request_id: u64, status: i32, value: Option<String>) {
    send_event(
        BridgeEvent::CameraResult {
            request_id,
            status,
            value,
        },
        "camera result",
    );
}

pub(crate) fn deliver_microphone_answer(request_id: u64, allowed: bool) {
    send_event(
        BridgeEvent::MicrophoneAnswered {
            request_id,
            allowed,
        },
        "microphone permission answer",
    );
}

pub(crate) fn deliver_save_finished(request_id: u64, error: Option<String>) {
    send_event(
        BridgeEvent::SaveFinished { request_id, error },
        "save result",
    );
}

pub(crate) fn network_changed() {
    send_event(BridgeEvent::NetworkChanged, "network change");
}
