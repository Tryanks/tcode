use jni::{
    JNIEnv,
    errors::Result,
    objects::{JByteArray, JObject, JObjectArray, JString, JValue},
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

use super::super::android::{load_class, with_context};

const PROVIDER: &str = "rs.fuju.FujuClipboard";

/// A content URI on the Android clipboard. Read promptly. The grant may
/// expire when the clipboard changes. The display name is a label supplied
/// by another app and must not be used as a local path.
#[derive(Clone, Debug)]
pub struct ClipboardDocument {
    uri: String,
    pub name: String,
    pub mime: String,
}
impl ClipboardDocument {
    pub fn uri(&self) -> &str {
        &self.uri
    }

    /// Read up to a fixed limit. Returns None for an oversized item or if
    /// access was lost. A provider can block, so prefer a worker thread.
    pub fn read(&self, limit: usize) -> Option<Vec<u8>> {
        let limit = i32::try_from(limit).unwrap_or(i32::MAX);
        with_context(|env, app| {
            let class = load_class(env, app, PROVIDER)?;
            let uri = env.new_string(&self.uri)?;
            let data = env
                .call_static_method(
                    class,
                    "read",
                    "(Landroid/content/Context;Ljava/lang/String;I)[B",
                    &[
                        JValue::Object(app),
                        JValue::Object(&uri),
                        JValue::Int(limit),
                    ],
                )?
                .l()?;
            if data.is_null() {
                return Ok(None);
            }
            env.convert_byte_array(JByteArray::from(data)).map(Some)
        })
        .flatten()
    }
}

fn offer(image: Option<&[u8]>, files: &[&str]) -> bool {
    if files.len() > i32::MAX as usize || image.is_some_and(|data| data.len() > i32::MAX as usize) {
        return false;
    }
    with_context(|env, app| {
        let class = load_class(env, app, PROVIDER)?;
        let paths =
            env.new_object_array(files.len() as i32, "java/lang/String", JObject::null())?;
        for (index, path) in files.iter().enumerate() {
            let path = env.auto_local(env.new_string(path)?);
            env.set_object_array_element(&paths, index as i32, &path)?;
        }
        let png = match image {
            Some(bytes) => JObject::from(env.byte_array_from_slice(bytes)?),
            None => JObject::null(),
        };
        env.call_static_method(
            class,
            "copy",
            "(Landroid/content/Context;[B[Ljava/lang/String;)Z",
            &[
                JValue::Object(app),
                JValue::Object(&png),
                JValue::Object(&paths),
            ],
        )?
        .z()
    })
    .unwrap_or(false)
}

impl super::Clipboard {
    pub(super) fn put_image(&mut self, bytes: &[u8], _: crate::Image) -> bool {
        offer(Some(bytes), &[])
    }

    /// Copy regular files through the application's read-only content provider.
    pub fn write_files(&mut self, files: &[impl AsRef<std::path::Path>]) -> bool {
        if files.is_empty() {
            return false;
        }
        let paths: Option<Vec<_>> = files.iter().map(|file| file.as_ref().to_str()).collect();
        paths.is_some_and(|paths| offer(None, &paths))
    }

    /// Enumerate content URIs without reading their bodies. Other types of URI
    /// are ignored. Call from the focused application in response to a paste.
    pub fn read_documents(&mut self) -> Option<Vec<ClipboardDocument>> {
        with_context(|env, app| {
            let class = load_class(env, app, PROVIDER)?;
            let array = env
                .call_static_method(
                    class,
                    "documents",
                    "(Landroid/content/Context;)[Ljava/lang/String;",
                    &[JValue::Object(app)],
                )?
                .l()?;
            if array.is_null() {
                return Ok(None);
            }
            let array = JObjectArray::from(array);
            let count = env.get_array_length(&array)?;
            let mut get = |offset| -> Result<String> {
                let value = env.get_object_array_element(&array, offset)?;
                let s = env.auto_local(JString::from(value));
                Ok(env.get_string(&s)?.into())
            };
            let mut documents = Vec::new();
            for i in 0..count / 3 {
                documents.push(ClipboardDocument {
                    uri: get(3 * i)?,
                    name: get(3 * i + 1)?,
                    mime: get(3 * i + 2)?,
                });
            }
            Ok((!documents.is_empty()).then_some(documents))
        })
        .flatten()
    }

    /// Read the first supported encoded image, limited to 32 MiB. For a
    /// different limit or asynchronous loading use [Self::read_documents].
    pub fn read_encoded_image(&mut self) -> Option<(&'static str, Vec<u8>)> {
        let types = [
            "image/png",
            "image/jpeg",
            "image/gif",
            "image/webp",
            "image/heif",
            "image/heic",
            "image/avif",
            "image/bmp",
        ];
        self.read_documents()?.into_iter().find_map(|doc| {
            let ty = types.iter().find(|ty| doc.mime.eq_ignore_ascii_case(ty))?;
            Some((*ty, doc.read(32 * 1024 * 1024)?))
        })
    }
}
