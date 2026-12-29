use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

use base64::Engine as _;
use rmcp::handler::server::router::tool::ToolRouter;
use rmcp::handler::server::wrapper::Parameters;
use rmcp::model::{
    CallToolResult, ContentBlock, Implementation, ProtocolVersion, ServerCapabilities, ServerConfig,
};
use rmcp::transport::streamable_http_server::session::local::LocalSessionManager;
use rmcp::transport::streamable_http_server::{StreamableHttpServerConfig, StreamableHttpService};
use rmcp::{ServerHandler, tool, tool_handler, tool_router};
use serde::Deserialize;
use serde_json::json;

use crate::backend::{
    ActionOutcome, ActionRequest, ActionResult, BackendError, BackendErrorCode, CapturePolicy,
    Delivery, ObserveRequest, RootFilters, RootInfo, RootObservation,
};
use crate::outline::{self, UiNode};
use crate::state::{Observation, StateStore};

pub use crate::backend::{ActionKind as UiActionKind, MouseButton, RootKind};

/// Observation source to use for a desktop root.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ObserveMode {
    Semantic,
    Visual,
    Fused,
}

/// Input action to apply to a state-scoped UI element or screen coordinate.
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
pub struct UiAction {
    /// Action to perform: press, click, set_text, type_text, keypress, scroll, drag, or move_mouse.
    pub action: UiActionKind,
    /// State-scoped element reference to target, when the action targets an element.
    #[serde(default, rename = "ref")]
    pub r#ref: Option<String>,
    /// Absolute screen x-coordinate, when targeting a coordinate.
    #[serde(default)]
    pub x: Option<f64>,
    /// Absolute screen y-coordinate, when targeting a coordinate.
    #[serde(default)]
    pub y: Option<f64>,
    /// Text to set or type for text-entry actions.
    #[serde(default)]
    pub text: Option<String>,
    /// Key names or chord components for a keypress action.
    #[serde(default)]
    pub keys: Option<Vec<String>>,
    /// Horizontal scroll delta for a scroll action.
    #[serde(default)]
    pub scroll_x: Option<f64>,
    /// Vertical scroll delta for a scroll action.
    #[serde(default)]
    pub scroll_y: Option<f64>,
    /// Absolute screen points describing a drag path.
    #[serde(default)]
    pub path: Option<Vec<[f64; 2]>>,
    /// Mouse button to use for click or drag actions.
    #[serde(default)]
    pub button: Option<MouseButton>,
    /// Number of clicks to issue for a click action.
    #[serde(default)]
    pub click_count: Option<u32>,
}

/// Condition evaluated against a UI state.
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
pub struct UiCondition {
    /// State-scoped element reference the condition should match.
    #[serde(default, rename = "ref")]
    pub r#ref: Option<String>,
    /// State-scoped ancestor reference that limits the search scope.
    #[serde(default)]
    pub scope_ref: Option<String>,
    /// Text the matching element should contain.
    #[serde(default)]
    pub text: Option<String>,
    /// Accessibility role the matching element should have.
    #[serde(default)]
    pub role: Option<String>,
    /// Accessibility value the matching element should have.
    #[serde(default)]
    pub value: Option<String>,
    /// Whether the matching element must become present or absent.
    #[serde(default)]
    pub until: Option<ConditionUntil>,
    /// Maximum time to wait for the condition, in milliseconds.
    #[serde(default)]
    pub timeout_ms: Option<u64>,
}

impl UiCondition {
    fn names_something(&self) -> bool {
        [
            &self.r#ref,
            &self.scope_ref,
            &self.text,
            &self.role,
            &self.value,
        ]
        .into_iter()
        .any(Option::is_some)
    }
}

/// Desired presence state for a UI condition.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ConditionUntil {
    Present,
    Absent,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ObserveUiParams {
    /// Desktop root reference to observe; omitted selects the frontmost root.
    #[serde(default)]
    root: Option<String>,
    /// Observation source: semantic, visual, or fused.
    #[serde(default)]
    mode: Option<ObserveMode>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct SearchUiParams {
    /// Identifier of the cached UI state to search.
    state_id: String,
    /// Text to rank against element names, values, and descriptions.
    #[serde(default)]
    text: Option<String>,
    /// Accessibility role to match.
    #[serde(default)]
    role: Option<String>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ExpandUiParams {
    /// Identifier of the cached UI state containing the element.
    state_id: String,
    /// State-scoped element reference to expand.
    #[serde(rename = "ref")]
    r#ref: String,
    /// Maximum descendant depth to include.
    #[serde(default)]
    depth: Option<u32>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct InspectUiParams {
    /// Identifier of the cached UI state containing the element.
    state_id: String,
    /// State-scoped element reference to inspect.
    #[serde(rename = "ref")]
    r#ref: String,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ActUiParams {
    /// Identifier of the cached UI state against which actions are resolved.
    state_id: String,
    /// Ordered actions to execute as one transaction.
    actions: Vec<UiAction>,
    /// Optional postcondition used to verify the transaction outcome.
    #[serde(default)]
    expect: Option<UiCondition>,
    /// Deliver each action at once instead of after the on-screen agent cursor, which shows the user where the agent acts, reaches its point, and answer without letting the UI settle. Set only when the input's timing matters more than showing it.
    #[serde(default)]
    immediate: bool,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct ReadTextParams {
    /// Identifier of the cached UI state containing the text; omitted uses the owning state encoded by the continuation.
    #[serde(default)]
    state_id: Option<String>,
    /// State-scoped element or continuation reference whose text should be read.
    #[serde(rename = "ref")]
    r#ref: String,
    /// Byte offset at which to continue reading.
    #[serde(default)]
    offset: Option<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
struct WaitForParams {
    /// Identifier of the cached UI state that scopes the condition.
    state_id: String,
    /// Milliseconds to just wait first; no condition is then required.
    #[serde(default)]
    delay_ms: Option<u64>,
    /// Condition fields to wait for.
    #[serde(flatten)]
    condition: UiCondition,
}

#[derive(Clone)]
pub struct ComputerUseTools {
    tool_router: ToolRouter<Self>,
    feedback: Arc<crate::feedback::FeedbackSession>,
    states: Arc<Mutex<StateStore>>,
}

#[tool_router]
impl ComputerUseTools {
    fn new(
        feedback: Arc<crate::feedback::FeedbackSession>,
        states: Arc<Mutex<StateStore>>,
    ) -> Self {
        Self {
            tool_router: Self::tool_router(),
            feedback,
            states,
        }
    }

    #[tool(
        description = "Find and rank desktop window roots, returning @rN references; call this before observe_ui when the target is not the frontmost window. \
                       This server exposes desktop windows only, so use the tcode_preview tools for web pages. \
                       On macOS, grant Accessibility for all tools and Screen Recording for screenshots in Tcode Settings → Computer Use; Windows needs no permissions, and other platforms are unsupported."
    )]
    async fn find_roots(&self, Parameters(params): Parameters<RootFilters>) -> CallToolResult {
        let permissions = permissions();
        if let Some(result) = permission_gate(permissions, true, false) {
            return result;
        }
        let discovered = match crate::backend::list_roots(&params) {
            Ok(roots) => roots,
            Err(error) => return backend_error(error),
        };
        let roots = roots().lock().unwrap().refresh(discovered);
        let mut lines = vec![format!("roots: {} (platform-native order)", roots.len())];
        for root in roots {
            lines.push(root_line(&root));
        }
        bounded_success(&self.states, None, lines.join("\n"), Vec::new())
    }

    #[tool(
        description = "Observe a desktop root and return a folded outline, state_id, @e element refs, and a screenshot when requested by the observation mode. \
                       Use find_roots → observe_ui, query that cached state with search_ui/expand_ui/inspect_ui, then use act_ui/wait_for and observe again; those cached queries do not touch the live UI. \
                       Every @e ref belongs to its producing state_id; observations are immutable and kept in a bounded LRU (default 8), so an evicted state or a ref from another state requires a fresh observe_ui. \
                       This server exposes desktop windows only, so use the tcode_preview tools for web pages. \
                       On macOS, grant Accessibility for all tools and Screen Recording for screenshots in Tcode Settings → Computer Use; Windows needs no permissions, and other platforms are unsupported."
    )]
    async fn observe_ui(&self, Parameters(params): Parameters<ObserveUiParams>) -> CallToolResult {
        let permissions = permissions();
        let config = crate::config::get();
        let needs_accessibility = !matches!(params.mode, Some(ObserveMode::Visual));
        let needs_screen_recording = config.image_mode != crate::config::ImageMode::Never
            && matches!(params.mode, Some(ObserveMode::Visual | ObserveMode::Fused));
        if let Some(result) =
            permission_gate(permissions, needs_accessibility, needs_screen_recording)
        {
            return result;
        }
        if config.image_mode == crate::config::ImageMode::Always
            && let Some(result) = permission_gate(permissions, false, true)
        {
            return result;
        }
        let root = match resolve_root(params.root.as_deref()) {
            Ok(root) => root,
            Err(result) => return *result,
        };
        let lane = observation_lane(root.pid);
        let _transaction = lane.lock().await;
        let capture = capture_policy(config.image_mode, params.mode, &permissions);
        let request = ObserveRequest {
            semantic: !matches!(params.mode, Some(ObserveMode::Visual)),
            capture,
        };
        let observed = match crate::backend::observe(&root, request) {
            Ok(observed) => observed,
            Err(error) => return backend_error(error),
        };
        save_observation(
            &self.states,
            observed,
            capture_warning(config.image_mode, &permissions),
        )
    }

    #[tool(
        description = "Search and rank elements by text and accessibility role in an immutable cached state, without touching the live UI. \
                       The ref and state_id must come from the same observe_ui result; an evicted state needs a fresh observe_ui. \
                       Oversized results return a preview and continuation ref for read_text."
    )]
    async fn search_ui(&self, Parameters(params): Parameters<SearchUiParams>) -> CallToolResult {
        let observation = match self.states.lock().unwrap().get(&params.state_id) {
            Ok(observation) => observation,
            Err(error) => return tool_error(&error.to_string()),
        };
        let results = outline::search(
            &observation.tree,
            params.text.as_deref(),
            params.role.as_deref(),
        );
        let mut lines = vec![format!(
            "state_id: {}\nmatches: {} (showing {})",
            observation.state_id,
            results.total,
            results.matches.len()
        )];
        for result in results.matches {
            lines.push(format!(
                "score={} {}",
                result.score,
                outline::render_line(result.node, 0)
            ));
        }
        bounded_success(
            &self.states,
            Some(&observation.state_id),
            lines.join("\n"),
            Vec::new(),
        )
    }

    #[tool(
        description = "Expand local outline context around an @e element in an immutable cached state, without touching the live UI. \
                       The ref and state_id must come from the same observe_ui result; an evicted state needs a fresh observe_ui. \
                       Oversized results return a preview and continuation ref for read_text."
    )]
    async fn expand_ui(&self, Parameters(params): Parameters<ExpandUiParams>) -> CallToolResult {
        let observation = match self.states.lock().unwrap().get(&params.state_id) {
            Ok(observation) => observation,
            Err(error) => return tool_error(&error.to_string()),
        };
        let depth = params.depth.unwrap_or(3) as usize;
        let expanded = match outline::render_expanded(&observation.tree, &params.r#ref, depth) {
            Ok(expanded) => expanded,
            Err(error) => return tool_error(&error),
        };
        bounded_success(
            &self.states,
            Some(&observation.state_id),
            format!("state_id: {}\n{expanded}", observation.state_id),
            Vec::new(),
        )
    }

    #[tool(
        description = "Inspect an @e element's full accessibility attributes, frame, and supported actions in an immutable cached state, without touching the live UI. \
                       The ref and state_id must come from the same observe_ui result; an evicted state needs a fresh observe_ui. \
                       Oversized results return a preview and continuation ref for read_text."
    )]
    async fn inspect_ui(&self, Parameters(params): Parameters<InspectUiParams>) -> CallToolResult {
        let observation = match self.states.lock().unwrap().get(&params.state_id) {
            Ok(observation) => observation,
            Err(error) => return tool_error(&error.to_string()),
        };
        let Some(node) = observation.tree.find(&params.r#ref) else {
            return tool_error(&crate::state::StateError::UnknownElement(params.r#ref).to_string());
        };
        let mut value = json!({
            "state_id": observation.state_id,
            "ref": node.ref_id,
            "role": node.role,
            "title": node.title,
            "value": node.value,
            "description": node.description,
            "frame": node.frame,
            "actions": node.actions,
            "enabled": node.enabled,
            "focused": node.focused,
            "child_count": node.children.len(),
            "children_error": node.children_error,
            "children_omitted": node.children_omitted,
        });
        if let Some(facts) = value.as_object_mut() {
            facts.retain(|_, fact| {
                !(fact.is_null()
                    || fact.as_str().is_some_and(str::is_empty)
                    || fact.as_array().is_some_and(Vec::is_empty))
            });
        }
        bounded_success(
            &self.states,
            Some(&observation.state_id),
            value.to_string(),
            Vec::new(),
        )
    }

    #[tool(
        description = "Execute a transaction of desktop input actions against an observed state, optionally using expect to verify semantic success. \
                       Actions: press, click (button, click_count), set_text, type_text, keypress, scroll, drag, and move_mouse to hover. \
                       Each step uses the element's accessibility action (AX on macOS, UI Automation on Windows) when one fits and otherwise delivers events to the target app's own process or windows, so it works on background windows, never moves the user's pointer, and sends keys to the target app rather than whichever app the user has focused; each step reports its delivery. \
                       When keys for type_text, keypress or set_text's keyboard replacement cannot be delivered to the target app, the step fails, its message says why, and its delivery is none. \
                       Hover that an app tracks from the real pointer may not respond to move_mouse. \
                       Every @e ref must belong to the supplied state_id; an evicted state or a ref from another state errors and requires a fresh observe_ui. A step whose target's live role or title no longer matches the state fails and asks for a fresh observe_ui; the answer returns a successor state_id to use from then on, or says that the window closed. \
                       Results report worked/didnt/unknown per step in order, stop at the first failure with stopped_at, and use expect as a postcondition rather than treating event delivery as success. \
                       Without a pending expect, the answer waits until two reads of the UI agree, up to about 2 s, and settled says whether they did; for slower work use expect or wait_for. \
                       Input is refused when observe-only mode is enabled (allow_input=false) in Settings → Computer Use, and oversized output returns a preview plus a continuation ref for read_text."
    )]
    async fn act_ui(
        &self,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
        Parameters(params): Parameters<ActUiParams>,
    ) -> CallToolResult {
        let mut feedback = self.feedback.begin(Some(context.ct.clone()));
        let permissions = permissions();
        if let Some(result) = permission_gate(permissions, true, false) {
            return result;
        }
        if !crate::config::get().allow_input {
            return tool_error(
                "observe-only mode is enabled in Settings → Computer Use; input actions are disabled",
            );
        }
        let previous = match self.states.lock().unwrap().get(&params.state_id) {
            Ok(observation) => observation,
            Err(error) => return tool_error(&error.to_string()),
        };
        let lane = observation_lane(previous.root.pid);
        let _transaction = lane.lock().await;
        let mut steps = Vec::new();
        let mut action_descriptions = Vec::new();
        let mut stopped = false;
        for action in &params.actions {
            if !feedback.is_current() {
                return tool_error("computer-use action cancelled");
            }
            let result = match prepare_action(&previous.tree, action) {
                Ok(request) => crate::backend::perform_action_with_feedback(
                    &previous.root,
                    &request,
                    &feedback,
                    !params.immediate,
                )
                .unwrap_or_else(|error| ActionResult::didnt(error.to_string(), Delivery::None)),
                Err(error) => ActionResult::didnt(error, Delivery::None),
            };
            action_descriptions.push(crate::state::harness_action_description(
                action_name(action.action),
                action.r#ref.as_deref(),
                &previous.tree,
            ));
            stopped = result.outcome == ActionOutcome::Didnt;
            steps.push(result);
            if stopped {
                break;
            }
        }
        let baseline = {
            let mut states = self.states.lock().unwrap();
            states.record_actions(&previous.root, action_descriptions);
            states.last_read(&previous.root)
        };

        let known = if previous.window_only {
            baseline.as_deref()
        } else {
            Some(&*previous)
        };
        let preexisting = params.expect.as_ref().is_some_and(|condition| {
            known.is_some_and(|known| condition_satisfied(&known.tree, condition))
        });
        let landed = steps.iter().any(|step| step.delivery != Delivery::None);
        let wait = match &params.expect {
            Some(condition) if !stopped && !preexisting => Wait::Condition(condition),
            _ if landed && !params.immediate => Wait::Settled,
            _ => Wait::Once,
        };
        let read = tokio::select! {
            _ = context.ct.cancelled() => return tool_error("computer-use action cancelled"),
            read = read_until(&previous, Watch::new(wait)) => read,
        };
        let expect = params.expect.as_ref().map(|condition| match &read {
            Err(_) => "unchecked",
            Ok(_) if preexisting => "preexisting",
            Ok(read) if condition_satisfied(&read.observed.tree, condition) => "verified",
            Ok(_) => "failed",
        });
        let read = match read {
            Ok(read) => read,
            Err(error) => {
                if landed && feedback.is_current() {
                    feedback.complete();
                }
                let report = act_report(&steps, stopped, expect, After::Unread(&error));
                return bounded_success(&self.states, None, report, Vec::new());
            }
        };
        let settled = match read.verdict {
            Verdict::Settled => Some(true),
            Verdict::Unsettled => Some(false),
            _ => None,
        };
        let successor = self
            .states
            .lock()
            .unwrap()
            .insert_observation(read.observed);
        let mut text = act_report(
            &steps,
            stopped,
            expect,
            After::State {
                state_id: &successor.state_id,
                settled,
            },
        );
        text.push('\n');
        text.push_str(&successor_view(
            &previous.state_id,
            baseline.as_deref(),
            &successor,
        ));
        if feedback.is_current() {
            feedback.complete();
        }
        bounded_success(&self.states, Some(&successor.state_id), text, Vec::new())
    }

    #[tool(
        description = "Read a bounded page of long text from an @e element or from an @o continuation returned with an oversized result. \
                       An @e ref requires the state_id that produced it; an @o ref retains its owning state, and a mismatched owner or evicted ref errors. \
                       Continue with the returned ref and next offset until eof."
    )]
    async fn read_text(&self, Parameters(params): Parameters<ReadTextParams>) -> CallToolResult {
        let offset = match params.offset.map(usize::try_from).transpose() {
            Ok(offset) => offset,
            Err(_) => return tool_error("offset is too large for this platform"),
        };
        let page = if params.r#ref.starts_with("@o") {
            self.states.lock().unwrap().read_output(
                &params.r#ref,
                params.state_id.as_deref(),
                offset,
            )
        } else if params.r#ref.starts_with("@e") {
            let Some(state_id) = params.state_id.as_deref() else {
                return tool_error("state_id is required when reading an @e element ref");
            };
            self.states.lock().unwrap().page_element_text(
                state_id,
                &params.r#ref,
                offset.unwrap_or(0),
            )
        } else {
            return tool_error("read_text ref must be an @e element or @o continuation");
        };
        let page = match page {
            Ok(page) => page,
            Err(error) => return tool_error(&error.to_string()),
        };
        let owner = page.owner_state.as_deref().unwrap_or("none");
        let continuation = if page.eof {
            "eof".to_string()
        } else {
            format!(
                "continue with ref {} offset {}",
                page.output_ref, page.next_offset
            )
        };
        bounded_success(
            &self.states,
            page.owner_state.as_deref(),
            format!(
                "ref: {}\nstate_id: {}\noffset: {}\nnext_offset: {}\ntotal_bytes: {}\neof: {}\n{}\n---\n{}",
                page.output_ref,
                owner,
                page.offset,
                page.next_offset,
                page.total_bytes,
                page.eof,
                continuation,
                page.text
            ),
            Vec::new(),
        )
    }

    #[tool(
        description = "After observe_ui, wait against that state for a text, role, value, or referenced UI element to become present or absent, or just wait delay_ms. \
                       Every @e ref must belong to the supplied state_id; an evicted state or a ref from another state errors and requires a fresh observe_ui. \
                       The call touches the live UI and returns a successor state_id; reuse that instead of the old state, then observe again after later UI changes. \
                       Oversized output returns a preview plus a continuation ref for read_text."
    )]
    async fn wait_for(
        &self,
        context: rmcp::service::RequestContext<rmcp::RoleServer>,
        Parameters(params): Parameters<WaitForParams>,
    ) -> CallToolResult {
        let permissions = permissions();
        if let Some(result) = permission_gate(permissions, true, false) {
            return result;
        }
        let previous = match self.states.lock().unwrap().get(&params.state_id) {
            Ok(observation) => observation,
            Err(error) => return tool_error(&error.to_string()),
        };
        let condition = params
            .condition
            .names_something()
            .then_some(&params.condition);
        if condition.is_none() && params.delay_ms.is_none() {
            return tool_error(
                "wait_for needs text, role, value or ref to wait for, or delay_ms to just wait",
            );
        }
        if let Some(delay) = params.delay_ms {
            tokio::select! {
                _ = context.ct.cancelled() => return tool_error("wait_for cancelled"),
                _ = tokio::time::sleep(Duration::from_millis(delay)) => {}
            }
        }
        let lane = observation_lane(previous.root.pid);
        let _transaction = lane.lock().await;
        let wait = condition.map_or(Wait::Once, Wait::Condition);
        let read = tokio::select! {
            _ = context.ct.cancelled() => return tool_error("wait_for cancelled"),
            read = read_until(&previous, Watch::new(wait)) => read,
        };
        let read = match read {
            Ok(read) => read,
            Err(error) => return backend_error(error),
        };
        let successor = self
            .states
            .lock()
            .unwrap()
            .insert_observation(read.observed);
        let status = match read.verdict {
            Verdict::Verified => "matched",
            Verdict::TimedOut => "timeout",
            _ => "waited",
        };
        let mut report = json!({ "state_id": successor.state_id, "status": status });
        if condition.is_some() {
            report["polls"] = json!(read.polls);
        }
        let mut text = report.to_string();
        text.push('\n');
        text.push_str(&outline::render_folded(&successor.tree));
        bounded_success(&self.states, Some(&successor.state_id), text, Vec::new())
    }
}

/// Every tool's name and the description its model reads.
pub fn tool_descriptions() -> Vec<(String, String)> {
    ComputerUseTools::tool_router()
        .list_all()
        .into_iter()
        .map(|tool| {
            (
                tool.name.to_string(),
                tool.description.as_deref().unwrap_or_default().to_owned(),
            )
        })
        .collect()
}

/// The server's `instructions`, which the client reads at initialization.
pub const INSTRUCTIONS: &str = "These tools are the way to see and operate desktop app windows; do not \
                 script the pointer or keyboard yourself (CGEvent, cliclick, AppleScript, \
                 SendInput), which takes over the user's own mouse and focus. act_ui uses the \
                 app's accessibility actions first and otherwise delivers input to the target \
                 app's own process or windows, so it can act on background windows without \
                 moving the user's pointer or typing into the app they are using, and an agent \
                 cursor shows where each action lands while Show agent cursor is on. \
                 Use find_roots → observe_ui, query the immutable cached state with \
                 search_ui/expand_ui/inspect_ui, then act with act_ui (press, click, set_text, \
                 type_text, keypress, scroll, drag, move_mouse to hover) and wait_for or observe \
                 again. Every @e ref belongs to the state_id that produced it, so use each \
                 returned successor state instead of an older state. This server handles desktop \
                 windows only; use the tcode_preview tools for web pages.";

#[tool_handler(router = self.tool_router)]
impl ServerHandler for ComputerUseTools {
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

pub type Service = StreamableHttpService<ComputerUseTools, LocalSessionManager>;

/// One registration's endpoint. Its observations are its own: another
/// thread's calls neither read nor evict them.
pub(crate) fn service(feedback: Arc<crate::feedback::FeedbackSession>) -> Service {
    let states = Arc::new(Mutex::new(StateStore::default()));
    StreamableHttpService::new(
        move || Ok(ComputerUseTools::new(feedback.clone(), states.clone())),
        Arc::new(LocalSessionManager::default()),
        StreamableHttpServerConfig::default(),
    )
}

const DEFAULT_TIMEOUT_MS: u64 = 3_000;
const POLL_INTERVAL: Duration = Duration::from_millis(100);
const SETTLE_INTERVAL: Duration = Duration::from_millis(250);
const SETTLE_BOUND: Duration = Duration::from_secs(2);

#[derive(Default)]
struct RootRegistry {
    next_ref: u64,
    by_identity: HashMap<String, String>,
    by_ref: HashMap<String, RootInfo>,
}

impl RootRegistry {
    fn refresh(&mut self, roots: Vec<RootInfo>) -> Vec<RootInfo> {
        if self.next_ref == 0 {
            self.next_ref = 1;
        }
        roots
            .into_iter()
            .map(|mut root| {
                let identity = root.identity();
                let ref_id = self
                    .by_identity
                    .entry(identity)
                    .or_insert_with(|| {
                        let ref_id = format!("@r{}", self.next_ref);
                        self.next_ref += 1;
                        ref_id
                    })
                    .clone();
                root.ref_id.clone_from(&ref_id);
                self.by_ref.insert(ref_id, root.clone());
                root
            })
            .collect()
    }

    fn get(&self, ref_id: &str) -> Option<RootInfo> {
        self.by_ref.get(ref_id).cloned()
    }
}

static ROOTS: OnceLock<Mutex<RootRegistry>> = OnceLock::new();

#[derive(Default)]
struct ObservationLanes {
    by_pid: Mutex<HashMap<u32, Arc<tokio::sync::Mutex<()>>>>,
}

impl ObservationLanes {
    fn lane(&self, pid: u32) -> Arc<tokio::sync::Mutex<()>> {
        Arc::clone(
            self.by_pid
                .lock()
                .unwrap()
                .entry(pid)
                .or_insert_with(|| Arc::new(tokio::sync::Mutex::new(()))),
        )
    }
}

static OBSERVATION_LANES: OnceLock<ObservationLanes> = OnceLock::new();

fn roots() -> &'static Mutex<RootRegistry> {
    ROOTS.get_or_init(|| Mutex::new(RootRegistry::default()))
}

fn observation_lane(pid: u32) -> Arc<tokio::sync::Mutex<()>> {
    OBSERVATION_LANES
        .get_or_init(ObservationLanes::default)
        .lane(pid)
}

#[cfg(target_os = "macos")]
type PermissionSnapshot = crate::permissions::PermissionStatus;

#[cfg(not(target_os = "macos"))]
#[derive(Clone, Copy)]
struct PermissionSnapshot;

#[cfg(target_os = "macos")]
fn permissions() -> PermissionSnapshot {
    crate::permissions::check()
}

#[cfg(not(target_os = "macos"))]
fn permissions() -> PermissionSnapshot {
    PermissionSnapshot
}

#[cfg(target_os = "macos")]
const STALE_CODE_MESSAGE: &str = "Tcode's executable on disk changed after this Tcode process started (it was rebuilt, re-signed or replaced), so macOS rejects its Accessibility and Screen Recording grants until Tcode restarts. The grants in System Settings are intact: do not request them again; ask the user to quit and reopen Tcode, then retry.";

#[cfg(target_os = "macos")]
fn permission_gate(
    permissions: PermissionSnapshot,
    needs_accessibility: bool,
    needs_screen_recording: bool,
) -> Option<CallToolResult> {
    if (needs_accessibility || needs_screen_recording) && crate::permissions::code_changed_on_disk()
    {
        return Some(tool_error(STALE_CODE_MESSAGE));
    }
    if needs_accessibility && !permissions.accessibility {
        return Some(tool_error(
            "Accessibility permission is missing; grant it in Tcode Settings → Computer Use.",
        ));
    }
    if needs_screen_recording && !permissions.screen_recording {
        return Some(tool_error(
            "Screen Recording permission is missing; grant it in Tcode Settings → Computer Use.",
        ));
    }
    None
}

#[cfg(target_os = "windows")]
fn permission_gate(
    _permissions: PermissionSnapshot,
    _needs_accessibility: bool,
    _needs_screen_recording: bool,
) -> Option<CallToolResult> {
    None
}

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
fn permission_gate(
    _permissions: PermissionSnapshot,
    _needs_accessibility: bool,
    _needs_screen_recording: bool,
) -> Option<CallToolResult> {
    Some(backend_error(crate::backend::BackendError::unsupported()))
}

fn resolve_root(requested: Option<&str>) -> Result<RootInfo, Box<CallToolResult>> {
    if let Some(requested) = requested
        && let Some(root) = roots().lock().unwrap().get(requested)
    {
        return Ok(root);
    }
    let discovered = crate::backend::list_roots(&RootFilters::default())
        .map_err(|error| Box::new(backend_error(error)))?;
    let discovered = roots().lock().unwrap().refresh(discovered);
    match requested {
        Some(requested) => discovered
            .into_iter()
            .find(|root| root.ref_id == requested)
            .ok_or_else(|| {
                Box::new(tool_error(&format!(
                    "root ref {requested} is no longer available; call find_roots again"
                )))
            }),
        None => discovered
            .into_iter()
            .next()
            .ok_or_else(|| Box::new(tool_error("no on-screen desktop roots were found"))),
    }
}

fn capture_policy(
    configured: crate::config::ImageMode,
    requested: Option<ObserveMode>,
    permissions: &PermissionSnapshot,
) -> CapturePolicy {
    #[cfg(not(target_os = "macos"))]
    let _ = permissions;
    if configured == crate::config::ImageMode::Never {
        return CapturePolicy::Never;
    }
    if matches!(requested, Some(ObserveMode::Visual | ObserveMode::Fused))
        || configured == crate::config::ImageMode::Always
    {
        return CapturePolicy::Always;
    }
    #[cfg(target_os = "macos")]
    if !permissions.screen_recording {
        return CapturePolicy::Never;
    }
    CapturePolicy::IfSparse
}

fn capture_warning(
    configured: crate::config::ImageMode,
    permissions: &PermissionSnapshot,
) -> Option<&'static str> {
    #[cfg(target_os = "macos")]
    if configured == crate::config::ImageMode::Auto && !permissions.screen_recording {
        return Some(
            "screenshot omitted in auto mode because Screen Recording permission is missing",
        );
    }
    let _ = (configured, permissions);
    None
}

fn save_observation(
    states: &Mutex<StateStore>,
    mut observed: RootObservation,
    warning: Option<&str>,
) -> CallToolResult {
    let text_sparse = observed.text_sparse;
    let screenshot_mime = observed.screenshot_mime;
    let screenshot = observed.screenshot.take();
    let observation = states.lock().unwrap().insert_observation(observed);
    let mut text = format!(
        "state_id: {}\nroot: {} app=\"{}\" title=\"{}\"\nelements: {} interactive: {}",
        observation.state_id,
        observation.root.ref_id,
        escaped(&observation.root.app_name),
        escaped(&observation.root.title),
        observation.tree.node_count(),
        outline::interactive_count(&observation.tree)
    );
    if text_sparse {
        text.push_str("\ntext_sparse: true");
    }
    if let Some(warning) = warning {
        text.push_str("\nwarning: ");
        text.push_str(warning);
    }
    text.push('\n');
    let view = outline::render_folded(&observation.tree);
    text.push_str(&view);
    text.push_str("\n\n");
    text.push_str(&crate::state::harness_beside(
        &view,
        &observation.harness_annotation,
    ));
    let extra = screenshot
        .map(|screenshot| {
            ContentBlock::image(
                base64::engine::general_purpose::STANDARD.encode(screenshot),
                screenshot_mime,
            )
        })
        .into_iter()
        .collect();
    bounded_success(states, Some(&observation.state_id), text, extra)
}

fn root_line(root: &RootInfo) -> String {
    let bundle_id = if root.bundle_id.is_empty() {
        String::new()
    } else {
        format!(" bundle_id=\"{}\"", escaped(&root.bundle_id))
    };
    format!(
        "{} {} app=\"{}\"{bundle_id} pid={} title=\"{}\" window_id={} frame=({:.0},{:.0},{:.0},{:.0})",
        root.ref_id,
        root.kind,
        escaped(&root.app_name),
        root.pid,
        escaped(&root.title),
        root.window_id,
        root.frame.x,
        root.frame.y,
        root.frame.w,
        root.frame.h
    )
}

fn prepare_action(tree: &UiNode, action: &UiAction) -> Result<ActionRequest, String> {
    let target = action.r#ref.as_deref().map(|ref_id| {
        let node = tree.find(ref_id).ok_or_else(|| {
            crate::state::StateError::UnknownElement(ref_id.to_string()).to_string()
        })?;
        let path = outline::path_to_ref(tree, ref_id).ok_or_else(|| {
            crate::state::StateError::UnknownElement(ref_id.to_string()).to_string()
        })?;
        Ok::<_, String>((node, path))
    });
    let target = target.transpose()?;
    Ok(ActionRequest {
        kind: action.action,
        target_path: target.as_ref().map(|(_, path)| path.clone()),
        target_frame: target.as_ref().map(|(node, _)| node.frame),
        target_role: target.as_ref().map(|(node, _)| node.role.clone()),
        target_title: target.as_ref().map(|(node, _)| node.title.clone()),
        target_actions: target
            .as_ref()
            .map(|(node, _)| node.actions.clone())
            .unwrap_or_default(),
        x: action.x,
        y: action.y,
        text: action.text.clone(),
        keys: action.keys.clone(),
        scroll_x: action.scroll_x,
        scroll_y: action.scroll_y,
        path: action.path.clone(),
        button: action.button.unwrap_or(MouseButton::Left),
        click_count: action.click_count.unwrap_or(1),
    })
}

enum Wait<'a> {
    Once,
    Settled,
    Condition(&'a UiCondition),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Verdict {
    Read,
    Settled,
    Unsettled,
    Verified,
    TimedOut,
}

struct Watch<'a> {
    wait: Wait<'a>,
    last: Option<UiNode>,
}

impl<'a> Watch<'a> {
    fn new(wait: Wait<'a>) -> Self {
        Self { wait, last: None }
    }

    fn judge(&mut self, tree: &UiNode, elapsed: Duration) -> Option<Verdict> {
        match self.wait {
            Wait::Once => Some(Verdict::Read),
            Wait::Settled if self.last.as_ref() == Some(tree) => Some(Verdict::Settled),
            Wait::Settled if elapsed >= SETTLE_BOUND => Some(Verdict::Unsettled),
            Wait::Settled => {
                self.last = Some(tree.clone());
                None
            }
            Wait::Condition(condition) if condition_satisfied(tree, condition) => {
                Some(Verdict::Verified)
            }
            Wait::Condition(condition) => {
                let timeout = condition.timeout_ms.unwrap_or(DEFAULT_TIMEOUT_MS);
                (elapsed >= Duration::from_millis(timeout)).then_some(Verdict::TimedOut)
            }
        }
    }

    fn outlasts(&self, error: &BackendError, elapsed: Duration) -> bool {
        error.code == BackendErrorCode::ObservationFailed
            && !matches!(self.wait, Wait::Once)
            && elapsed < SETTLE_BOUND
    }

    fn interval(&self) -> Duration {
        match self.wait {
            Wait::Settled => SETTLE_INTERVAL,
            Wait::Once | Wait::Condition(_) => POLL_INTERVAL,
        }
    }
}

struct Read {
    observed: RootObservation,
    verdict: Verdict,
    polls: u64,
}

async fn read_until(previous: &Observation, mut watch: Watch<'_>) -> Result<Read, BackendError> {
    let started = Instant::now();
    let mut polls = 0_u64;
    loop {
        polls += 1;
        let request = ObserveRequest {
            semantic: true,
            capture: CapturePolicy::Never,
        };
        match crate::backend::observe(&previous.root, request) {
            Ok(mut observed) => {
                outline::assign_refs_from_previous(&previous.tree, &mut observed.tree);
                if let Some(verdict) = watch.judge(&observed.tree, started.elapsed()) {
                    return Ok(Read {
                        observed,
                        verdict,
                        polls,
                    });
                }
            }
            Err(error) if watch.outlasts(&error, started.elapsed()) => {}
            Err(error) => return Err(error),
        }
        tokio::time::sleep(watch.interval()).await;
    }
}

enum After<'a> {
    State {
        state_id: &'a str,
        settled: Option<bool>,
    },
    Unread(&'a BackendError),
}

fn act_report(
    steps: &[ActionResult],
    stopped: bool,
    expect: Option<&str>,
    after: After<'_>,
) -> String {
    let unconfirmed = expect == Some("unchecked")
        || steps
            .iter()
            .any(|step| step.outcome == ActionOutcome::Unknown);
    let outcome = if stopped || expect == Some("failed") {
        ActionOutcome::Didnt
    } else if unconfirmed && expect != Some("verified") {
        ActionOutcome::Unknown
    } else {
        ActionOutcome::Worked
    };
    let mut report = json!({ "outcome": outcome, "steps": steps });
    if stopped {
        report["stopped_at"] = json!(steps.len());
    }
    if let Some(expect) = expect {
        report["expect"] = json!(expect);
    }
    match after {
        After::State { state_id, settled } => {
            report["state_id"] = json!(state_id);
            if let Some(settled) = settled {
                report["settled"] = json!(settled);
            }
        }
        After::Unread(error) => {
            let closed = error.code == BackendErrorCode::RootNotFound;
            report["window"] = json!(if closed { "closed" } else { "unreadable" });
            report["message"] = json!(error.message);
        }
    }
    report.to_string()
}

fn successor_view(
    acted_on: &str,
    baseline: Option<&Observation>,
    successor: &Observation,
) -> String {
    let diff = baseline
        .map(|baseline| {
            (
                baseline,
                outline::diff_trees(&baseline.tree, &successor.tree),
            )
        })
        .filter(|(_, diff)| !diff.use_full_view);
    let Some((baseline, diff)) = diff else {
        let view = outline::render_folded(&successor.tree);
        let harness = crate::state::harness_beside(&view, &successor.harness_annotation);
        return format!("successor full view:\n{view}\n\n{harness}");
    };
    let since = if baseline.state_id == acted_on {
        String::new()
    } else {
        format!(
            "since {}, the last state with elements:\n",
            baseline.state_id
        )
    };
    format!("{since}{}\n\n{}", diff.text, successor.harness_annotation)
}

fn condition_satisfied(tree: &UiNode, condition: &UiCondition) -> bool {
    let scope = match condition.scope_ref.as_deref() {
        Some(ref_id) => tree.find(ref_id),
        None => Some(tree),
    };
    let Some(scope) = scope else {
        return matches!(condition.until, Some(ConditionUntil::Absent));
    };
    let present = if let Some(ref_id) = condition.r#ref.as_deref() {
        scope
            .find(ref_id)
            .is_some_and(|node| node_matches(node, condition))
    } else {
        any_node_matches(scope, condition)
    };
    match condition.until.unwrap_or(ConditionUntil::Present) {
        ConditionUntil::Present => present,
        ConditionUntil::Absent => !present,
    }
}

fn any_node_matches(node: &UiNode, condition: &UiCondition) -> bool {
    node_matches(node, condition)
        || node
            .children
            .iter()
            .any(|child| any_node_matches(child, condition))
}

fn node_matches(node: &UiNode, condition: &UiCondition) -> bool {
    let text_matches = condition.text.as_deref().is_none_or(|text| {
        contains_case_insensitive(&node.title, text)
            || contains_case_insensitive(&node.value, text)
            || contains_case_insensitive(&node.description, text)
    });
    let role_matches = condition
        .role
        .as_deref()
        .is_none_or(|role| outline::canonical_role(&node.role) == outline::canonical_role(role));
    let value_matches = condition
        .value
        .as_deref()
        .is_none_or(|value| contains_case_insensitive(&node.value, value));
    text_matches && role_matches && value_matches
}

fn contains_case_insensitive(haystack: &str, needle: &str) -> bool {
    haystack.to_lowercase().contains(&needle.to_lowercase())
}

fn action_name(action: UiActionKind) -> &'static str {
    match action {
        UiActionKind::Press => "press",
        UiActionKind::Click => "click",
        UiActionKind::SetText => "set_text",
        UiActionKind::TypeText => "type_text",
        UiActionKind::Keypress => "keypress",
        UiActionKind::Scroll => "scroll",
        UiActionKind::Drag => "drag",
        UiActionKind::MoveMouse => "move_mouse",
    }
}

fn escaped(value: &str) -> String {
    value
        .replace('\\', "\\\\")
        .replace('"', "\\\"")
        .replace(['\n', '\r'], " ")
}

fn bounded_success(
    states: &Mutex<StateStore>,
    owner_state: Option<&str>,
    text: String,
    mut extra: Vec<ContentBlock>,
) -> CallToolResult {
    let text = states.lock().unwrap().bound_model_text(owner_state, text);
    let mut content = vec![ContentBlock::text(text)];
    content.append(&mut extra);
    CallToolResult::success(content)
}

fn backend_error(error: crate::backend::BackendError) -> CallToolResult {
    let text = serde_json::to_string(&error).unwrap_or_else(|_| error.to_string());
    CallToolResult::error(vec![ContentBlock::text(text)])
}

fn tool_error(message: &str) -> CallToolResult {
    CallToolResult::error(vec![ContentBlock::text(message)])
}

#[cfg(test)]
mod tests {
    use super::*;

    fn window(children: Vec<UiNode>) -> UiNode {
        UiNode {
            role: "window".into(),
            title: "Doc".into(),
            enabled: true,
            children,
            ..UiNode::default()
        }
    }

    fn text(title: &str) -> UiNode {
        UiNode {
            role: "static_text".into(),
            title: title.into(),
            enabled: true,
            ..UiNode::default()
        }
    }

    fn read_of(tree: UiNode, window_only: bool) -> RootObservation {
        RootObservation {
            root: RootInfo {
                pid: 42,
                window_id: 1,
                ..RootInfo::default()
            },
            tree,
            window_only,
            text_sparse: false,
            screenshot: None,
            screenshot_mime: "image/jpeg",
        }
    }

    #[test]
    fn an_action_is_answered_from_the_first_tree_read_twice_alike_or_at_the_bound() {
        let mut watch = Watch::new(Wait::Settled);
        let ms = Duration::from_millis;
        assert_eq!(watch.judge(&window(vec![]), ms(0)), None);
        assert_eq!(watch.judge(&window(vec![text("Loading")]), ms(250)), None);
        let loaded = window(vec![text("Loaded")]);
        assert_eq!(watch.judge(&loaded, ms(500)), None);
        assert_eq!(watch.judge(&loaded, ms(750)), Some(Verdict::Settled));

        let mut busy = Watch::new(Wait::Settled);
        assert_eq!(busy.judge(&window(vec![text("1")]), ms(0)), None);
        assert_eq!(
            busy.judge(&window(vec![text("2")]), SETTLE_BOUND),
            Some(Verdict::Unsettled)
        );
    }

    #[test]
    fn a_window_that_closed_ends_the_wait_and_an_app_not_answering_is_read_again() {
        let closed = BackendError::new(BackendErrorCode::RootNotFound, "closed");
        let silent = BackendError::new(BackendErrorCode::ObservationFailed, "silent");
        let watch = Watch::new(Wait::Settled);
        assert!(!watch.outlasts(&closed, Duration::ZERO));
        assert!(watch.outlasts(&silent, Duration::ZERO));
        assert!(!watch.outlasts(&silent, SETTLE_BOUND));
        assert!(!Watch::new(Wait::Once).outlasts(&silent, Duration::ZERO));
    }

    #[test]
    fn an_action_report_says_only_what_the_call_did_not() {
        let report = |steps: &[ActionResult], stopped, expect, after| -> serde_json::Value {
            serde_json::from_str(&act_report(steps, stopped, expect, after)).unwrap()
        };
        let state = |settled| After::State {
            state_id: "S2",
            settled,
        };
        let pressed = ActionResult::worked("", Delivery::Ax);
        let typed = ActionResult::unknown("", Delivery::BackgroundPid);
        let refused = ActionResult::didnt("target title changed", Delivery::None);
        assert_eq!(
            report(
                std::slice::from_ref(&pressed),
                false,
                None,
                state(Some(true))
            ),
            json!({
                "state_id": "S2",
                "outcome": "worked",
                "settled": true,
                "steps": [{"outcome": "worked", "delivery": "ax"}],
            })
        );
        assert_eq!(
            report(
                &[pressed.clone(), refused],
                true,
                Some("failed"),
                state(None)
            ),
            json!({
                "state_id": "S2",
                "outcome": "didnt",
                "stopped_at": 2,
                "expect": "failed",
                "steps": [
                    {"outcome": "worked", "delivery": "ax"},
                    {"outcome": "didnt", "delivery": "none", "message": "target title changed"},
                ],
            })
        );
        assert_eq!(
            report(&[typed], false, Some("verified"), state(None))["outcome"],
            "worked"
        );

        let closed = BackendError::new(BackendErrorCode::RootNotFound, "no longer open");
        assert_eq!(
            report(
                std::slice::from_ref(&pressed),
                false,
                None,
                After::Unread(&closed)
            ),
            json!({
                "outcome": "worked",
                "steps": [{"outcome": "worked", "delivery": "ax"}],
                "window": "closed",
                "message": "no longer open",
            })
        );
        let silent = BackendError::new(BackendErrorCode::ObservationFailed, "not responding");
        let unread = report(&[pressed], false, Some("unchecked"), After::Unread(&silent));
        assert_eq!(unread["window"], "unreadable");
        assert_eq!(unread["outcome"], "unknown");
    }

    #[test]
    fn acting_on_a_screenshot_is_answered_against_the_last_elements_read() {
        let mut store = StateStore::default();
        let elements = || vec![text("One"), text("Two"), text("Three")];
        let blind = store.insert_observation(read_of(window(vec![]), true));
        let first = store.insert_observation(read_of(window(elements()), false));
        assert!(successor_view(&blind.state_id, None, &first).starts_with("successor full view:"));

        let visual = store.insert_observation(read_of(window(vec![]), true));
        let baseline = store.last_read(&visual.root);
        let mut after = elements();
        after.push(text("Four"));
        let successor = store.insert_observation(read_of(window(after), false));
        let view = successor_view(&visual.state_id, baseline.as_deref(), &successor);
        assert!(
            view.starts_with(&format!("since {}, ", first.state_id))
                && view.contains("diff: +1 ~0 -0"),
            "{view}"
        );
    }

    #[test]
    fn a_root_without_a_bundle_id_is_listed_without_one() {
        let mut root = RootInfo {
            app_name: "tcode".into(),
            ..RootInfo::default()
        };
        assert!(!root_line(&root).contains("bundle_id"));
        root.bundle_id = "com.example.tcode".into();
        assert!(root_line(&root).contains(" bundle_id=\"com.example.tcode\" "));
    }
}

#[cfg(all(test, target_os = "macos"))]
mod observation_tests {
    use super::*;
    use crate::outline::Frame;

    fn sparse_observation(screenshot: Option<Vec<u8>>) -> RootObservation {
        RootObservation {
            root: RootInfo {
                ref_id: "@r1".into(),
                app_name: "Canvas App".into(),
                title: "Canvas".into(),
                frame: Frame {
                    x: 0.0,
                    y: 0.0,
                    w: 800.0,
                    h: 600.0,
                },
                ..RootInfo::default()
            },
            tree: UiNode {
                role: "window".into(),
                title: "Canvas".into(),
                frame: Frame {
                    x: 0.0,
                    y: 0.0,
                    w: 800.0,
                    h: 600.0,
                },
                ..UiNode::default()
            },
            window_only: false,
            text_sparse: true,
            screenshot,
            screenshot_mime: "image/jpeg",
        }
    }

    #[test]
    fn observations_apply_image_policy_permissions_and_preserve_sparse_diagnostics() {
        use crate::config::ImageMode;
        for (configured, requested, granted, expected) in [
            (
                ImageMode::Auto,
                ObserveMode::Semantic,
                true,
                CapturePolicy::IfSparse,
            ),
            (
                ImageMode::Auto,
                ObserveMode::Semantic,
                false,
                CapturePolicy::Never,
            ),
            (
                ImageMode::Never,
                ObserveMode::Visual,
                true,
                CapturePolicy::Never,
            ),
            (
                ImageMode::Always,
                ObserveMode::Semantic,
                true,
                CapturePolicy::Always,
            ),
            (
                ImageMode::Auto,
                ObserveMode::Visual,
                true,
                CapturePolicy::Always,
            ),
        ] {
            let permissions = crate::permissions::PermissionStatus {
                accessibility: true,
                screen_recording: granted,
                accessibility_selected_apps: false,
            };
            let policy = capture_policy(configured, Some(requested), &permissions);
            assert_eq!(policy, expected);
            let screenshot = policy.should_capture(true).then(|| vec![0xff, 0xd8, 0xff]);
            let warning = capture_warning(configured, &permissions);
            let states = Mutex::new(StateStore::default());
            let result = save_observation(&states, sparse_observation(screenshot), warning);
            assert!(
                matches!(&result.content[0], ContentBlock::Text(text) if text.text.contains("text_sparse: true"))
            );
            if policy.should_capture(true) {
                assert!(
                    matches!(result.content.as_slice(), [ContentBlock::Text(_), ContentBlock::Image(image)] if image.mime_type == "image/jpeg" && image.data == "/9j/")
                );
            } else {
                assert_eq!(result.content.len(), 1);
            }
            if !granted {
                assert!(
                    matches!(&result.content[0], ContentBlock::Text(text) if text.text.contains("Screen Recording permission is missing"))
                );
            }
        }
    }
}
