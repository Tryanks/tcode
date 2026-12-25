use std::sync::Arc;

use mcp_host::Offered;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::tool::ToolCallContext;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolRequestParams, CallToolResponse, CallToolResult, ContentBlock, Implementation,
    ServerCapabilities, ServerConfig,
};
use rmcp::service::RequestContext;
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ErrorData, RoleServer, ServerHandler, tool, tool_handler, tool_router};
use tokio_util::sync::CancellationToken;

use crate::params::{CloseParams, ReadParams, RunParams, TypeParams};
use crate::{Broker, Request, TerminalOp};

pub const INSTRUCTIONS: &str = "tcode_terminal gives you the terminals in this thread's panel in Tcode: the ones the user sees and types into. A terminal you open and a command you run appear there as tabs the user can watch, type into, restart and close, and what you run and type is shown in the thread. terminal_run starts one command in a tab of its own and returns at once; when the command ends, Tcode sends this thread a message unless you closed the terminal yourself, so you can go on with other work or end your turn meanwhile. terminal_open starts a shell that you drive with terminal_type and terminal_read. These terminals run on the host as the user, outside your harness's sandbox; what a call may do without asking is your harness's permission mode to decide. A thread holds at most six terminals, the user's included: close the ones you are done with using terminal_close. If you are a subagent running inside another thread, the terminals and the message about a command's end belong to that thread.";

pub const TURNED_OFF: &str = "tcode_terminal is turned off in Tcode's settings";

#[derive(Clone)]
pub struct TerminalTools {
    broker: Broker,
    thread_id: String,
    offered: Offered,
}

impl TerminalTools {
    fn listed(&self) -> ToolRouter<Self> {
        if self.offered.get() {
            Self::tool_router()
        } else {
            ToolRouter::new()
        }
    }

    async fn call(&self, ct: &CancellationToken, op: TerminalOp) -> CallToolResult {
        let refused = |reason: String| CallToolResult::error(vec![ContentBlock::text(reason)]);
        if !self.offered.get() {
            return refused(TURNED_OFF.into());
        }
        let answer = ct.run_until_cancelled(self.broker.invoke(|reply| Request {
            thread_id: self.thread_id.clone(),
            op,
            reply,
        }));
        match answer.await {
            Some(Ok(text)) => CallToolResult::success(vec![ContentBlock::text(text)]),
            Some(Err(reason)) => refused(reason),
            None => refused("cancelled".into()),
        }
    }
}

#[tool_router]
impl TerminalTools {
    #[tool(
        description = "The terminals in this thread's panel: each one's id, title, state (shell, running or exited), its exit code once it has one, the command it was started with, and whether a model started it. Reads only."
    )]
    async fn terminal_list(&self, ct: CancellationToken) -> CallToolResult {
        self.call(&ct, TerminalOp::List).await
    }

    #[tool(
        description = "Open a shell in a new tab of this thread's panel and return its id. It is the shell a new terminal tab gets ($SHELL as a login shell; on Windows %COMSPEC%, or PowerShell where COMSPEC is unset), started in the thread's working directory, on the host and outside your harness's sandbox. Drive it with terminal_type and terminal_read, and close it with terminal_close when you are done."
    )]
    async fn terminal_open(&self, ct: CancellationToken) -> CallToolResult {
        self.call(&ct, TerminalOp::Open).await
    }

    #[tool(
        description = "Run one command in a new tab of this thread's panel and return at once with the terminal's id. The command is passed to the user's shell started as an interactive login shell ($SHELL -l -i -c; on Windows %COMSPEC% /c, or PowerShell where COMSPEC is unset), so it gets the environment a terminal tab gets, in the thread's working directory, on the host and outside your harness's sandbox. When the command ends, Tcode sends this thread a message that says how: its exit code, or that the user closed, stopped or restarted it. No message comes if you close the terminal yourself, if the user removes the message before it is delivered, or if Tcode itself is closed, which ends the command; terminal_list shows the state at any time. The message carries no output: read it with terminal_read while the tab exists. The tab is gone once you or the user close it or Tcode is closed, and a restart by the user replaces what it printed. Close it with terminal_close once you have read what you need."
    )]
    async fn terminal_run(
        &self,
        ct: CancellationToken,
        Parameters(p): Parameters<RunParams>,
    ) -> CallToolResult {
        self.call(&ct, TerminalOp::Run { command: p.command }).await
    }

    #[tool(
        description = "Type text into a terminal of this thread, exactly as given; nothing is added. End a line with \\r to press Enter; a control key is its byte (Ctrl-C is \\u0003). The text reaches a live program on the host, outside your harness's sandbox, and is shown to the user in the thread. Returns once the text is sent; read what follows with terminal_read."
    )]
    async fn terminal_type(
        &self,
        ct: CancellationToken,
        Parameters(p): Parameters<TypeParams>,
    ) -> CallToolResult {
        self.call(
            &ct,
            TerminalOp::Type {
                terminal: p.terminal,
                text: p.text,
            },
        )
        .await
    }

    #[tool(
        description = "The end of what a terminal holds: its kept scrollback, then its screen, as text. Lines are as the terminal wrapped them at its width, so one long line arrives as several. Returns the last `lines` lines, or as many as fit when you omit it, cut at a line start to this server's response budget. `earlier_lines` says how many lines before these the terminal still holds; pass `skip` to leave out that many lines at the end and read the ones before. `lost_lines` counts output that scrolled out: a terminal keeps its last 1,000 scrolled lines and older output is gone. Also returns the state and, once the program has exited, its exit code. Secrets Tcode recognises are replaced and counted. A terminal of another thread is read only where tcode_control is on for you and that thread is open to you. Reads only."
    )]
    async fn terminal_read(
        &self,
        ct: CancellationToken,
        Parameters(p): Parameters<ReadParams>,
    ) -> CallToolResult {
        self.call(
            &ct,
            TerminalOp::Read {
                terminal: p.terminal,
                lines: p.lines,
                skip: p.skip,
            },
        )
        .await
    }

    #[tool(
        description = "Close a terminal that a model started in this thread. Its program is ended, and its tab and everything it printed are gone. Closing a command started with terminal_run before it ends sends no message. A terminal the user opened is theirs to close."
    )]
    async fn terminal_close(
        &self,
        ct: CancellationToken,
        Parameters(p): Parameters<CloseParams>,
    ) -> CallToolResult {
        self.call(
            &ct,
            TerminalOp::Close {
                terminal: p.terminal,
            },
        )
        .await
    }
}

pub fn tool_descriptions() -> Vec<(String, String)> {
    TerminalTools::tool_router()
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

#[tool_handler(router = self.listed())]
impl ServerHandler for TerminalTools {
    async fn call_tool(
        &self,
        request: CallToolRequestParams,
        context: RequestContext<RoleServer>,
    ) -> Result<CallToolResponse, ErrorData> {
        Self::tool_router()
            .call(ToolCallContext::new(self, request, context))
            .await
    }

    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::from_build_env())
            .with_instructions(INSTRUCTIONS)
    }
}

pub type Service = StreamableHttpService<TerminalTools, LocalSessionManager>;

pub fn service(broker: Broker, thread_id: String, offered: Offered) -> Service {
    StreamableHttpService::new(
        move || {
            Ok(TerminalTools {
                broker: broker.clone(),
                thread_id: thread_id.clone(),
                offered: offered.clone(),
            })
        },
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    )
}
