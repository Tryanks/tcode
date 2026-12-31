use super::Clipboard;
use clipboard_win::{formats, raw};

impl Clipboard {
    pub fn read_encoded_image(&mut self) -> Option<(&'static str, Vec<u8>)> {
        let _guard = clipboard_win::Clipboard::new_attempts(5).ok()?;
        let mut bytes = Vec::new();
        if let Some(png) = clipboard_win::register_format("PNG")
            && raw::get_vec(png.get(), &mut bytes).is_ok()
            && !bytes.is_empty()
        {
            return Some(("image/png", bytes));
        }
        bytes.clear();
        raw::get_bitmap(&mut bytes).ok()?;
        Some(("image/bmp", bytes))
    }

    pub(super) fn put_image(&mut self, bytes: &[u8], image: crate::Image) -> bool {
        let Some(png) = clipboard_win::register_format("PNG") else {
            return false;
        };
        // Offer the original to readers that know PNG. Older clients use a
        // top-down, straight-alpha BGRA bitmap with explicit channel masks.
        let mut dib = Vec::with_capacity(124 + image.pixels.len());
        for word in [
            124,
            image.width,
            (-(image.height as i32)) as u32,
            (32 << 16) | 1,
            3,
            image.pixels.len() as u32,
            0,
            0,
            0,
            0,
            0x00ff0000,
            0x0000ff00,
            0x000000ff,
            0xff000000,
            0x73524742,
        ] {
            dib.extend_from_slice(&word.to_le_bytes());
        }
        dib.resize(124, 0);
        for p in image.pixels.as_chunks::<4>().0 {
            dib.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
        let owner = unsafe { windows::Win32::UI::Input::KeyboardAndMouse::GetActiveWindow() };
        let Ok(_guard) = clipboard_win::Clipboard::new_attempts_for(owner.0.cast(), 5) else {
            return false;
        };
        if clipboard_win::empty().is_err() {
            return false;
        }
        let original = raw::set_without_clear(png.get(), bytes).is_ok();
        let bitmap = raw::set_without_clear(formats::CF_DIBV5, &dib).is_ok();
        original || bitmap
    }
}
