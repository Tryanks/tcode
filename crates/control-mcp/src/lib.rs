use std::collections::HashMap;
use std::sync::{Arc, Mutex};

pub mod params;
mod tools;

pub use params::*;
pub use tools::{instructions, tool_descriptions};

pub const OWN_THREAD: &str = "self";

macro_rules! define_control_ops {
    ($(($var:ident, $name:expr, $params:ty, $target:tt)),* $(,)?) => {
        #[derive(Debug, Clone, PartialEq, Eq)]
        pub enum ControlOp {
            $($var($params),)*
        }

        impl ControlOp {
            pub fn parse(tool: &str, args: serde_json::Value) -> Result<Self, String> {
                $(
                    if tool == $name {
                        return serde_json::from_value(args)
                            .map(Self::$var)
                            .map_err(|error| format!("invalid arguments: {error}"));
                    }
                )*
                Err(format!("unknown tool: {tool}"))
            }

            pub fn args(&self) -> serde_json::Value {
                let args = match self {
                    $(Self::$var(p) => serde_json::to_value(p),)*
                };
                args.expect("tool parameters serialize")
            }

            pub fn tool_name(&self) -> &'static str {
                match self {
                    $(Self::$var(_) => $name,)*
                }
            }

            pub fn answers_per_target(&self) -> bool {
                matches!(
                    self,
                    Self::UpdateThreads(_)
                        | Self::SendMessage(_)
                        | Self::ControlThread(_)
                        | Self::DeleteThreads(_)
                        | Self::NotifyWhen(_)
                )
            }

            pub fn target_thread_ids(&self) -> Vec<&str> {
                match self {
                    $(Self::$var(p) => define_control_ops!(@targets $target p),)*
                }
            }

            pub fn name_caller(&mut self, caller: &str) {
                let ids: Vec<&mut String> = match self {
                    $(Self::$var(p) => define_control_ops!(@caller $target p),)*
                };
                for id in ids {
                    if id == OWN_THREAD {
                        *id = caller.to_owned();
                    }
                }
            }
        }
    };
    (@targets none $p:ident) => {
        {
            let _ = $p;
            Vec::new()
        }
    };
    (@targets single $p:ident) => { vec![$p.thread_id.as_str()] };
    (@targets ids $p:ident) => { $p.thread_ids.iter().map(String::as_str).collect() };
    (@targets changes $p:ident) => { $p.changes.iter().map(|c| c.thread_id.as_str()).collect() };
    (@targets search $p:ident) => { $p.thread_ids.iter().flatten().map(String::as_str).collect() };
    (@targets get_git $p:ident) => { $p.thread_id.iter().map(String::as_str).collect() };
    (@targets read $p:ident) => {
        $p.anchors
            .iter()
            .flatten()
            .map(String::as_str)
            .chain($p.from.as_deref())
            .chain($p.to.as_deref())
            .filter_map(|anchor| parse_anchor(anchor).map(|(thread, _)| thread))
            .chain(
                $p.cursor
                    .as_deref()
                    .and_then(|cursor| cursor.rsplit_once('#'))
                    .map(|(thread, _)| thread),
            )
            .collect()
    };
    (@targets search_item $p:ident) => {
        parse_anchor(&$p.anchor)
            .map(|(thread, _)| vec![thread])
            .unwrap_or_default()
    };
    (@caller none $p:ident) => {
        {
            let _ = $p;
            Vec::new()
        }
    };
    (@caller read $p:ident) => {
        {
            let _ = $p;
            Vec::new()
        }
    };
    (@caller search_item $p:ident) => {
        {
            let _ = $p;
            Vec::new()
        }
    };
    (@caller single $p:ident) => { vec![&mut $p.thread_id] };
    (@caller ids $p:ident) => { $p.thread_ids.iter_mut().collect() };
    (@caller changes $p:ident) => { $p.changes.iter_mut().map(|c| &mut c.thread_id).collect() };
    (@caller search $p:ident) => { $p.thread_ids.iter_mut().flatten().collect() };
    (@caller get_git $p:ident) => { $p.thread_id.iter_mut().collect() };
}

define_control_ops!(
    (ListProjects, "list_projects", ListProjectsParams, none),
    (ListThreads, "list_threads", ListThreadsParams, none),
    (GetThread, "get_thread", GetThreadParams, single),
    (Search, "search", SearchParams, search),
    (Outline, "outline", OutlineParams, single),
    (Read, "read", ReadParams, read),
    (
        SearchInItem,
        "search_in_item",
        SearchInItemParams,
        search_item
    ),
    (FileHistory, "file_history", FileHistoryParams, single),
    (GetGit, "get_git", GetGitParams, get_git),
    (
        GetPullRequest,
        "get_pull_request",
        GetPullRequestParams,
        single
    ),
    (ListProviders, "list_providers", ListProvidersParams, none),
    (GetSettings, "get_settings", GetSettingsParams, none),
    (ReadTerminal, "read_terminal", ReadTerminalParams, none),
    (
        ReviewCandidates,
        "review_candidates",
        ReviewCandidatesParams,
        none
    ),
    (
        UpdateThreads,
        "update_threads",
        UpdateThreadsParams,
        changes
    ),
    (SettleSelf, "settle_self", SettleSelfParams, none),
    (StartThread, "start_thread", StartThreadParams, none),
    (SendMessage, "send_message", SendMessageParams, ids),
    (
        ControlThread,
        "control_thread",
        ControlThreadParams,
        changes
    ),
    (PullRequest, "pull_request", PullRequestParams, single),
    (Git, "git", GitParams, single),
    (CreateProject, "create_project", CreateProjectParams, none),
    (MoveThread, "move_thread", MoveThreadParams, single),
    (NotifyWhen, "notify_when", NotifyWhenParams, ids),
    (CancelNotify, "cancel_notify", CancelNotifyParams, none),
    (RespondInput, "respond_input", RespondInputParams, single),
    (
        RespondApproval,
        "respond_approval",
        RespondApprovalParams,
        single
    ),
    (ReportResult, REPORT_RESULT, ReportResultParams, none),
    (Terminal, "terminal", TerminalParams, single),
    (DeleteThreads, "delete_threads", DeleteThreadsParams, ids),
    (Rewind, "rewind", RewindParams, single),
    (PatchSettings, "patch_settings", PatchSettingsParams, none),
    (SetModelGuide, SET_MODEL_GUIDE, SetModelGuideParams, none),
    (ListMachines, LIST_MACHINES, ListMachinesParams, none),
    (
        StartThreadOnMachine,
        START_THREAD_ON_MACHINE,
        StartThreadOnMachineParams,
        none
    ),
);

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ThreadAccess {
    pub enabled: bool,
    pub subagent: bool,
    pub model_guide: bool,
    pub machines: bool,
}

impl ThreadAccess {
    pub fn none() -> Self {
        Self {
            enabled: false,
            subagent: false,
            model_guide: false,
            machines: false,
        }
    }

    pub fn offers(&self, tool: &str) -> bool {
        self.enabled
            && match tool {
                REPORT_RESULT => self.subagent,
                SET_MODEL_GUIDE => self.model_guide,
                LIST_MACHINES | START_THREAD_ON_MACHINE => self.machines,
                _ => true,
            }
    }
}

const REPORT_RESULT: &str = "report_result";
const SET_MODEL_GUIDE: &str = "set_model_guide";
const LIST_MACHINES: &str = "list_machines";
const START_THREAD_ON_MACHINE: &str = "start_thread_on_machine";

#[derive(Debug)]
pub struct BrokerRequest {
    pub thread_id: String,
    pub op: ControlOp,
    pub machine: Option<String>,
    pub reply: async_channel::Sender<Result<serde_json::Value, String>>,
}

pub type Broker = mcp_host::Broker<BrokerRequest>;
pub type TokenRegistry = mcp_host::TokenRegistry<tools::Service>;

pub type AccessResolver = Arc<dyn Fn(&str) -> Option<ThreadAccess> + Send + Sync>;

pub type ListedTools = Vec<(String, String)>;

#[derive(Clone, Default)]
pub struct AccessSource {
    resolver: Arc<Mutex<Option<AccessResolver>>>,
    offered: Arc<Mutex<HashMap<String, ListedTools>>>,
}

impl AccessSource {
    pub fn set(&self, resolver: AccessResolver) {
        *self.resolver.lock().unwrap() = Some(resolver);
    }

    pub fn resolve(&self, thread_id: &str) -> ThreadAccess {
        let resolver = self.resolver.lock().unwrap().clone();
        resolver
            .and_then(|resolve| resolve(thread_id))
            .unwrap_or_else(ThreadAccess::none)
    }

    pub fn offered(&self, thread_id: &str) -> Option<ListedTools> {
        self.offered.lock().unwrap().get(thread_id).cloned()
    }

    pub fn forget(&self, thread_id: &str) {
        self.offered.lock().unwrap().remove(thread_id);
    }

    fn record_offered(&self, thread_id: &str, tools: ListedTools) {
        self.offered
            .lock()
            .unwrap()
            .insert(thread_id.to_owned(), tools);
    }
}

pub struct ControlMcpServer {
    pub url: String,
    pub tokens: TokenRegistry,
    pub requests: async_channel::Receiver<BrokerRequest>,
    pub access: AccessSource,
}

pub fn start(host: &mut mcp_host::Host) -> ControlMcpServer {
    let url = host.url("/control");
    let (req_tx, req_rx) = async_channel::unbounded();
    let broker = Broker::new(
        req_tx,
        mcp_host::BrokerErrors {
            unavailable: "tcode control is not available",
            dropped: "tcode control dropped the request",
        },
    );
    let access = AccessSource::default();
    let resolver = access.clone();
    let tokens = TokenRegistry::new(move |thread_id| {
        tools::service(broker.clone(), thread_id, resolver.clone())
    });
    host.mount(mcp_host::route("/control", &tokens));
    log::info!("control-mcp: serving at {url}");
    ControlMcpServer {
        url,
        tokens,
        requests: req_rx,
        access,
    }
}
