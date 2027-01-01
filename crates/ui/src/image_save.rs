use crate::ui_prelude::*;
use std::{rc::Rc, sync::Arc};

use tcode_client::host::ClientHost;
use tcode_protocol::OriginalTarget;

use crate::overlay::Notification;
use crate::remote::ClientAttachment;
use crate::save_file::file_name;
use crate::store::{
    Artifact, ImageHost,
    images::{Encoded, HostImages, RemoteImage},
};

const SVG: &str = "image/svg+xml";

pub(crate) fn copies(cx: &ClientUi) -> bool {
    !cx.is_browser()
        && cfg!(any(target_os = "macos", target_os = "windows"))
        && !crate::window_seam::is_mobile(cx)
}

#[derive(Clone, PartialEq)]
pub(crate) enum SavableImage {
    Original {
        host: ImageHost,
        target: OriginalTarget,
    },
    Remote(RemoteImage),
    Drawn(Arc<crate::scene::Frames>),
}

impl SavableImage {
    pub(crate) fn file(host: ImageHost, path: impl Into<std::path::PathBuf>) -> Self {
        Self::Original {
            host,
            target: OriginalTarget::File { path: path.into() },
        }
    }

    pub(crate) fn encoded(self, cx: &ClientUi) -> Encoded {
        match self {
            Self::Original { host, target } => {
                let host = HostImages::link(host, cx);
                Box::pin(async move {
                    let host = host.ok_or("the machine is no longer connected")?;
                    host.read_original(target)
                        .read_to_end()
                        .await
                        .map_err(|error| error.message)
                })
            }
            Self::Remote(image) => image.encoded(cx),
            Self::Drawn(picture) => {
                let paper = cx.theme().background;
                let encoding = crate::session::blocking(move || png(&picture, paper));
                Box::pin(encoding)
            }
        }
    }
}

pub(crate) fn original_title(target: &OriginalTarget, shown: &str) -> String {
    match target {
        OriginalTarget::File { path } => path.to_string_lossy().into_owned(),
        _ => shown.to_owned(),
    }
}

pub(crate) fn supported(cx: &ClientUi) -> bool {
    crate::save_file::supported(cx)
        || cx
            .global::<ClientAttachment>()
            .host()
            .supports_image_saving()
}

pub(crate) fn save(image: SavableImage, title: &str, window: &mut Surface, cx: &mut ClientUi) {
    let title = match &image {
        SavableImage::Original { target, .. } => original_title(target, title),
        SavableImage::Remote(_) | SavableImage::Drawn(_) => title.to_owned(),
    };
    let encoded = image.encoded(cx);
    window
        .spawn(cx, async move |cx| {
            let bytes = encoded.await;
            let _ = cx.with_surface(|window, cx| deliver(&title, bytes, window, cx));
        })
        .detach();
}

pub(crate) fn copy(image: SavableImage, window: &mut Surface, cx: &mut ClientUi) {
    let encoded = image.encoded(cx);
    let scale = window.scale_factor();
    let paper = cx.theme().background;
    window
        .spawn(cx, async move |cx| {
            let copied = async {
                let bytes = encoded.await?;
                crate::session::blocking(move || clipboard_png(bytes, scale, paper)).await
            }
            .await;
            let _ = cx.with_surface(|window, cx| match copied {
                Ok(png) => cx.copy_png(png, |ok, window, cx| {
                    if !ok {
                        window.notify_error(
                            tr!(
                                "errors.copy_image",
                                error = tr!("errors.clipboard_unavailable")
                            ),
                            cx,
                        );
                    }
                }),
                Err(error) => window.notify_error(tr!("errors.copy_image", error = error), cx),
            });
        })
        .detach();
}

fn clipboard_png(bytes: Vec<u8>, scale: f32, paper: fuju::Color) -> Result<Vec<u8>, String> {
    use image::ImageDecoder as _;
    match image::guess_format(&bytes) {
        Ok(image::ImageFormat::Png) => return Ok(bytes),
        Ok(_) => {}
        Err(_) => return rasterized(&bytes, scale, paper),
    }
    let decoded = || {
        let mut decoder = image::ImageReader::new(std::io::Cursor::new(&bytes))
            .with_guessed_format()?
            .into_decoder()?;
        let orientation = decoder.orientation()?;
        let mut picture = image::DynamicImage::from_decoder(decoder)?;
        picture.apply_orientation(orientation);
        let mut png = std::io::Cursor::new(Vec::new());
        picture.write_to(&mut png, image::ImageFormat::Png)?;
        Ok::<_, image::ImageError>(png.into_inner())
    };
    decoded().map_err(|error| error.to_string())
}

fn rasterized(svg: &[u8], scale: f32, paper: fuju::Color) -> Result<Vec<u8>, String> {
    let (picture, _) = crate::html::raster::rasterize(svg, scale * crate::html::raster::SVG_SCALE)?;
    png(&picture, paper)
}

pub(crate) fn deliver(
    title: &str,
    bytes: Result<Vec<u8>, String>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    match bytes {
        Ok(bytes) => {
            let artifact = artifact(title, bytes);
            let host = cx.global::<ClientAttachment>().host();
            if host.supports_image_saving() {
                to_photos(artifact, host, window, cx);
            } else {
                crate::save_file::save(artifact, window, cx);
            }
        }
        Err(error) => window.notify_error(
            tr!(
                "errors.save_file",
                name = file_name(title, "image"),
                error = error
            ),
            cx,
        ),
    }
}

fn to_photos(
    artifact: Artifact,
    host: Rc<dyn ClientHost>,
    window: &mut Surface,
    cx: &mut ClientUi,
) {
    let name = artifact.suggested_name.clone();
    let picture = (artifact.mime == SVG).then(|| {
        let scale = window.scale_factor();
        let paper = cx.theme().background;
        let title = std::path::Path::new(&name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let svg = artifact.bytes.clone();
        crate::session::blocking(move || {
            let png = rasterized(&svg, scale, paper)?;
            Ok::<_, String>(self::artifact(&title, png))
        })
    });
    window
        .spawn(cx, async move |cx| {
            let saved = async {
                let artifact = match picture {
                    Some(picture) => picture.await?,
                    None => artifact,
                };
                host.save_image(&artifact.suggested_name, &artifact.mime, &artifact.bytes)
                    .await
                    .map_err(|failure| crate::i18n::device_failure(&failure))?;
                Ok::<_, String>(artifact.suggested_name)
            }
            .await;
            let _ = cx.with_surface(|window, cx| match saved {
                Ok(name) => window.push_notification(
                    Notification::success(tr!("image_viewer.saved_to_photos", name = name)),
                    cx,
                ),
                Err(error) => {
                    window.notify_error(tr!("errors.save_file", name = name, error = error), cx)
                }
            });
        })
        .detach();
}

fn artifact(title: &str, bytes: Vec<u8>) -> Artifact {
    let (extension, mime) = match image::guess_format(&bytes) {
        Ok(format) => (format.extensions_str()[0], format.to_mime_type()),
        Err(_) => ("svg", SVG),
    };
    let mut name = file_name(title, "image");
    let named = std::path::Path::new(&name)
        .extension()
        .is_some_and(|own| own == "svg" || image::ImageFormat::from_extension(own).is_some());
    if !named {
        name = format!("{name}.{extension}");
    }
    Artifact {
        suggested_name: name,
        mime: mime.into(),
        bytes,
    }
}

fn png(picture: &crate::scene::Frames, paper: fuju::Color) -> Result<Vec<u8>, String> {
    use image::ImageEncoder as _;
    let image = picture.poster();
    let (width, height) = (image.width, image.height);
    let rgb: Vec<u8> = image
        .pixels
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| {
            let alpha = pixel[3] as f32 / 255.;
            [
                (pixel[0], paper.r),
                (pixel[1], paper.g),
                (pixel[2], paper.b),
            ]
            .map(|(ink, paper)| {
                (ink as f32 * alpha + f32::from(paper) * (1. - alpha)).round() as u8
            })
        })
        .collect();
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}
