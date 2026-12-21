use std::{
    env, fs,
    ops::Deref,
    path::{Path, PathBuf},
    process,
    sync::atomic::{AtomicU64, Ordering},
};

pub fn j(s: &str) -> serde_json::Value {
    serde_json::from_str(s).expect("valid json")
}

pub fn attachment(media_type: &str, bytes: &str, path: &str) -> crate::Attachment {
    use base64::Engine as _;
    crate::Attachment {
        media_type: media_type.into(),
        data_base64: base64::engine::general_purpose::STANDARD.encode(bytes),
        source_path: Some(path.into()),
    }
}

pub fn sample_mcp_registrations() -> [crate::McpRegistration; 3] {
    [
        ("tcode_preview", "p"),
        ("tcode_control", "o"),
        ("tcode_computer_use", "c"),
    ]
    .map(|(name, tag)| crate::McpRegistration {
        name: name.into(),
        url: format!("http://{tag}"),
        bearer_token: tag.into(),
    })
}

pub struct TempDir(pub PathBuf);

impl TempDir {
    pub fn new(prefix: &str) -> Self {
        static SEQ: AtomicU64 = AtomicU64::new(0);
        let path = env::temp_dir().join(format!(
            "{prefix}-{}-{}",
            process::id(),
            SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = fs::remove_dir_all(&path);
        fs::create_dir_all(&path).unwrap();
        Self(path)
    }

    pub fn path(&self) -> &Path {
        &self.0
    }
}

impl Deref for TempDir {
    type Target = Path;

    fn deref(&self) -> &Path {
        &self.0
    }
}

impl AsRef<Path> for TempDir {
    fn as_ref(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDir {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.0);
    }
}

pub mod item {
    use serde_json::Value;

    use crate::{ItemContent, ItemStatus, ThreadItem};

    pub fn user(id: &str, text: &str) -> ThreadItem {
        ThreadItem::new(
            id,
            ItemContent::UserMessage {
                text: text.into(),
                attachments: Vec::new(),
            },
        )
    }

    pub fn assistant(id: &str, text: &str) -> ThreadItem {
        ThreadItem::new(
            id,
            ItemContent::AssistantMessage {
                text: text.into(),
                summarized: false,
            },
        )
    }

    pub fn reasoning(id: &str, text: &str) -> ThreadItem {
        ThreadItem::new(id, ItemContent::Reasoning { text: text.into() })
    }

    pub fn cmd(id: &str, command: &str, status: ItemStatus) -> ThreadItem {
        ThreadItem::new(
            id,
            ItemContent::CommandExecution {
                command: command.into(),
                input: Vec::new(),
                output: String::new(),
                exit_code: None,
                status,
            },
        )
    }

    pub fn cmd_done(id: &str, command: &str, output: &str, exit_code: Option<i32>) -> ThreadItem {
        ThreadItem::new(
            id,
            ItemContent::CommandExecution {
                command: command.into(),
                input: Vec::new(),
                output: output.into(),
                exit_code,
                status: ItemStatus::Completed,
            },
        )
    }

    pub fn tool(
        id: &str,
        name: &str,
        input: Value,
        output: Option<&str>,
        status: ItemStatus,
    ) -> ThreadItem {
        ThreadItem::new(
            id,
            ItemContent::ToolCall {
                image_reads: Vec::new(),
                name: name.into(),
                input,
                output: output.map(str::to_owned),
                status,
                family: None,
            },
        )
    }

    pub fn subagent(
        id: &str,
        parent: Option<&str>,
        kind: &str,
        desc: &str,
        status: ItemStatus,
    ) -> ThreadItem {
        ThreadItem::child(
            id,
            parent.map(str::to_owned),
            ItemContent::Subagent {
                agent_type: kind.into(),
                description: desc.into(),
                status,
                summary: None,
                model: None,
                effort: None,
            },
        )
    }

    pub fn with_parent(mut item: ThreadItem, parent: &str) -> ThreadItem {
        item.parent_item_id = Some(parent.into());
        item
    }
}

pub mod ev {
    use serde_json::Value;

    use crate::{
        AgentEvent, ApprovalKind, ApprovalOption, ApprovalOptionKind, ApprovalRequest, DeltaKind,
        ModelSpec, OptionDescriptor, OptionRole, OptionSelection, ThreadItem, TurnStatus,
        UserInputDelivery,
    };

    pub fn turn_started(id: &str) -> AgentEvent {
        AgentEvent::TurnStarted { turn_id: id.into() }
    }

    pub fn turn_done(id: &str) -> AgentEvent {
        turn_end(id, TurnStatus::Completed)
    }

    pub fn turn_end(id: &str, status: TurnStatus) -> AgentEvent {
        AgentEvent::TurnCompleted {
            turn_id: id.into(),
            status,
            usage: None,
        }
    }

    pub fn started(item: ThreadItem) -> AgentEvent {
        AgentEvent::ItemStarted(item)
    }

    pub fn updated(item: ThreadItem) -> AgentEvent {
        AgentEvent::ItemUpdated(item)
    }

    pub fn completed(item: ThreadItem) -> AgentEvent {
        AgentEvent::ItemCompleted(item)
    }

    pub fn user(id: &str, text: &str) -> AgentEvent {
        completed(super::item::user(id, text))
    }

    pub fn assistant(id: &str, text: &str) -> AgentEvent {
        completed(super::item::assistant(id, text))
    }

    pub fn delta(id: &str, kind: DeltaKind, text: &str) -> AgentEvent {
        AgentEvent::Delta {
            item_id: id.into(),
            kind,
            text: text.into(),
        }
    }

    pub fn approval(id: &str, cmd: &str, opts: &[(&str, &str, ApprovalOptionKind)]) -> AgentEvent {
        AgentEvent::ApprovalRequested(ApprovalRequest {
            id: id.into(),
            turn_id: None,
            parent_item_id: None,
            kind: ApprovalKind::ExecCommand {
                command: cmd.into(),
                cwd: None,
                description: None,
            },
            reason: None,
            blocked_path: None,
            options: opts
                .iter()
                .map(|(oid, label, kind)| ApprovalOption::new(*oid, *label, *kind))
                .collect(),
        })
    }

    pub fn select(id: &str, value: impl Into<Value>) -> OptionSelection {
        OptionSelection {
            id: id.into(),
            value: value.into(),
        }
    }

    pub fn model_spec(id: &str, is_default: bool) -> ModelSpec {
        ModelSpec {
            id: id.into(),
            display_name: id.into(),
            is_default,
            options: Vec::new(),
            hears: false,
        }
    }

    pub fn warn(message: &str) -> AgentEvent {
        AgentEvent::Warning {
            message: message.into(),
        }
    }

    pub fn ask(id: &str, parent: Option<&str>, delivery: UserInputDelivery) -> AgentEvent {
        AgentEvent::UserInputRequested {
            request_id: id.into(),
            parent_item_id: parent.map(str::to_owned),
            questions: Vec::new(),
            delivery,
        }
    }

    pub fn bool_opt(
        id: &str,
        label: &str,
        default_value: bool,
        role: OptionRole,
    ) -> OptionDescriptor {
        OptionDescriptor::Boolean {
            id: id.into(),
            label: label.into(),
            default_value,
            role,
            apply: Default::default(),
            recommended: None,
            permissive: None,
        }
    }
}

#[cfg(any(test, feature = "test-support"))]
#[macro_export]
macro_rules! assert_ev {
    ($expr:expr, $pat:pat $(if $guard:expr)? $(,)?) => {{
        match $expr {
            ref __ev => {
                assert!(
                    matches!(__ev, $pat $(if $guard)?),
                    "expected {}, got {__ev:?}",
                    stringify!($pat $(if $guard)?)
                );
            }
        }
    }};
}

#[cfg(any(test, feature = "test-support"))]
#[macro_export]
macro_rules! assert_any_ev {
    ($slice:expr, $pat:pat $(if $guard:expr)? $(,)?) => {{
        let __slice = &$slice;
        assert!(
            __slice.iter().any(|__ev| matches!(__ev, $pat $(if $guard)?)),
            "expected an element matching {}, got {__slice:?}",
            stringify!($pat $(if $guard)?)
        );
    }};
}

#[cfg(any(test, feature = "test-support"))]
#[macro_export]
macro_rules! extract_ev {
    ($expr:expr, $pat:pat => $body:expr $(,)?) => {
        match $expr {
            $pat => $body,
            other => panic!("expected {}, got {other:?}", stringify!($pat)),
        }
    };
}
