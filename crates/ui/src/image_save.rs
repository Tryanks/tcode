use crate::ui_prelude::*;
use std::{rc::Rc, sync::Arc};

use gpui::RenderImage;
use tcode_client::host::ClientHost;
use tcode_protocol::OriginalTarget;

use crate::overlay::Notification;
use crate::remote::ClientAttachment;
use crate::store::{
    Artifact, ImageHost,
    images::{Encoded, HostImages, RemoteImage},
};

const MAX_NAME_BYTES: usize = 200;
const SVG: &str = "image/svg+xml";

#[derive(Clone, PartialEq)]
pub(crate) enum SavableImage {
    Original {
        host: ImageHost,
        target: OriginalTarget,
    },
    Remote(RemoteImage),
    Drawn(Arc<RenderImage>),
}

impl SavableImage {
    pub(crate) fn file(host: ImageHost, path: impl Into<std::path::PathBuf>) -> Self {
        Self::Original {
            host,
            target: OriginalTarget::File { path: path.into() },
        }
    }

    pub(crate) fn encoded(self, cx: &App) -> Encoded {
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
                let paper = cx.theme().background.to_rgb();
                let encoding = cx
                    .background_executor()
                    .spawn(async move { png(&picture, paper) });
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

pub(crate) fn supported(cx: &App) -> bool {
    crate::save_file::supported(cx)
        || cx
            .global::<ClientAttachment>()
            .host()
            .supports_image_saving()
}

pub(crate) fn save(image: SavableImage, title: &str, window: &mut Window, cx: &mut App) {
    let title = match &image {
        SavableImage::Original { target, .. } => original_title(target, title),
        SavableImage::Remote(_) | SavableImage::Drawn(_) => title.to_owned(),
    };
    let encoded = image.encoded(cx);
    window
        .spawn(cx, async move |cx| {
            let bytes = encoded.await;
            let _ = cx.update(|window, cx| deliver(&title, bytes, window, cx));
        })
        .detach();
}

pub(crate) fn deliver(
    title: &str,
    bytes: Result<Vec<u8>, String>,
    window: &mut Window,
    cx: &mut App,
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
            tr!("errors.save_file", name = file_name(title), error = error),
            cx,
        ),
    }
}

fn to_photos(artifact: Artifact, host: Rc<dyn ClientHost>, window: &mut Window, cx: &mut App) {
    let name = artifact.suggested_name.clone();
    let picture = (artifact.mime == SVG).then(|| {
        let (renderer, scale) = (cx.svg_renderer(), window.scale_factor());
        let paper = cx.theme().background.to_rgb();
        let title = std::path::Path::new(&name)
            .file_stem()
            .map(|stem| stem.to_string_lossy().into_owned())
            .unwrap_or_default();
        let svg = artifact.bytes.clone();
        cx.background_executor().spawn(async move {
            let picture = renderer
                .render_single_frame(&svg, scale)
                .map_err(|error| error.to_string())?;
            Ok::<_, String>(self::artifact(&title, png(&picture, paper)?))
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
            let _ = cx.update(|window, cx| match saved {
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
    let mut name = file_name(title);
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

fn file_name(title: &str) -> String {
    let path = match url::Url::parse(title) {
        Ok(url) if url.has_host() => percent_encoding::percent_decode_str(url.path())
            .decode_utf8_lossy()
            .into_owned(),
        _ => title.to_owned(),
    };
    let name: String = path
        .trim()
        .rsplit(['/', '\\'])
        .find(|part| !part.is_empty())
        .unwrap_or("image")
        .chars()
        .map(|c| match c {
            ':' | '*' | '?' | '"' | '<' | '>' | '|' => '_',
            c if c.is_control() => '_',
            c => c,
        })
        .collect();
    name[..name.floor_char_boundary(MAX_NAME_BYTES)].to_owned()
}

fn png(picture: &RenderImage, paper: gpui::Rgba) -> Result<Vec<u8>, String> {
    use image::ImageEncoder as _;
    let size = picture.size(0);
    let (width, height) = (size.width.0 as u32, size.height.0 as u32);
    let bgra = picture.as_bytes(0).unwrap_or_default();
    let rgb: Vec<u8> = bgra
        .as_chunks::<4>()
        .0
        .iter()
        .flat_map(|pixel| {
            let alpha = pixel[3] as f32 / 255.;
            [
                (pixel[2], paper.r),
                (pixel[1], paper.g),
                (pixel[0], paper.b),
            ]
            .map(|(ink, paper)| (ink as f32 * alpha + paper * 255. * (1. - alpha)).round() as u8)
        })
        .collect();
    let mut bytes = Vec::new();
    image::codecs::png::PngEncoder::new(&mut bytes)
        .write_image(&rgb, width, height, image::ExtendedColorType::Rgb8)
        .map_err(|error| error.to_string())?;
    Ok(bytes)
}
