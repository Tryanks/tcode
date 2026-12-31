// Linux selections can disappear when the last clipboard handle is dropped.
// Share one lazy handle across windows for the lifetime of the event loop.
#[derive(Default)]
pub struct Clipboard {
    #[cfg(not(any(target_os = "ios", target_os = "android")))]
    handle: Option<arboard::Clipboard>,
}

#[cfg(not(any(target_os = "ios", target_os = "android")))]
impl Clipboard {
    fn open(&mut self) -> Option<&mut arboard::Clipboard> {
        if self.handle.is_none() {
            self.handle = arboard::Clipboard::new().ok();
        }
        self.handle.as_mut()
    }

    pub fn read_html(&mut self) -> Option<String> {
        self.open()?.get().html().ok()
    }
    pub fn write_html(&mut self, html: String, text: String) -> bool {
        self.open()
            .is_some_and(|c| c.set_html(html, Some(text)).is_ok())
    }
    pub fn read_files(&mut self) -> Option<Vec<std::path::PathBuf>> {
        self.open()?
            .get()
            .file_list()
            .ok()
            .filter(|files| !files.is_empty())
    }
    pub fn write_files(&mut self, files: &[impl AsRef<std::path::Path>]) -> bool {
        !files.is_empty()
            && self
                .open()
                .is_some_and(|c| c.set().file_list(files).is_ok())
    }
    #[cfg(target_os = "linux")]
    pub fn read_primary(&mut self) -> Option<String> {
        use arboard::{GetExtLinux, LinuxClipboardKind};
        self.open()?
            .get()
            .clipboard(LinuxClipboardKind::Primary)
            .text()
            .ok()
    }
    #[cfg(target_os = "linux")]
    pub fn write_primary(&mut self, text: String) -> bool {
        use arboard::{LinuxClipboardKind, SetExtLinux};
        self.open().is_some_and(|c| {
            c.set()
                .clipboard(LinuxClipboardKind::Primary)
                .text(text)
                .is_ok()
        })
    }
    pub fn write(&mut self, text: String) -> bool {
        self.open().is_some_and(|c| c.set_text(text).is_ok())
    }

    pub fn read(&mut self) -> Option<String> {
        self.open()?.get_text().ok()
    }
}

#[cfg(target_vendor = "apple")]
mod apple;
#[cfg(target_os = "linux")]
mod linux;
#[cfg(target_os = "windows")]
mod windows;

#[cfg(not(target_os = "android"))]
impl Clipboard {
    /// Offer a PNG and use the platform's own image handling for decoded data.
    pub fn write_png(&mut self, bytes: &[u8]) -> bool {
        if !bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
            return false;
        }
        let Ok(image) = super::decode_image(bytes) else {
            return false;
        };
        self.put_image(bytes, image)
    }
    pub fn read_image(&mut self) -> Option<crate::Image> {
        #[cfg(target_os = "linux")]
        {
            self.pixels()
        }
        #[cfg(not(target_os = "linux"))]
        {
            super::decode_image(&self.read_encoded_image()?.1).ok()
        }
    }
}

#[cfg(target_os = "android")]
mod android {
    use jni::{
        JNIEnv,
        errors::Result,
        objects::{JObject, JString, JValue},
    };

    fn access<T>(op: impl FnOnce(&mut JNIEnv, &JObject) -> Result<T>) -> Option<T> {
        super::super::android::with_context(|env, app| {
            let name = env.new_string("clipboard")?;
            let manager = env
                .call_method(
                    app,
                    "getSystemService",
                    "(Ljava/lang/String;)Ljava/lang/Object;",
                    &[JValue::Object(&name)],
                )?
                .l()?;
            op(env, &manager)
        })
    }

    fn first(env: &mut JNIEnv, manager: &JObject, html: bool) -> Result<Option<String>> {
        let clip = env
            .call_method(
                manager,
                "getPrimaryClip",
                "()Landroid/content/ClipData;",
                &[],
            )?
            .l()?;
        if clip.is_null() || env.call_method(&clip, "getItemCount", "()I", &[])?.i()? < 1 {
            return Ok(None);
        }
        let item = env
            .call_method(
                &clip,
                "getItemAt",
                "(I)Landroid/content/ClipData$Item;",
                &[JValue::Int(0)],
            )?
            .l()?;
        // A text paste must not implicitly load a URI from another app.
        let text = if html {
            env.call_method(item, "getHtmlText", "()Ljava/lang/String;", &[])?
                .l()?
        } else {
            env.call_method(item, "getText", "()Ljava/lang/CharSequence;", &[])?
                .l()?
        };
        if text.is_null() {
            return Ok(None);
        }
        let string = JString::from(
            env.call_method(text, "toString", "()Ljava/lang/String;", &[])?
                .l()?,
        );
        Ok(Some(env.get_string(&string)?.into()))
    }

    impl super::Clipboard {
        pub fn write(&mut self, text: String) -> bool {
            self.set(text, None)
        }
        pub fn write_html(&mut self, html: String, text: String) -> bool {
            self.set(text, Some(html))
        }
        fn set(&mut self, text: String, html: Option<String>) -> bool {
            access(|env, manager| {
                let value = env.new_string(&text)?;
                let clip = if let Some(html) = html {
                    let html = env.new_string(html)?;
                    env.call_static_method(
                        "android/content/ClipData", "newHtmlText",
                        "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;Ljava/lang/String;)Landroid/content/ClipData;",
                        &[JValue::Object(&JObject::null()), JValue::Object(&value),JValue::Object(&html)],
                    )?.l()?
                } else {
                    env.call_static_method(
                        "android/content/ClipData", "newPlainText",
                        "(Ljava/lang/CharSequence;Ljava/lang/CharSequence;)Landroid/content/ClipData;",
                        &[JValue::Object(&JObject::null()), JValue::Object(&value)],
                    )?.l()?
                };
                env.call_method(
                    manager,
                    "setPrimaryClip",
                    "(Landroid/content/ClipData;)V",
                    &[JValue::Object(&clip)],
                )?;
                // setPrimaryClip has no return value. A denied write or a
                // lost focus race must not silently delete a selection.
                Ok(first(env, manager, false)?.as_ref() == Some(&text))
            })
            .unwrap_or(false)
        }

        pub fn read(&mut self) -> Option<String> {
            access(|env, manager| first(env, manager, false)).flatten()
        }
        pub fn read_html(&mut self) -> Option<String> {
            access(|env, manager| first(env, manager, true)).flatten()
        }
    }
}
