use rmcp::{
    ServerHandler,
    handler::server::{router::tool::ToolRouter, wrapper::Parameters},
    model::{CallToolResult, ContentBlock, Implementation, ServerCapabilities, ServerConfig},
    tool, tool_handler, tool_router,
    transport::streamable_http_server::{
        StreamableHttpServerConfig, StreamableHttpService, session::local::LocalSessionManager,
    },
};
use serde::Deserialize;
use std::sync::{Arc, RwLock};
use tokio_util::sync::CancellationToken;

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct Target {
    pub url: Option<String>,
    pub repository: Option<String>,
    pub number: Option<u64>,
    pub host: Option<String>,
}
#[derive(Debug)]
pub enum Operation {
    Link(Target),
    Unlink(Target),
    List,
    Watch(Target),
    Unwatch(Target),
}
pub struct BrokerRequest {
    pub session_id: String,
    pub operation: Operation,
    pub reply: async_channel::Sender<Result<serde_json::Value, String>>,
}
pub type Broker = mcp_host::Broker<BrokerRequest>;
pub type Service = StreamableHttpService<PullRequestTools, LocalSessionManager>;
pub type TokenRegistry = mcp_host::TokenRegistry<Service>;
pub struct PullRequestMcpServer {
    pub url: String,
    pub tokens: TokenRegistry,
    pub requests: async_channel::Receiver<BrokerRequest>,
    pub hosts: HostNames,
}

#[derive(Clone)]
pub struct HostNames(Arc<RwLock<String>>);

impl Default for HostNames {
    fn default() -> Self {
        Self(Arc::new(RwLock::new(tcode_core::pull_request::host_names(
            &tcode_core::pull_request::hosts_in([]),
        ))))
    }
}

impl HostNames {
    pub fn set(&self, names: String) {
        *self.0.write().unwrap() = names;
    }
    pub fn get(&self) -> String {
        self.0.read().unwrap().clone()
    }
}
pub fn start(host: &mut mcp_host::Host) -> PullRequestMcpServer {
    let (sender, requests) = async_channel::unbounded();
    let broker = Broker::new(
        sender,
        mcp_host::BrokerErrors {
            unavailable: "pull request host is unavailable",
            dropped: "pull request host dropped the request",
        },
    );
    let hosts = HostNames::default();
    let named = hosts.clone();
    let tokens = TokenRegistry::new(move |session_id| {
        let broker = broker.clone();
        let hosts = named.get();
        StreamableHttpService::new(
            move || {
                Ok(PullRequestTools::new(
                    broker.clone(),
                    session_id.clone(),
                    &hosts,
                ))
            },
            Arc::new(LocalSessionManager::default()),
            StreamableHttpServerConfig::default(),
        )
    });
    host.mount(mcp_host::route("/pull-requests", &tokens));
    PullRequestMcpServer {
        url: host.url("/pull-requests"),
        tokens,
        requests,
        hosts,
    }
}
#[derive(Clone)]
pub struct PullRequestTools {
    broker: Broker,
    session_id: String,
    tool_router: ToolRouter<Self>,
}
#[tool_router]
impl PullRequestTools {
    fn new(broker: Broker, session_id: String, hosts: &str) -> Self {
        Self {
            broker,
            session_id,
            tool_router: named_router(hosts),
        }
    }
    async fn invoke(&self, ct: &CancellationToken, operation: Operation) -> CallToolResult {
        let reply = ct.run_until_cancelled(self.broker.invoke(|reply| BrokerRequest {
            session_id: self.session_id.clone(),
            operation,
            reply,
        }));
        let Some(reply) = reply.await else {
            return CallToolResult::error(vec![ContentBlock::text("cancelled")]);
        };
        match reply {
            Ok(value) => CallToolResult::success(vec![ContentBlock::text(value.to_string())]),
            Err(error) => CallToolResult::error(vec![ContentBlock::text(error)]),
        }
    }
    #[tool(
        description = "Link every PR you create or work on to this thread, every stack layer included, immediately. Pass a URL or repository plus number. Linking again is safe."
    )]
    async fn link_pull_request(
        &self,
        ct: CancellationToken,
        Parameters(target): Parameters<Target>,
    ) -> CallToolResult {
        self.invoke(&ct, Operation::Link(target)).await
    }
    #[tool(
        description = "Unlink a PR from this thread. A stack layer stays unlinked until you link it again. Pass a URL or repository plus number."
    )]
    async fn unlink_pull_request(
        &self,
        ct: CancellationToken,
        Parameters(target): Parameters<Target>,
    ) -> CallToolResult {
        self.invoke(&ct, Operation::Unlink(target)).await
    }
    #[tool(
        description = "List this thread's visible linked PRs, their source, last known state and stack position. This reads stored state without asking {hosts}."
    )]
    async fn list_thread_pull_requests(&self, ct: CancellationToken) -> CallToolResult {
        self.invoke(&ct, Operation::List).await
    }
    #[tool(
        description = "Watch an open PR for this thread, linking it if needed. Tcode wakes you when a check fails, the required checks pass, someone else comments or reviews, or the branch conflicts with its base, and once when the PR merges or closes, which ends the watch. Use this to monitor or babysit a PR instead of polling, sleeping or running a watcher. Only comments posted or edited after this call wake you, so handle the existing ones first, then end your turn. A wake is news, not a merge decision: check readiness yourself before merging. Before handing the work back to the user, call unwatch_pull_request. A subagent cannot watch: its parent thread owns the PR. Settlement or archive ends monitoring. If the user stops this thread or pauses its monitoring, its watches, including any started while paused, wait until the user resumes or the next turn starts, then catch up."
    )]
    async fn watch_pull_request(
        &self,
        ct: CancellationToken,
        Parameters(target): Parameters<Target>,
    ) -> CallToolResult {
        self.invoke(&ct, Operation::Watch(target)).await
    }
    #[tool(
        description = "Stop watching a PR for this thread. It stays linked. Pass the URL, or repository plus number."
    )]
    async fn unwatch_pull_request(
        &self,
        ct: CancellationToken,
        Parameters(target): Parameters<Target>,
    ) -> CallToolResult {
        self.invoke(&ct, Operation::Unwatch(target)).await
    }
}

fn named_router(hosts: &str) -> ToolRouter<PullRequestTools> {
    let mut router = PullRequestTools::tool_router();
    for route in router.map.values_mut() {
        if let Some(description) = &mut route.attr.description {
            *description = description.replace("{hosts}", hosts).into();
        }
    }
    router
}

pub fn tool_descriptions(hosts: &str) -> Vec<(String, String)> {
    named_router(hosts)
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
pub const INSTRUCTIONS: &str = "Link every PR and every stack layer you create or work on immediately. \
                 List and link missing PRs before finishing. Do not link background mentions. \
                 Report linking failures.";

#[tool_handler(router = self.tool_router)]
impl ServerHandler for PullRequestTools {
    fn get_info(&self) -> ServerConfig {
        ServerConfig::new(ServerCapabilities::builder().enable_tools().build())
            .with_server_info(Implementation::new(
                env!("CARGO_PKG_NAME"),
                env!("CARGO_PKG_VERSION"),
            ))
            .with_instructions(INSTRUCTIONS)
    }
}
