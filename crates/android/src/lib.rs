#[cfg(target_os = "android")]
mod host;
#[cfg(target_os = "android")]
mod scroll_capture;
#[cfg(target_os = "android")]
mod update;

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub fn android_main(app: android_activity::AndroidApp) {
    use futures::{StreamExt as _, channel::mpsc};
    use gpui::WindowOptions;
    use std::borrow::Cow;
    use std::rc::Rc;
    use tcode_client::host::ClientHost;
    use tcode_ui::{ShellOptions, ShellSetup};

    logger::init();
    std::panic::set_hook(Box::new(|panic| {
        log::error!("GPUI Android panic: {panic}");
        log::error!("{}", std::backtrace::Backtrace::force_capture());
    }));
    gpui_android::init_platform(&app);
    gpui::Application::with_platform(gpui_android::platform())
        .with_assets(tcode_ui::assets::Assets)
        .run(move |cx| {
            if !std::path::Path::new("/system/fonts/NotoColorEmoji.ttf").exists() {
                use std::io::Read as _;
                let path = std::ffi::CString::new("fonts/NotoColorEmoji.ttf").unwrap();
                if let Some(mut asset) = app.asset_manager().open(&path) {
                    let mut font = Vec::new();
                    if let Err(error) = asset.read_to_end(&mut font) {
                        log::error!("failed reading custom-ROM emoji fallback: {error}")
                    } else if let Err(error) = cx.text_system().add_fonts(vec![Cow::Owned(font)]) {
                        log::error!("failed registering custom-ROM emoji fallback: {error:#}");
                    }
                } else {
                    log::warn!("system emoji font absent; custom-ROM fallback asset not supplied");
                }
            }

            let (native_host, system_locale) = host::native_host(app.clone(), cx)
                .expect("failed to initialize Android host services");
            let host: Rc<dyn ClientHost> = native_host;
            tcode_ui::run_shell(
                cx,
                host.clone(),
                ShellOptions {
                    window: WindowOptions {
                        titlebar: None,
                        ..Default::default()
                    },
                    theme_json: Cow::Owned(tcode_ui::flattened_theme_json()),
                    activate: true,
                    system_locale,
                    lifecycle: Some(gpui_android::platform()),
                    setup: ShellSetup {
                        initial: tcode_ui::last_host_target(host.as_ref()),
                        restore_navigation: true,
                        ..Default::default()
                    },
                    ..Default::default()
                }
                .with_bundled_monospace(),
            );

            let (back_sender, mut back_receiver) = mpsc::unbounded();
            gpui_android::set_back_callback(move || {
                let _ = back_sender.unbounded_send(());
            });
            cx.spawn(async move |cx| {
                while back_receiver.next().await.is_some() {
                    cx.update(|cx| {
                        if !tcode_ui::handle_back(cx) {
                            cx.quit();
                        }
                    });
                }
            })
            .detach();

            let (capture_sender, mut capture_receiver) = mpsc::unbounded();
            gpui_android::set_scroll_capture_callback(move |request| {
                let _ = capture_sender.unbounded_send(request);
            });
            cx.spawn(async move |cx| {
                while let Some(request) = capture_receiver.next().await {
                    cx.update(|cx| scroll_capture::handle(request, cx));
                }
            })
            .detach();
        });
}

#[cfg(target_os = "android")]
mod logger {
    use log::{Log, Metadata, Record};
    use std::sync::OnceLock;

    const POLL_CALLBACK_SOURCE: &str = "android_activity::native_activity";
    const POLL_CALLBACK_MESSAGE: &str =
        "Spurious ALOOPER_POLL_CALLBACK from ALooper_pollOnce() (ignored)";

    struct Logger(OnceLock<android_logger::AndroidLogger>);

    static LOGGER: Logger = Logger(OnceLock::new());

    impl Logger {
        fn inner(&self) -> &android_logger::AndroidLogger {
            self.0.get_or_init(|| {
                android_logger::AndroidLogger::new(
                    android_logger::Config::default()
                        .with_max_level(log::LevelFilter::Debug)
                        .with_filter(
                            android_logger::FilterBuilder::new()
                                .parse("info,tcode_ui::store::history=debug")
                                .build(),
                        )
                        .with_tag("Tcode-GPUI"),
                )
            })
        }
    }

    impl Log for Logger {
        fn enabled(&self, metadata: &Metadata) -> bool {
            self.inner().enabled(metadata)
        }

        fn log(&self, record: &Record) {
            if record.target() == POLL_CALLBACK_SOURCE
                && record.args().as_str() == Some(POLL_CALLBACK_MESSAGE)
            {
                return;
            }
            self.inner().log(record);
        }

        fn flush(&self) {}
    }

    pub(super) fn init() {
        if log::set_logger(&LOGGER).is_ok() {
            log::set_max_level(log::LevelFilter::Debug);
        }
    }
}

#[cfg(target_os = "android")]
mod jni_exports {
    use gpui_android::ScrollCaptureRequest;
    use jni::{
        EnvUnowned,
        errors::LogErrorAndDefault,
        objects::{JByteArray, JObject, JString},
        sys::{jboolean, jint, jlong},
    };

    macro_rules! exports {
        ($(fn $name:ident($($arg:ident: $ty:ty),*) $(-> $ret:ty)? $body:block)*) => {
            $(#[unsafe(no_mangle)]
            pub extern "system" fn $name(
                _env: EnvUnowned<'_>,
                _activity: JObject<'_>,
                $($arg: $ty),*
            ) $(-> $ret)? $body)*
        };
    }

    macro_rules! env_exports {
        ($(fn $name:ident<$l:lifetime>(|$env:ident| $($arg:ident: $ty:ty),*) $body:block)*) => {
            $(#[unsafe(no_mangle)]
            pub extern "system" fn $name<$l>(
                mut env: EnvUnowned<$l>,
                _activity: JObject<$l>,
                $($arg: $ty),*
            ) {
                env.with_env(|$env| -> jni::errors::Result<()> {
                    $body
                    Ok(())
                })
                .resolve::<LogErrorAndDefault>()
            })*
        };
    }

    fn optional_string<'local>(
        env: &mut jni::Env<'local>,
        value: JObject<'local>,
    ) -> jni::errors::Result<Option<String>> {
        if value.is_null() {
            return Ok(None);
        }
        JString::cast_local(env, value)
            .and_then(|value| value.try_to_string(env))
            .map(Some)
    }

    exports! {
        fn Java_com_tryanks_tcode_GpuiActivity_nativeRefreshRate(rate: f32) {
            gpui_android::jni_refresh_rate(rate);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeThermalStatus(status: jint) {
            gpui_android::jni_thermal_status(status);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativePowerSaveMode(enabled: jboolean) {
            gpui_android::jni_power_save_mode(enabled);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeFirstFrameRendered() -> jboolean {
            gpui_android::first_frame_rendered()
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeFinishComposingText() {
            gpui_android::jni_finish_composing_text();
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeDeleteBackward() {
            gpui_android::jni_delete_backward();
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeKeyEvent(
            key_code: jint,
            down: jboolean,
            unicode_code_point: jint,
            meta_state: jint
        ) {
            gpui_android::jni_key_event(key_code, down, unicode_code_point, meta_state);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeOnInsets(
            left: jint,
            top: jint,
            right: jint,
            bottom: jint,
            ime_bottom: jint
        ) {
            gpui_android::jni_on_insets(left, top, right, bottom, ime_bottom);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeOnBack(enabled: jboolean) {
            if enabled {
                gpui_android::jni_on_back();
            }
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeScrollCaptureSearch(request: jlong) {
            gpui_android::jni_scroll_capture(ScrollCaptureRequest::Search {
                request: request as u64,
            });
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeScrollCaptureStart() {
            gpui_android::jni_scroll_capture(ScrollCaptureRequest::Start);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeScrollCaptureImage(request: jlong, top: jint) {
            gpui_android::jni_scroll_capture(ScrollCaptureRequest::Image {
                request: request as u64,
                top,
            });
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeScrollCaptureEnd() {
            gpui_android::jni_scroll_capture(ScrollCaptureRequest::End);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeNetworkChanged() {
            crate::host::network_changed();
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeMicrophoneAnswered(
            request_id: jlong,
            allowed: jboolean
        ) {
            crate::host::deliver_microphone_answer(request_id as u64, allowed);
        }
    }

    env_exports! {
        fn Java_com_tryanks_tcode_GpuiActivity_nativeCommitText<'local>(|env| text: JString<'local>) {
            gpui_android::jni_commit_text(text.try_to_string(env)?);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeSetComposingText<'local>(
            |env| text: JString<'local>
        ) {
            gpui_android::jni_set_composing_text(text.try_to_string(env)?);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeInputState<'local>(
            |env| revision: jlong,
            serial: jlong,
            text: JString<'local>,
            selection_start: jint,
            selection_end: jint,
            composing_start: jint,
            composing_end: jint
        ) {
            let text = text.try_to_string(env)?;
            let selection = selection_start.min(selection_end).max(0) as usize
                ..selection_start.max(selection_end).max(0) as usize;
            let marked = (composing_start >= 0 && composing_end > composing_start)
                .then_some(composing_start as usize..composing_end as usize);
            gpui_android::jni_input_state(
                revision as u64,
                serial as u64,
                gpui_android::TextInputState {
                    text,
                    selection,
                    marked,
                },
            );
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeImagePicked<'local>(
            |env| request_id: jlong,
            name: JObject<'local>,
            mime: JObject<'local>,
            bytes: JByteArray<'local>
        ) {
            let name = optional_string(env, name)?.unwrap_or_else(|| "file".into());
            let mime =
                optional_string(env, mime)?.unwrap_or_else(|| "application/octet-stream".into());
            let bytes = env.convert_byte_array(&bytes)?;
            crate::host::deliver_image_picked(
                request_id as u64,
                tcode_client::host::PickedFile { name, mime, bytes },
            );
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeImagePickFinished<'local>(
            |env| request_id: jlong,
            status: jint,
            error: JObject<'local>
        ) {
            let error = optional_string(env, error)?;
            crate::host::deliver_images_picked(request_id as u64, status, error);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeSaveFinished<'local>(
            |env| request_id: jlong,
            error: JObject<'local>
        ) {
            let error = optional_string(env, error)?;
            crate::host::deliver_save_finished(request_id as u64, error);
        }
        fn Java_com_tryanks_tcode_GpuiActivity_nativeQrScanCompleted<'local>(
            |env| request_id: jlong,
            status: jint,
            value: JObject<'local>
        ) {
            let value = optional_string(env, value)
                .map_err(|error| log::error!("failed reading QR result: {error}"))
                .ok()
                .flatten();
            crate::host::deliver_result(request_id as u64, status, value);
        }
    }
}
