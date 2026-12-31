use crate::Image;

#[cfg(target_vendor = "apple")]
pub use crate::apple::decode_image;
#[cfg(target_os = "windows")]
pub use crate::win::decode_image;

#[cfg(target_os = "linux")]
pub fn decode_image(bytes: &[u8]) -> Result<Image, String> {
    use image::ImageDecoder;
    let reader = image::ImageReader::new(std::io::Cursor::new(bytes))
        .with_guessed_format()
        .map_err(|e| e.to_string())?;
    let mut decoder = reader.into_decoder().map_err(|e| e.to_string())?;
    let (width, height) = decoder.dimensions();
    if u64::from(width) * u64::from(height) > 67_108_864 {
        return Err("Image too large".into());
    }
    let orientation = decoder.orientation().map_err(|e| e.to_string())?;
    let mut image = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
    image.apply_orientation(orientation);
    Image::rgba(image.width(), image.height(), image.into_rgba8().into_raw())
}

/// Decode one straight-alpha RGBA frame using the Android 11 NDK image decoder.
#[cfg(target_os = "android")]
pub fn decode_image(bytes: &[u8]) -> Result<Image, String> {
    use ndk_sys::*;
    struct Decoder(*mut AImageDecoder);
    impl Drop for Decoder {
        fn drop(&mut self) {
            unsafe { AImageDecoder_delete(self.0) }
        }
    }
    fn check(status: i32) -> Result<(), String> {
        if status == 0 {
            Ok(())
        } else {
            Err(format!("AImageDecoder failed with code {status}"))
        }
    }
    let mut ptr = std::ptr::null_mut();
    // The decoder borrows bytes until deletion. Its header is valid for this lifetime.
    unsafe {
        check(AImageDecoder_createFromBuffer(
            bytes.as_ptr().cast(),
            bytes.len(),
            &mut ptr,
        ))?;
        let decoder = Decoder(ptr);
        let info = AImageDecoder_getHeaderInfo(decoder.0);
        let w = AImageDecoderHeaderInfo_getWidth(info) as u32;
        let h = AImageDecoderHeaderInfo_getHeight(info) as u32;
        if w == 0 || h == 0 || u64::from(w) * u64::from(h) > 67_108_864 {
            return Err("Invalid image dimensions".into());
        }
        check(AImageDecoder_setAndroidBitmapFormat(
            ptr,
            AndroidBitmapFormat::ANDROID_BITMAP_FORMAT_RGBA_8888.0 as i32,
        ))?;
        check(AImageDecoder_setUnpremultipliedRequired(ptr, true))?;
        let mut data = vec![0; w as usize * h as usize * 4];
        check(AImageDecoder_decodeImage(
            ptr,
            data.as_mut_ptr().cast(),
            w as usize * 4,
            data.len(),
        ))?;
        Image::rgba(w, h, data)
    }
}

impl Image {
    /// Decode encoded image bytes using the active platform's image backend.
    pub fn decode(bytes: &[u8]) -> Result<Self, String> {
        decode_image(bytes)
    }
}
