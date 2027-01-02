use super::{Block, BlockData, Container, Interactive, IntoWidget, ViewKey, block};
use crate::session::{ClientUi, Surface};
use fuju::{Image, ImageFit, Size};
use image::{AnimationDecoder as _, ImageDecoder as _};
use smol_str::SmolStr;
use std::{cell::Cell, io::Cursor, rc::Rc, sync::Arc, time::Duration};

#[derive(PartialEq)]
pub struct Frames {
    poster: Image,
    animation: Vec<(Duration, Image)>,
}

impl Eq for Frames {}
impl std::fmt::Debug for Frames {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Frames")
            .field("size", &self.size())
            .field("animation_frames", &self.animation.len())
            .finish()
    }
}
impl Frames {
    pub(crate) fn still(image: Image) -> Self {
        Self {
            poster: image,
            animation: Vec::new(),
        }
    }
    pub(crate) fn poster(&self) -> &Image {
        &self.poster
    }
    pub(crate) fn size(&self) -> Size {
        Size::new(self.poster.width as f32, self.poster.height as f32)
    }
    pub(crate) fn bytes(&self) -> usize {
        self.poster.pixels.len()
            + self
                .animation
                .iter()
                .skip(1)
                .map(|(_, image)| image.pixels.len())
                .sum::<usize>()
    }

    fn rgba(buffer: image::RgbaImage) -> Result<Image, String> {
        Image::rgba(buffer.width(), buffer.height(), buffer.into_raw())
    }

    fn animation(frames: image::Frames) -> Result<Self, String> {
        let mut animation = Vec::new();
        let mut bytes = 0usize;
        for frame in frames {
            let frame = frame.map_err(|e| e.to_string())?;
            let (num, denom) = frame.delay().numer_denom_ms();
            let delay = Duration::from_secs_f64(f64::from(num) / f64::from(denom.max(1)) / 1000.)
                .max(Duration::from_millis(10));
            let buffer = Self::rgba(frame.into_buffer())?;
            bytes = bytes.saturating_add(buffer.pixels.len());
            if bytes > crate::store::images::BUDGET && !animation.is_empty() {
                animation.truncate(1);
                break;
            }
            animation.push((delay, buffer));
        }
        let poster = animation.first().ok_or("image has no frames")?.1.clone();
        if animation.len() == 1 {
            animation.clear();
        }
        Ok(Self { poster, animation })
    }

    pub(crate) fn decode(bytes: &[u8]) -> Result<Self, String> {
        let Ok(format) = image::guess_format(bytes) else {
            return crate::html::raster::rasterize(bytes, crate::html::raster::SVG_SCALE)
                .map(|(image, _)| image);
        };
        let source = Cursor::new(bytes);
        match format {
            image::ImageFormat::Gif => {
                let decoder =
                    image::codecs::gif::GifDecoder::new(source).map_err(|e| e.to_string())?;
                return Self::animation(decoder.into_frames());
            }
            image::ImageFormat::WebP => {
                let decoder = image::codecs::webp::WebPDecoder::new(source.clone())
                    .map_err(|e| e.to_string())?;
                if decoder.has_animation() {
                    return Self::animation(decoder.into_frames());
                }
            }
            image::ImageFormat::Png => {
                let decoder = image::codecs::png::PngDecoder::new(source.clone())
                    .map_err(|e| e.to_string())?;
                if decoder.is_apng().map_err(|e| e.to_string())? {
                    return Self::animation(
                        decoder.apng().map_err(|e| e.to_string())?.into_frames(),
                    );
                }
            }
            _ => {}
        }
        let mut decoder = image::ImageReader::with_format(source, format)
            .into_decoder()
            .map_err(|e| e.to_string())?;
        let orientation = decoder.orientation().map_err(|e| e.to_string())?;
        let mut image = image::DynamicImage::from_decoder(decoder).map_err(|e| e.to_string())?;
        image.apply_orientation(orientation);
        Ok(Self::still(Self::rgba(image.into_rgba8())?))
    }

    fn current(&self, window: &mut Surface, cx: &mut ClientUi) -> Image {
        if self.animation.is_empty() || cx.reduce_motion() {
            return self.poster.clone();
        }
        let key = ViewKey::Indexed("animation".into(), self.poster.pixels.as_ptr() as u64);
        let play = window.remember::<Rc<Cell<(usize, bool)>>>(key);
        let (index, waiting) = play.get();
        let count = self.animation.len();
        let (delay, frame) = &self.animation[index % count];
        if !waiting {
            play.set((index, true));
            let play = Rc::downgrade(&play);
            let owner = window.current_projection().clone();
            let wait = cx.clock().sleep(*delay);
            cx.spawn(async move |cx| {
                wait.await;
                if let Some(play) = play.upgrade() {
                    play.set(((index + 1) % count, false));
                    cx.update(|cx| owner.redraw(cx));
                }
            })
            .detach();
        }
        frame.clone()
    }
}

pub(crate) type Loaded = Option<Result<Arc<Frames>, SmolStr>>;
type Load = dyn Fn(&mut Surface, &mut ClientUi) -> Loaded;

#[derive(Clone)]
pub struct PictureSource(Rc<Load>);

impl PictureSource {
    pub(crate) fn new(f: impl Fn(&mut Surface, &mut ClientUi) -> Loaded + 'static) -> Self {
        Self(Rc::new(f))
    }
    pub(crate) fn resolve(&self, window: &mut Surface, cx: &mut ClientUi) -> Loaded {
        (self.0)(window, cx)
    }
}

impl From<Arc<Frames>> for PictureSource {
    fn from(image: Arc<Frames>) -> Self {
        Self::new(move |_, _| Some(Ok(image.clone())))
    }
}

pub fn picture(source: impl Into<PictureSource>) -> Block {
    let source = source.into();
    block().prepare(move |mut node, window, cx| {
        match source.resolve(window, cx) {
            Some(Ok(frames)) => {
                node.skin.props.image = Some(frames.current(window, cx));
                if node.skin.props.role == fuju::Role::Group {
                    node.skin.props.role = fuju::Role::Image;
                }
            }
            Some(Err(_)) => {
                if let Some(fallback) = node.input.fallback.take() {
                    node = node.child(fallback());
                }
            }
            None => {}
        }
        node
    })
}

impl BlockData {
    pub fn object_fit(mut self: Box<Self>, fit: ImageFit) -> Block {
        self.skin.props.image_options.fit = fit;
        self
    }
    pub fn with_fallback<T: IntoWidget>(
        mut self: Box<Self>,
        f: impl FnOnce() -> T + 'static,
    ) -> Block {
        self.input.fallback = Some(Box::new(move || f().widget()));
        self
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn animated_images_keep_rgba_channels_and_frame_delays() {
        let mut bytes = vec![];
        {
            let mut encoder = image::codecs::gif::GifEncoder::new(&mut bytes);
            for (r, b, t) in [(255, 0, 30), (0, 255, 70)] {
                let pixels = image::RgbaImage::from_pixel(2, 1, image::Rgba([r, 0, b, 255]));
                encoder
                    .encode_frame(image::Frame::from_parts(
                        pixels,
                        0,
                        0,
                        image::Delay::from_numer_denom_ms(t, 1),
                    ))
                    .unwrap();
            }
        }
        let image = Frames::decode(&bytes).unwrap();
        assert_eq!(image.bytes(), 16);
        assert_eq!(&image.poster.pixels[..4], &[255, 0, 0, 255]);
        assert_eq!(&image.animation[1].1.pixels[..4], &[0, 0, 255, 255]);
        assert_eq!(image.animation[0].0, Duration::from_millis(30));
        assert_eq!(image.animation[1].0, Duration::from_millis(70));
    }
}
