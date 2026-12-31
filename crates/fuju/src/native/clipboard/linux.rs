use super::Clipboard;
use crate::Image;

impl Clipboard {
    pub(super) fn put_image(&mut self, _: &[u8], image: Image) -> bool {
        self.open().is_some_and(|c| {
            c.set_image(arboard::ImageData {
                width: image.width as usize,
                height: image.height as usize,
                bytes: std::borrow::Cow::Borrowed(&image.pixels),
            })
            .is_ok()
        })
    }
    pub(super) fn pixels(&mut self) -> Option<Image> {
        let data = self.open()?.get_image().ok()?;
        Image::rgba(
            data.width.try_into().ok()?,
            data.height.try_into().ok()?,
            data.bytes.into_owned(),
        )
        .ok()
    }

    /// Convert the current selection to PNG using the same Linux image codec.
    pub fn read_encoded_image(&mut self) -> Option<(&'static str, Vec<u8>)> {
        use image::{ImageEncoder, codecs::png::PngEncoder};
        let image = self.pixels()?;
        let mut bytes = vec![];
        PngEncoder::new(&mut bytes)
            .write_image(
                &image.pixels,
                image.width,
                image.height,
                image::ExtendedColorType::Rgba8,
            )
            .ok()?;
        Some(("image/png", bytes))
    }
}
