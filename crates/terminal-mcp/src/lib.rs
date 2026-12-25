use mcp_host::Offered;

mod params;
mod tools;

pub use tools::{INSTRUCTIONS, tool_descriptions};

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum TerminalOp {
    List,
    Open,
    Run {
        command: String,
        label: Option<String>,
        deadline: Option<u32>,
    },
    Type {
        terminal: u64,
        text: String,
    },
    Read {
        terminal: u64,
        lines: Option<u32>,
        skip: Option<u32>,
    },
    Close {
        terminal: u64,
    },
}

impl TerminalOp {
    pub fn tool_name(&self) -> &'static str {
        match self {
            Self::List => "terminal_list",
            Self::Open => "terminal_open",
            Self::Run { .. } => "terminal_run",
            Self::Type { .. } => "terminal_type",
            Self::Read { .. } => "terminal_read",
            Self::Close { .. } => "terminal_close",
        }
    }
}

#[derive(Debug)]
pub struct Request {
    pub thread_id: String,
    pub op: TerminalOp,
    pub reply: async_channel::Sender<Result<String, String>>,
}

type Broker = mcp_host::Broker<Request>;
pub type TokenRegistry = mcp_host::TokenRegistry<tools::Service>;

pub struct TerminalMcpServer {
    pub url: String,
    pub tokens: TokenRegistry,
    pub requests: async_channel::Receiver<Request>,
    pub offered: Offered,
}

pub fn start(host: &mut mcp_host::Host) -> TerminalMcpServer {
    let url = host.url("/terminal");
    let (sender, requests) = async_channel::unbounded();
    let broker = Broker::new(
        sender,
        mcp_host::BrokerErrors {
            unavailable: "tcode terminal is not available",
            dropped: "tcode terminal dropped the request",
        },
    );
    let offered = Offered::new(true);
    let tokens = TokenRegistry::new({
        let offered = offered.clone();
        move |thread_id| tools::service(broker.clone(), thread_id, offered.clone())
    });
    host.mount(mcp_host::route("/terminal", &tokens));
    log::info!("terminal-mcp: serving at {url}");
    TerminalMcpServer {
        url,
        tokens,
        requests,
        offered,
    }
}
