#[cfg(target_os = "android")]
mod host;
#[cfg(target_os = "android")]
mod preview;
#[cfg(target_os = "android")]
mod scroll_capture;
#[cfg(target_os = "android")]
mod update;

#[cfg(target_os = "android")]
static PRESENTED: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);

#[cfg(target_os = "android")]
#[unsafe(no_mangle)]
pub fn android_main(app: android_activity::AndroidApp) {
    use fuju::native::{NativeEvent, WindowSpec, run_android};
    use std::{borrow::Cow, io::Read as _, sync::atomic::Ordering};
    use tcode_ui::{ShellOptions, session::Page};

    logger::init();
    std::panic::set_hook(Box::new(|panic| {
        log::error!("Android panic: {panic}");
        log::error!("{}", std::backtrace::Backtrace::force_capture());
    }));
    PRESENTED.store(false, Ordering::Release);
    let mut fonts = tcode_ui::assets::bundled_fonts().expect("Tcode fonts");
    if !std::path::Path::new("/system/fonts/NotoColorEmoji.ttf").exists()
        && let Some(mut asset) = app.asset_manager().open(c"fonts/NotoColorEmoji.ttf")
    {
        let mut font = Vec::new();
        match asset
            .read_to_end(&mut font)
            .and_then(|_| fuju::Typeface::parse(font))
        {
            Ok(face) => fonts.push(face),
            Err(error) => log::warn!("Cannot install bundled emoji font: {error}"),
        }
    }
    let bridge = host::JavaBridge::new(app.clone()).expect("Android activity");
    let capture = scroll_capture::Capture::new(bridge.clone());
    let window = WindowSpec::new_with_fonts("Tcode", &fonts, |ui| {
        let system = bridge.clone();
        let page = Page::native(ui, move |request| system.system(request));
        let (host, system_locale) = page
            .update(|_, cx| host::native_host(bridge, capture.clone(), cx))
            .expect("Android host services");
        tcode_ui::run_shell(
            ui,
            &page,
            host,
            ShellOptions {
                theme_json: Cow::Owned(tcode_ui::flattened_theme_json()),
                system_locale,
                ..Default::default()
            }
            .with_bundled_monospace(),
        );
    })
    .expect("Fuju window")
    .on_event(move |_, event| {
        if matches!(event, NativeEvent::Presented) {
            PRESENTED.store(true, Ordering::Release);
            capture.presented();
        }
        false
    });
    if let Err(error) = run_android(app, window) {
        log::error!("Android window failed: {error}");
    }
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
                        .with_tag("Tcode"),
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
    use super::scroll_capture::ScrollCapture;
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
        fn Java_com_tryanks_tcode_TcodeActivity_nativeFirstFrameRendered() -> jboolean {
            super::PRESENTED.load(std::sync::atomic::Ordering::Acquire)
        }
        fn Java_com_tryanks_tcode_TcodeActivity_nativeOnBack() {
            super::host::back();
        }
        fn Java_com_tryanks_tcode_TcodeActivity_nativeScrollCaptureSearch(request: jlong) {
            super::host::scroll(ScrollCapture::Search {
                request: request as u64,
            });
        }
        fn Java_com_tryanks_tcode_TcodeActivity_nativeScrollCaptureStart() {
            super::host::scroll(ScrollCapture::Start);
        }
        fn Java_com_tryanks_tcode_TcodeActivity_nativeScrollCaptureImage(request: jlong, top: jint) {
            super::host::scroll(ScrollCapture::Image {
                request: request as u64,
                top,
            });
        }
        fn Java_com_tryanks_tcode_TcodeActivity_nativeScrollCaptureEnd() {
            super::host::scroll(ScrollCapture::End);
        }
        fn Java_com_tryanks_tcode_TcodeActivity_nativeNetworkChanged() {
            crate::host::network_changed();
        }
        fn Java_com_tryanks_tcode_TcodeActivity_nativeMicrophoneAnswered(
            request_id: jlong,
            allowed: jboolean
        ) {
            crate::host::deliver_microphone_answer(request_id as u64, allowed);
        }
    }

    env_exports! {
        fn Java_com_tryanks_tcode_TcodeActivity_nativeImagePicked<'local>(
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
        fn Java_com_tryanks_tcode_TcodeActivity_nativeImagePickFinished<'local>(
            |env| request_id: jlong,
            status: jint,
            error: JObject<'local>
        ) {
            let error = optional_string(env, error)?;
            crate::host::deliver_images_picked(request_id as u64, status, error);
        }
        fn Java_com_tryanks_tcode_TcodeActivity_nativeSaveFinished<'local>(
            |env| request_id: jlong,
            error: JObject<'local>
        ) {
            let error = optional_string(env, error)?;
            crate::host::deliver_save_finished(request_id as u64, error);
        }
        fn Java_com_tryanks_tcode_TcodeActivity_nativeQrScanCompleted<'local>(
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
