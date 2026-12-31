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
mod android;
#[cfg(target_os = "android")]
pub use android::ClipboardDocument;
