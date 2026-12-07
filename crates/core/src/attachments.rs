use std::path::Path;

pub const MAX_BYTES: u64 = 10 * 1024 * 1024;
/// Longest edge a client keeps when fitting an image before upload, and says
/// so on the attachment when it shrinks one. Anthropic rejects an image over
/// 8000 px on a side, and over 3000 px once a request carries more than 20
/// images, counting those of earlier turns the harness sends again
/// (platform.claude.com, Vision, "Request limits", read 2026-11-11). 2048 is
/// also the most OpenAI's `high` detail reads; Claude reads at most 2576 px
/// and downscales anything larger itself.
pub const MAX_EDGE_PX: u32 = 2048;
pub const DEFAULT_REMOTE_BYTES: u64 = 2 * 1024 * 1024;

pub const MAX_UPLOAD_BYTES: u64 = 256 * 1024 * 1024;
pub const UPLOAD_CHUNK_BYTES: usize = 512 * 1024;

pub fn is_safe_extension(ext: &str) -> bool {
    !ext.is_empty() && ext.bytes().all(|byte| byte.is_ascii_alphanumeric())
}

pub fn mime_from_path(path: &Path) -> String {
    let ext = path
        .extension()
        .and_then(|extension| extension.to_str())
        .map(|extension| extension.to_ascii_lowercase())
        .unwrap_or_default();
    match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "webp" => "image/webp",
        "gif" => "image/gif",
        "svg" => "image/svg+xml",
        "bmp" => "image/bmp",
        "tif" | "tiff" => "image/tiff",
        "pdf" => "application/pdf",
        "mp3" => "audio/mpeg",
        "wav" => "audio/wav",
        "m4a" => "audio/mp4",
        "aac" => "audio/aac",
        "ogg" | "oga" => "audio/ogg",
        "flac" => "audio/flac",
        _ => "application/octet-stream",
    }
    .to_string()
}

pub fn attachment_media_type(path: &Path, bytes: &[u8]) -> String {
    let by_extension = mime_from_path(path);
    if by_extension != "application/octet-stream" {
        return by_extension;
    }
    if bytes.starts_with(b"%PDF-") {
        "application/pdf"
    } else if !bytes.contains(&0) && std::str::from_utf8(bytes).is_ok() {
        "text/plain"
    } else {
        "application/octet-stream"
    }
    .to_string()
}

pub fn is_image_attachment(mime: &str) -> bool {
    matches!(
        mime,
        "image/png" | "image/jpeg" | "image/gif" | "image/webp" | "image/tiff" | "image/bmp"
    )
}

pub fn text_with_file_paths(text: &str, paths: &[String]) -> String {
    let paths = paths.join("\n");
    match (text.is_empty(), paths.is_empty()) {
        (_, true) => text.to_string(),
        (true, false) => paths,
        (false, false) => format!("{text}\n\n{paths}"),
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum AttachError {
    UnsupportedType { name: String },
    TooLarge { name: String },
}

pub fn validate_attachment(name: &str, mime: &str, size: u64) -> Result<(), AttachError> {
    if !is_image_attachment(mime) {
        return Err(AttachError::UnsupportedType {
            name: name.to_string(),
        });
    }
    if size > MAX_BYTES {
        return Err(AttachError::TooLarge {
            name: name.to_string(),
        });
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn attachment_admission_checks_supported_formats_and_the_size_limit() {
        for (name, mime) in [
            ("photo.PNG", "image/png"),
            ("photo.jpg", "image/jpeg"),
            ("photo.jpeg", "image/jpeg"),
            ("animation.gif", "image/gif"),
            ("photo.webp", "image/webp"),
            ("scan.tif", "image/tiff"),
            ("scan.tiff", "image/tiff"),
            ("photo.bmp", "image/bmp"),
        ] {
            assert_eq!(mime_from_path(Path::new(name)), mime, "{name}");
            for size in [0, MAX_BYTES] {
                assert_eq!(validate_attachment(name, mime, size), Ok(()), "{name}");
            }
            assert_eq!(
                validate_attachment(name, mime, MAX_BYTES + 1),
                Err(AttachError::TooLarge { name: name.into() })
            );
        }
        for name in ["drawing.svg", "notes.txt", "no-extension"] {
            assert_eq!(
                validate_attachment(name, &mime_from_path(Path::new(name)), 10),
                Err(AttachError::UnsupportedType { name: name.into() })
            );
        }
    }
}
