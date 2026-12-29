use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ContentBlock, Implementation, ProtocolVersion, ServerCapabilities, ServerConfig,
};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use serde::Deserialize;
use std::sync::Arc;
use std::time::Duration;
use tcode_protocol::PreviewPart;
use tokio_util::sync::CancellationToken;

use crate::{Broker, PREVIEW_PRESETS, PreviewOp, PreviewReply};

/// Optional-URL argument for `preview_open`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct OpenParams {
    /// Omit for the user's home page if set, else the current page.
    #[serde(default)]
    pub url: Option<String>,
}

/// Required-URL argument for `preview_navigate`.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct NavigateParams {
    /// Absolute URL or `localhost:PORT`.
    pub url: String,
}

/// A JavaScript expression to evaluate in the page.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct EvaluateParams {
    /// A JS expression; its value is returned (must be JSON-serializable). A promise is awaited.
    pub js: String,
    /// How long to await a promise (default 15000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

/// What to outline; the whole page by default.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
pub struct SnapshotParams {
    /// Only this element and what is in it.
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
    /// Instead of ref; the first match is used.
    #[serde(default)]
    pub selector: Option<String>,
    /// First line to return, to continue an outline that was cut.
    #[serde(default)]
    pub from: Option<u32>,
}

/// The element to act on.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ClickParams {
    /// The element's ref from preview_snapshot, such as `e7`.
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
    /// Instead of ref; the first match is used.
    #[serde(default)]
    pub selector: Option<String>,
}

/// The field to type into, and the text.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct TypeParams {
    /// The field's ref from preview_snapshot, such as `e7`.
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
    /// Instead of ref; the first match is used.
    #[serde(default)]
    pub selector: Option<String>,
    /// Text to set as the field's value.
    pub text: String,
}

/// Fixed-canvas dimensions or a named device preset.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct ResizeParams {
    /// `fill` (whole panel) or `fixed` (device-sized).
    pub mode: String,
    /// CSS pixels.
    #[serde(default)]
    pub width: Option<u32>,
    /// CSS pixels.
    #[serde(default)]
    pub height: Option<u32>,
    /// Instead of width and height.
    #[serde(default)]
    pub preset: Option<String>,
    /// `portrait` (default) or `landscape`.
    #[serde(default)]
    pub orientation: Option<String>,
}

/// A key and optional modifier keys to dispatch.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
pub struct PressParams {
    /// A `KeyboardEvent.key` value such as `Enter`, `Escape`, `Tab`, `a`, or `F5`.
    pub key: String,
    /// Zero or more of `Alt`, `Control`, `Meta`, and `Shift`.
    #[serde(default)]
    pub modifiers: Vec<String>,
}

/// Relative scrolling parameters.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScrollParams {
    /// CSS pixels.
    #[serde(default)]
    pub delta_x: Option<f64>,
    /// CSS pixels.
    #[serde(default)]
    pub delta_y: Option<f64>,
    /// Container ref from preview_snapshot. Omit both ref and selector to scroll the window.
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
    /// A container's CSS selector.
    #[serde(default)]
    pub selector: Option<String>,
}

/// What to capture.
#[derive(Debug, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct ScreenshotParams {
    /// An element's ref from preview_snapshot, to capture only it.
    #[serde(default, rename = "ref")]
    pub reference: Option<String>,
    /// The whole document. Refused on macOS, iOS and Android.
    #[serde(default)]
    pub full_page: Option<bool>,
}

/// Page conditions to poll until all are satisfied, or a plain delay.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "camelCase")]
pub struct WaitForParams {
    /// CSS selector that must match an element.
    #[serde(default)]
    pub selector: Option<String>,
    /// Substring that must appear in the document text.
    #[serde(default)]
    pub text: Option<String>,
    /// Substring that must appear in the current URL.
    #[serde(default)]
    pub url_includes: Option<String>,
    /// Instead of a condition: just wait this long, then return the status.
    #[serde(default)]
    pub delay_ms: Option<u64>,
    /// Maximum wait in milliseconds (default 15000).
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

fn resize_op(params: ResizeParams) -> Result<PreviewOp, String> {
    let landscape = match params.orientation.as_deref().unwrap_or("portrait") {
        "portrait" => false,
        "landscape" => true,
        other => {
            return Err(format!(
                "invalid orientation {other:?}; use portrait or landscape"
            ));
        }
    };
    match params.mode.as_str() {
        "fill" => Ok(PreviewOp::Resize {
            width: None,
            height: None,
        }),
        "fixed" => {
            let (mut width, mut height) = if let Some(preset) = params.preset {
                if params.width.is_some() || params.height.is_some() {
                    return Err(
                        "preset is an alternative to width and height; provide only one".into(),
                    );
                }
                PREVIEW_PRESETS
                    .iter()
                    .find(|(id, _, _)| *id == preset)
                    .map(|(_, width, height)| (*width, *height))
                    .ok_or_else(|| format!("unknown preview preset {preset:?}"))?
            } else {
                params.width.zip(params.height).ok_or_else(|| {
                    "fixed mode requires width and height, or a preset".to_string()
                })?
            };
            if landscape {
                std::mem::swap(&mut width, &mut height);
            }
            Ok(PreviewOp::Resize {
                width: Some(width),
                height: Some(height),
            })
        }
        other => Err(format!("invalid mode {other:?}; use fill or fixed")),
    }
}

const EVALUATED_BYTES: usize = 25_000;

fn evaluated_text(value: &serde_json::Value) -> String {
    let whole = value.to_string();
    if whole.len() <= EVALUATED_BYTES {
        return whole;
    }
    if let Some(text) = value.as_str() {
        let mut bytes = 2;
        let mut units = 0;
        let mut end = 0;
        for (at, ch) in text.char_indices() {
            bytes += serde_json::Value::from(ch.to_string()).to_string().len() - 2;
            if bytes > EVALUATED_BYTES {
                break;
            }
            units += ch.len_utf16();
            end = at + ch.len_utf8();
        }
        return format!(
            "{}\n[the first {units} of {} characters; return its .slice({units}) for the rest]",
            serde_json::Value::from(&text[..end]),
            text.encode_utf16().count(),
        );
    }
    let shown = &whole[..whole.floor_char_boundary(EVALUATED_BYTES)];
    format!(
        "{shown}\n[the first {} of {} bytes of JSON; return fewer fields or a slice for the rest]",
        shown.len(),
        whole.len(),
    )
}

fn tool_error(message: impl Into<String>) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message.into())])
}

#[derive(Clone)]
pub struct PreviewTools {
    broker: Broker,
    session_id: String,
    tool_router: ToolRouter<Self>,
}

#[tool_router]
impl PreviewTools {
    pub fn new(broker: Broker, session_id: String) -> Self {
        Self {
            broker,
            session_id,
            tool_router: Self::tool_router(),
        }
    }

    #[tool(
        description = "Open the Tcode preview browser, optionally at a URL. Do not switch to Chrome, Playwright or another browser because the preview is closed or a first call fails; only when preview_open explicitly reports unsupported or unavailable."
    )]
    async fn preview_open(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<OpenParams>,
    ) -> CallToolResult {
        self.run(&ct, PreviewOp::Open { url: params.url }).await
    }

    #[tool(
        description = "Navigate the preview; returns the title, the URL when it led elsewhere, and `loading` if it is still loading."
    )]
    async fn preview_navigate(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<NavigateParams>,
    ) -> CallToolResult {
        self.run(&ct, PreviewOp::Navigate { url: params.url }).await
    }

    #[tool(
        description = "Report the preview browser's current URL, title, and loading state; call this first for browser work. If no automation-capable preview is attached, call preview_open. Includes load_error on failure, plus console counts and recent errors since navigation, and a non-default canvas, renderer or user action."
    )]
    async fn preview_status(&self, ct: CancellationToken) -> CallToolResult {
        self.run(&ct, PreviewOp::Status).await
    }

    #[tool(description = "Evaluate JavaScript in the preview page.")]
    async fn preview_evaluate(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<EvaluateParams>,
    ) -> CallToolResult {
        let op = PreviewOp::Evaluate {
            js: params.js,
            timeout_ms: params.timeout_ms.map(|ms| ms.min(i32::MAX as u64)),
        };
        match self.ask(&ct, op, None).await {
            Ok(PreviewReply::Json(value)) => {
                CallToolResult::success(vec![ContentBlock::text(evaluated_text(&value))])
            }
            reply => answer(reply),
        }
    }

    #[tool(
        description = "Click an element by ref or CSS selector; returns what it hit and what changed."
    )]
    async fn preview_click(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<ClickParams>,
    ) -> CallToolResult {
        self.run(
            &ct,
            PreviewOp::Click {
                selector: params.selector,
                r#ref: params.reference,
            },
        )
        .await
    }

    #[tool(
        description = "Set a field's text by ref or CSS selector; returns what changed besides."
    )]
    async fn preview_type(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<TypeParams>,
    ) -> CallToolResult {
        self.run(
            &ct,
            PreviewOp::Type {
                selector: params.selector,
                r#ref: params.reference,
                text: params.text,
            },
        )
        .await
    }

    #[tool(
        description = "Resize the preview canvas, at most to the panel's size. Fixed mode takes width and height, or one preset: iphone-se, iphone-xr, iphone-12-pro, iphone-14-pro-max, pixel-7, galaxy-s20-ultra, ipad-mini, ipad-air, ipad-pro-12-9, surface-pro-7."
    )]
    async fn preview_resize(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<ResizeParams>,
    ) -> CallToolResult {
        let from_preset = params.preset.is_some();
        let op = match resize_op(params) {
            Ok(op) => op,
            Err(message) => return tool_error(message),
        };
        let size = match &op {
            PreviewOp::Resize {
                width: Some(width),
                height: Some(height),
            } if from_preset => format!("{width}x{height}"),
            _ => "resized".to_owned(),
        };
        match self.ask(&ct, op, None).await {
            Ok(_) => CallToolResult::success(vec![ContentBlock::text(size)]),
            reply => answer(reply),
        }
    }

    #[tool(description = "Press a key in the preview page; returns what changed.")]
    async fn preview_press(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<PressParams>,
    ) -> CallToolResult {
        if let Some(modifier) = params
            .modifiers
            .iter()
            .find(|modifier| !matches!(modifier.as_str(), "Alt" | "Control" | "Meta" | "Shift"))
        {
            return tool_error(format!(
                "invalid modifier {modifier:?}; use Alt, Control, Meta, or Shift"
            ));
        }
        self.run(
            &ct,
            PreviewOp::Press {
                key: params.key,
                modifiers: params.modifiers,
            },
        )
        .await
    }

    #[tool(description = "Scroll the preview window, or a container by ref or CSS selector.")]
    async fn preview_scroll(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<ScrollParams>,
    ) -> CallToolResult {
        if params.delta_x.is_none() && params.delta_y.is_none() {
            return tool_error("preview_scroll requires deltaX or deltaY");
        }
        self.run(
            &ct,
            PreviewOp::Scroll {
                delta_x: params.delta_x.unwrap_or(0.0),
                delta_y: params.delta_y.unwrap_or(0.0),
                selector: params.selector,
                r#ref: params.reference,
            },
        )
        .await
    }

    #[tool(
        description = "Wait until every given condition holds, across navigations, or for delayMs; ends early when a load fails."
    )]
    async fn preview_wait_for(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<WaitForParams>,
    ) -> CallToolResult {
        let conditional =
            params.selector.is_some() || params.text.is_some() || params.url_includes.is_some();
        match (params.delay_ms, conditional) {
            (Some(_), true) => return tool_error("give delayMs or conditions, not both"),
            (None, false) => {
                return tool_error(
                    "preview_wait_for requires selector, text, urlIncludes, or delayMs",
                );
            }
            (Some(delay), false) => {
                let delay = Duration::from_millis(delay.min(i32::MAX as u64));
                if ct
                    .run_until_cancelled(tokio::time::sleep(delay))
                    .await
                    .is_none()
                {
                    return tool_error("cancelled");
                }
                return self.run(&ct, PreviewOp::Status).await;
            }
            (None, true) => {}
        }
        let timeout_ms = params.timeout_ms.unwrap_or(15_000).min(i32::MAX as u64);
        self.run(
            &ct,
            PreviewOp::WaitFor {
                selector: params.selector,
                text: params.text,
                url_includes: params.url_includes,
                timeout_ms,
            },
        )
        .await
    }

    #[tool(
        description = "Snapshot the preview page, or one element of it, as an accessibility outline: one line per element, `@e7 button \"Save\"`, with its value and state; same-origin frames and open shadow roots inline. Act on elements by their ref (`e7`); what cannot be acted on has none. Refs last for the document; after the user acts on the page, take a new snapshot."
    )]
    async fn preview_snapshot(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<SnapshotParams>,
    ) -> CallToolResult {
        let part = PreviewPart {
            r#ref: params.reference,
            selector: params.selector,
            from: params.from,
        };
        let part = (part != PreviewPart::default()).then_some(part);
        answer(self.ask(&ct, PreviewOp::Snapshot, part).await)
    }

    #[tool(description = "Capture a PNG of the preview page: by default what is on screen.")]
    async fn preview_screenshot(
        &self,
        ct: CancellationToken,
        Parameters(params): Parameters<ScreenshotParams>,
    ) -> CallToolResult {
        let full_page = params.full_page.unwrap_or(false);
        if full_page && params.reference.is_some() {
            return tool_error("give a ref or fullPage, not both");
        }
        self.run(
            &ct,
            PreviewOp::Screenshot {
                r#ref: params.reference,
                full_page,
            },
        )
        .await
    }

    async fn run(&self, ct: &CancellationToken, op: PreviewOp) -> CallToolResult {
        answer(self.ask(ct, op, None).await)
    }

    async fn ask(
        &self,
        ct: &CancellationToken,
        op: PreviewOp,
        part: Option<PreviewPart>,
    ) -> Result<PreviewReply, String> {
        ct.run_until_cancelled(self.broker.invoke(|reply| crate::BrokerRequest {
            session_id: self.session_id.clone(),
            op,
            part,
            reply,
        }))
        .await
        .unwrap_or_else(|| Err("cancelled".into()))
    }
}

fn answer(reply: Result<PreviewReply, String>) -> CallToolResult {
    match reply {
        Ok(PreviewReply::Json(value)) => {
            CallToolResult::success(vec![ContentBlock::text(value.to_string())])
        }
        Ok(PreviewReply::Image { mime, data_base64 }) => {
            CallToolResult::success(vec![ContentBlock::image(data_base64, mime)])
        }
        Err(message) => tool_error(message),
    }
}

pub fn tool_descriptions() -> Vec<(String, String)> {
    PreviewTools::tool_router()
        .list_all()
        .into_iter()
        .map(|tool| {
            (
                tool.name.into_owned(),
                tool.description.unwrap_or_default().into_owned(),
            )
        })
        .collect()
}

pub const INSTRUCTIONS: &str = "Drive Tcode's embedded preview browser: open URLs, inspect, automate and screenshot pages. For browser work, call preview_status first and preview_open when no automation-capable preview is attached; use another browser only if preview_open explicitly reports unsupported or unavailable.";

#[tool_handler(router = self.tool_router)]
impl ServerHandler for PreviewTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_protocol_version(ProtocolVersion::LATEST)
            .with_server_info(Implementation::new(
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }
}

pub type Service = StreamableHttpService<PreviewTools, LocalSessionManager>;

pub fn service(broker: Broker, session_id: String) -> Service {
    StreamableHttpService::new(
        move || Ok(PreviewTools::new(broker.clone(), session_id.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn broker() -> (Broker, async_channel::Receiver<crate::BrokerRequest>) {
        let (tx, rx) = async_channel::unbounded::<crate::BrokerRequest>();
        let broker = Broker::new(
            tx,
            mcp_host::BrokerErrors {
                unavailable: "preview UI is not available",
                dropped: "preview UI dropped the request",
            },
        );
        (broker, rx)
    }

    #[tokio::test]
    async fn tools_preserve_session_and_map_replies_and_disconnects() {
        let (broker, rx) = broker();
        let resolver = tokio::spawn(async move {
            for (op, reply) in [
                (
                    PreviewOp::Status,
                    PreviewReply::Json(serde_json::json!({"url":"https://x/"})),
                ),
                (
                    PreviewOp::Screenshot {
                        r#ref: None,
                        full_page: false,
                    },
                    PreviewReply::Image {
                        mime: "image/png".into(),
                        data_base64: "AAA".into(),
                    },
                ),
            ] {
                let request = rx.recv().await.unwrap();
                assert_eq!(request.session_id, "session-a");
                assert_eq!(request.op, op);
                request.reply.send(Ok(reply)).await.unwrap();
            }
        });
        let tools = PreviewTools::new(broker, "session-a".into());
        let status = tools.preview_status(CancellationToken::new()).await;
        assert_eq!(status.is_error, Some(false));
        assert!(
            matches!(status.content.as_slice(), [ContentBlock::Text(text)]
            if serde_json::from_str::<serde_json::Value>(&text.text).unwrap() == serde_json::json!({"url":"https://x/"}))
        );
        let shot = tools
            .preview_screenshot(
                CancellationToken::new(),
                Parameters(ScreenshotParams::default()),
            )
            .await;
        assert_eq!(shot.is_error, Some(false));
        assert!(
            matches!(shot.content.as_slice(), [ContentBlock::Image(image)]
            if image.mime_type == "image/png" && image.data == "AAA")
        );
        resolver.await.unwrap();
        let disconnected = tools.preview_status(CancellationToken::new()).await;
        assert_eq!(disconnected.is_error, Some(true));
        assert!(
            matches!(disconnected.content.as_slice(), [ContentBlock::Text(text)] if text.text == "preview UI is not available")
        );
    }

    fn text(result: &CallToolResult) -> &str {
        match result.content.as_slice() {
            [ContentBlock::Text(text)] => &text.text,
            other => panic!("expected one text, got {other:?}"),
        }
    }

    #[test]
    fn a_long_evaluated_string_says_where_the_rest_starts() {
        let value: String = "a\"\n😀".chars().cycle().take(60_000).collect();
        let shown = evaluated_text(&value.clone().into());
        let (json, note) = shown.rsplit_once('\n').unwrap();
        assert!(json.len() <= EVALUATED_BYTES);
        let head: String = serde_json::from_str(json).unwrap();
        let next: usize = note
            .split_once(".slice(")
            .and_then(|(_, rest)| rest.split_once(')'))
            .unwrap()
            .0
            .parse()
            .unwrap();
        let rest: Vec<u16> = value.encode_utf16().skip(next).collect();
        assert_eq!(head + &String::from_utf16(&rest).unwrap(), value);
    }

    #[test]
    fn a_long_evaluated_structure_says_how_much_was_left_out() {
        let value = serde_json::json!(vec!["é"; 20_000]);
        let whole = value.to_string();
        let shown = evaluated_text(&value);
        let (json, note) = shown.rsplit_once('\n').unwrap();
        assert!(whole.starts_with(json) && json.len() <= EVALUATED_BYTES);
        assert!(note.contains(&format!("{} of {} bytes", json.len(), whole.len())));
    }

    #[tokio::test(start_paused = true)]
    async fn a_plain_delay_waits_it_out_and_returns_the_status() {
        let (broker, rx) = broker();
        let tools = PreviewTools::new(broker, "session-a".into());
        let started = tokio::time::Instant::now();
        let page = tokio::spawn(async move {
            let request = rx.recv().await.unwrap();
            assert_eq!(request.op, PreviewOp::Status);
            let status = serde_json::json!({"url": "https://x/"});
            request
                .reply
                .send(Ok(PreviewReply::Json(status)))
                .await
                .unwrap();
            started.elapsed()
        });
        let params = serde_json::from_value(serde_json::json!({"delayMs": 2000})).unwrap();
        let waited = tools
            .preview_wait_for(CancellationToken::new(), Parameters(params))
            .await;
        assert_eq!(waited.is_error, Some(false));
        assert_eq!(text(&waited), r#"{"url":"https://x/"}"#);
        assert!(page.await.unwrap() >= Duration::from_secs(2));
    }

    #[tokio::test]
    async fn a_part_is_asked_beside_the_snapshot_an_older_client_still_reads() {
        let (broker, rx) = broker();
        let page = tokio::spawn(async move {
            let request = rx.recv().await.unwrap();
            let _ = request
                .reply
                .send(Ok(PreviewReply::Json(serde_json::json!({}))))
                .await;
            (
                serde_json::to_value(request.op).unwrap(),
                serde_json::to_value(request.part).unwrap(),
            )
        });
        let tools = PreviewTools::new(broker, "session-a".into());
        let params = serde_json::json!({"ref": "e7", "from": 40});
        tools
            .preview_snapshot(
                CancellationToken::new(),
                Parameters(serde_json::from_value(params.clone()).unwrap()),
            )
            .await;
        assert_eq!(page.await.unwrap(), ("Snapshot".into(), params));
    }
}
