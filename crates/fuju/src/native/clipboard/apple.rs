use super::Clipboard;
unsafe extern "C" {
    #[cfg(target_os = "ios")]
    fn fj_ios_copy(bytes: *const u8, len: usize, html: *const u8, html_len: usize) -> bool;
    #[cfg(target_os = "ios")]
    fn fj_ios_paste(len: *mut usize, html: bool) -> *mut u8;
    fn fj_clip_image(len: *mut usize, format: *mut u8) -> *mut u8;
    fn fj_clip_png(bytes: *const u8, len: usize) -> bool;
    fn free(memory: *mut std::ffi::c_void);
}

fn read(copy: impl FnOnce(&mut usize) -> *mut u8) -> Option<Vec<u8>> {
    let mut len = 0;
    let ptr = copy(&mut len);
    if ptr.is_null() {
        return None;
    }
    // The bridge returns a malloc allocation of exactly len bytes.
    let bytes = unsafe { std::slice::from_raw_parts(ptr, len).to_vec() };
    unsafe { free(ptr.cast()) };
    Some(bytes)
}

impl Clipboard {
    pub fn read_encoded_image(&mut self) -> Option<(&'static str, Vec<u8>)> {
        let mut format = 0;
        let bytes = read(|n| unsafe { fj_clip_image(n, &mut format) })?;
        let mime = ["image/png", "image/jpeg", "image/tiff", "image/heic"];
        Some((*mime.get(format as usize)?, bytes))
    }

    pub(super) fn put_image(&mut self, bytes: &[u8], _: crate::Image) -> bool {
        unsafe { fj_clip_png(bytes.as_ptr(), bytes.len()) }
    }
}

#[cfg(target_os = "ios")]
impl Clipboard {
    pub fn write(&mut self, text: String) -> bool {
        // The main-thread bridge copies the borrowed UTF-8 bytes.
        unsafe { fj_ios_copy(text.as_ptr(), text.len(), std::ptr::null(), 0) }
    }
    pub fn write_html(&mut self, html: String, text: String) -> bool {
        unsafe { fj_ios_copy(text.as_ptr(), text.len(), html.as_ptr(), html.len()) }
    }
    pub fn read(&mut self) -> Option<String> {
        String::from_utf8(read(|n| unsafe { fj_ios_paste(n, false) })?).ok()
    }
    pub fn read_html(&mut self) -> Option<String> {
        String::from_utf8(read(|n| unsafe { fj_ios_paste(n, true) })?).ok()
    }
}
