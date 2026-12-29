pub mod page;
mod tools;

pub use tools::{INSTRUCTIONS, tool_descriptions};

pub const PREVIEW_PRESETS: &[(&str, u32, u32)] = &[
    ("iphone-se", 375, 667),
    ("iphone-xr", 414, 896),
    ("iphone-12-pro", 390, 844),
    ("iphone-14-pro-max", 430, 932),
    ("pixel-7", 412, 915),
    ("galaxy-s20-ultra", 412, 915),
    ("ipad-mini", 768, 1024),
    ("ipad-air", 820, 1180),
    ("ipad-pro-12-9", 1024, 1366),
    ("surface-pro-7", 912, 1368),
];

pub use tcode_protocol::{PreviewRequest as PreviewOp, PreviewResponse as PreviewReply};

#[derive(Debug)]
pub struct BrokerRequest {
    pub session_id: String,
    pub op: PreviewOp,
    pub part: Option<tcode_protocol::PreviewPart>,
    pub reply: async_channel::Sender<Result<PreviewReply, String>>,
}

pub type Broker = mcp_host::Broker<BrokerRequest>;
pub type TokenRegistry = mcp_host::TokenRegistry<tools::Service>;

pub struct PreviewMcpServer {
    pub url: String,
    pub tokens: TokenRegistry,
    pub requests: async_channel::Receiver<BrokerRequest>,
}

pub fn start(host: &mut mcp_host::Host) -> PreviewMcpServer {
    let url = host.url("/preview");
    let (req_tx, req_rx) = async_channel::unbounded::<BrokerRequest>();
    let broker = Broker::new(
        req_tx,
        mcp_host::BrokerErrors {
            unavailable: "preview UI is not available",
            dropped: "preview UI dropped the request",
        },
    );
    let tokens = TokenRegistry::new(move |session_id| tools::service(broker.clone(), session_id));
    host.mount(mcp_host::route("/preview", &tokens));

    log::info!("preview-mcp: serving at {url}");
    PreviewMcpServer {
        url,
        tokens,
        requests: req_rx,
    }
}
