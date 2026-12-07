use crate::JsonValueExt as _;
use base64::Engine as _;
use serde_json::Value;

use crate::Attachment;

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ToolOutput {
    pub text: String,
    pub images: Vec<Attachment>,
}

impl ToolOutput {
    pub fn from_content(content: &Value) -> Self {
        let mut output = Self::default();
        match content {
            Value::Null => {}
            Value::String(text) => output.text.clone_from(text),
            Value::Array(blocks) => {
                let mut parts = Vec::new();
                for block in blocks {
                    match block_part(block) {
                        Part::Text(text) => parts.push(text),
                        Part::Image(image) => output.images.push(image),
                    }
                }
                output.text = parts.join("\n");
            }
            Value::Object(result) if result.get("content").is_some_and(Value::is_array) => {
                output = Self::from_content(&result["content"]);
                if let Some(structured) = result
                    .get("structuredContent")
                    .filter(|value| !value.is_null())
                    && !output.text.lines().any(|line| {
                        serde_json::from_str::<Value>(line).is_ok_and(|text| &text == structured)
                    })
                    && serde_json::from_str::<Value>(&output.text).ok().as_ref() != Some(structured)
                {
                    if !output.text.is_empty() {
                        output.text.push('\n');
                    }
                    output.text.push_str(&structured.to_string());
                }
            }
            other => output.text = other.to_string(),
        }
        output
    }
}

enum Part {
    Text(String),
    Image(Attachment),
}

fn block_part(block: &Value) -> Part {
    let text = |key: &str| block.get(key).and_then(Value::as_str).map(str::to_owned);
    let kind = block.str_at("type");
    let part = match kind {
        Some("text" | "input_text" | "inputText" | "output_text") => text("text").map(Part::Text),
        Some("input_image") => text("image_url")
            .and_then(|url| data_url(&url))
            .map(Part::Image),
        Some("inputImage") => text("imageUrl")
            .and_then(|url| data_url(&url))
            .map(Part::Image),
        Some("file") => text("uri").and_then(|uri| data_url(&uri)).map(Part::Image),
        Some("image") => {
            let source = block.get("source").unwrap_or(block);
            let declared = source
                .get("mimeType")
                .or_else(|| source.get("media_type"))
                .and_then(Value::as_str);
            source
                .str_at("data")
                .and_then(|data| image(declared, data))
                .map(Part::Image)
        }
        _ => block.as_str().map(|text| Part::Text(text.to_owned())),
    };
    part.unwrap_or_else(|| Part::Text(block.to_string()))
}

#[cfg(feature = "process")]
pub(crate) fn plus_diff(content: &str) -> Option<String> {
    (!content.is_empty()).then(|| {
        content
            .lines()
            .map(|line| format!("+{line}"))
            .collect::<Vec<_>>()
            .join("\n")
    })
}

#[cfg(feature = "process")]
pub(crate) fn parse_plan_steps(
    todos: &Value,
    default_empty_task: Option<&str>,
) -> Option<Vec<crate::PlanStep>> {
    let steps = todos
        .as_array()?
        .iter()
        .filter(|todo| default_empty_task.is_none() || todo.is_object())
        .filter_map(|todo| {
            let step = match default_empty_task {
                Some(fallback) => todo
                    .str_at("content")
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .unwrap_or(fallback),
                None => todo.str_at("content")?.trim(),
            };
            let status = match todo.str_at("status") {
                Some("completed") => crate::PlanStepStatus::Completed,
                Some("in_progress") => crate::PlanStepStatus::InProgress,
                _ => crate::PlanStepStatus::Pending,
            };
            Some(crate::PlanStep {
                step: step.to_owned(),
                status,
            })
        })
        .collect();
    Some(steps)
}

pub(crate) fn data_url(url: &str) -> Option<Attachment> {
    let (mime, data) = url.strip_prefix("data:")?.split_once(";base64,")?;
    image(Some(mime), data)
}

pub(crate) fn image(declared: Option<&str>, data: &str) -> Option<Attachment> {
    let media_type = sniff(data).or_else(|| declared.filter(|mime| mime.starts_with("image/")))?;
    (!data.is_empty()).then(|| Attachment {
        media_type: media_type.to_owned(),
        data_base64: data.to_owned(),
        source_path: None,
    })
}

fn sniff(data: &str) -> Option<&'static str> {
    let head = data.get(..16)?;
    let bytes = base64::engine::general_purpose::STANDARD
        .decode(head)
        .ok()?;
    match bytes.as_slice() {
        [0x89, b'P', b'N', b'G', ..] => Some("image/png"),
        [0xFF, 0xD8, 0xFF, ..] => Some("image/jpeg"),
        [b'G', b'I', b'F', b'8', ..] => Some("image/gif"),
        [
            b'R',
            b'I',
            b'F',
            b'F',
            _,
            _,
            _,
            _,
            b'W',
            b'E',
            b'B',
            b'P',
            ..,
        ] => Some("image/webp"),
        _ => None,
    }
}

#[cfg_attr(not(feature = "process"), allow(dead_code))]
pub(crate) fn image_mime_for_extension(path: &std::path::Path) -> &'static str {
    match path.extension().and_then(|ext| ext.to_str()) {
        Some("jpg" | "jpeg") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("gif") => "image/gif",
        _ => "image/png",
    }
}

#[cfg_attr(not(feature = "process"), allow(dead_code))]
pub(crate) fn read_image_file(
    path: &std::path::Path,
    declared_mime: Option<&str>,
    provider: &str,
) -> Option<Attachment> {
    match std::fs::read(path) {
        Ok(bytes) => image(
            declared_mime,
            &base64::engine::general_purpose::STANDARD.encode(bytes),
        ),
        Err(error) => {
            log::warn!(
                "{provider}: could not preserve image read {}: {error}",
                path.display()
            );
            None
        }
    }
}

#[cfg_attr(not(feature = "process"), allow(dead_code))]
pub(crate) fn parse_user_input_options(question: &Value) -> Vec<crate::UserInputOption> {
    question
        .array_at("options")
        .into_iter()
        .flatten()
        .filter_map(|option| {
            Some(crate::UserInputOption {
                label: option.str_at("label")?.to_owned(),
                description: option.str_at("description").unwrap_or_default().to_owned(),
            })
        })
        .collect()
}

#[cfg_attr(not(feature = "process"), allow(dead_code))]
pub(crate) fn value_strings(value: Option<&Value>) -> Vec<String> {
    match value {
        Some(Value::String(text)) => vec![text.clone()],
        Some(Value::Array(items)) => items
            .iter()
            .filter_map(Value::as_str)
            .map(str::to_owned)
            .collect(),
        _ => Vec::new(),
    }
}
