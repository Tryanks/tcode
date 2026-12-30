use super::{Antigravity, Invocation, close_session, sign_in_and_retry};
use crate::acp_session::{self, Connection, ConnectionExt as _, describe, prompt_status};
use crate::{AgentError, MutexExt as _, ProviderKind, SessionOptions, SideAnswer, TurnStatus};
use agent_client_protocol::{self as sdk, Dispatch, Handled, v1::schema as acp};
use serde_json::json;
use std::mem::DropGuard;
use std::path::Path;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

const INSTRUCTIONS: &str = "Answer the user's side question concisely in Markdown using only the conversation so far. Do not continue the main task, use tools, or take any actions.";

fn agent_directory() -> std::io::Result<tempfile::TempDir> {
    let dir = tempfile::Builder::new()
        .prefix("tcode-agy-btw-")
        .tempdir()?;
    let agents = dir.path().join(".agents/agents");
    std::fs::create_dir_all(&agents)?;
    std::fs::write(
        agents.join("tcode-btw.md"),
        format!(
            "---\nname: tcode-btw\ndescription: Answer a side question\nexcludeDefaultComponents: true\ntools: []\n---\n{INSTRUCTIONS}\n"
        ),
    )?;
    Ok(dir)
}

fn arguments(extra: Vec<String>) -> Result<Vec<String>, AgentError> {
    let mut args = vec![
        "--agent".into(),
        "tcode-btw".into(),
        "--include-default-customizations=false".into(),
    ];
    let mut extra = extra.into_iter();
    while let Some(arg) = extra.next() {
        let flag = arg
            .split('=')
            .next()
            .unwrap_or_default()
            .trim_start_matches('-');
        match flag {
            "gemini-dir" | "gemini_dir" | "app-data-dir" | "app_data_dir" | "cli_dir_name" => {
                return Err(AgentError::Provider(format!(
                    "Antigravity cannot clean up side questions with a custom data directory (--{flag})."
                )));
            }
            "agent" | "add-dir" | "ide-mcp-port" | "ide_mcp_port" => {
                if !arg.contains('=') {
                    extra.next();
                }
            }
            "dangerously-skip-permissions"
            | "include-default-customizations"
            | "process-per-session" => {}
            _ => args.push(arg),
        }
    }
    Ok(args)
}

pub(super) async fn ask(
    invocation: Invocation,
    parent: acp::SessionId,
    settings: Vec<(acp::SessionConfigId, String)>,
    question: String,
) -> Result<SideAnswer, AgentError> {
    let args = arguments(invocation.extra_args)?;
    let binary = crate::resolve_binary(invocation.binary.as_deref(), "agy")?;
    let dir = crate::process::unblock(agent_directory).await?;
    let mut opts = SessionOptions::for_query(
        dir.path().to_owned(),
        Some(binary.clone()),
        invocation.env.clone(),
        Default::default(),
    );
    opts.extra_args = args;
    let _stop = DropGuard::new(opts.processes.clone(), |processes| processes.stop());
    let mut task = DropGuard::new(
        smol::spawn(async move {
            let id = Arc::new(OnceLock::new());
            let answer = fork_and_prompt(opts, parent, settings, question, id.clone()).await;
            if let Some(id) = id.get() {
                clean(&binary, &invocation.env, dir.path(), id).await;
            }
            answer
        }),
        smol::Task::detach,
    );
    (&mut *task).await
}

async fn clean(binary: &Path, env: &crate::LaunchEnv, cwd: &Path, id: &acp::SessionId) {
    if !uuid::Uuid::try_parse(&id.0).is_ok_and(|uuid| uuid.to_string() == id.0.as_ref()) {
        log::warn!("Antigravity returned an unrecognized side question session ID");
        return;
    }
    let mut cmd = crate::process::command(binary);
    cmd.args(["conversations", "clean", "--yes", &id.0])
        .envs(env.pairs(ProviderKind::Antigravity))
        .current_dir(cwd);
    let cleaned = smol::future::or(
        async {
            crate::process::tree_output(cmd)
                .await
                .is_ok_and(|out| out.status.success())
        },
        async {
            smol::Timer::after(Duration::from_secs(5)).await;
            false
        },
    )
    .await;
    if !cleaned {
        log::warn!(
            "Antigravity could not remove the side question session {}",
            id.0
        );
    }
}

async fn fork_and_prompt(
    opts: SessionOptions,
    parent: acp::SessionId,
    settings: Vec<(acp::SessionConfigId, String)>,
    question: String,
    created: Arc<OnceLock<acp::SessionId>>,
) -> Result<SideAnswer, AgentError> {
    let cwd = opts.cwd.clone();
    acp_session::query(
        ProviderKind::Antigravity,
        Antigravity::default(),
        opts,
        async move |connection, init| {
            if init.agent_capabilities.session_capabilities.fork.is_none() {
                return Err(AgentError::Provider(
                    "Update agy to a version that supports session/fork to ask a side question."
                        .into(),
                ));
            }
            let request = acp::ForkSessionRequest::new(parent.clone(), cwd).meta(
                serde_json::Map::from_iter([("disableBuiltInTools".into(), json!(true))]),
            );
            let fork = sign_in_and_retry(connection, || connection.call(request.clone()))
                .await
                .map_err(|err| AgentError::Provider(describe(&err)))?;
            let id = fork.session_id;
            if id.0.trim().is_empty() || id.0.eq_ignore_ascii_case(&parent.0) {
                return Err(AgentError::Protocol(
                    "Antigravity did not return a separate session.".into(),
                ));
            }
            let _ = created.set(id.clone());
            let answer = prompt(connection, &id, settings, question).await;
            close_session(connection, init, &id).await;
            answer
        },
    )
    .await
}

async fn prompt(
    connection: &Connection,
    id: &acp::SessionId,
    settings: Vec<(acp::SessionConfigId, String)>,
    question: String,
) -> Result<SideAnswer, AgentError> {
    let text = Arc::new(Mutex::new(String::new()));
    let _guard = connection
        .add_dynamic_handler(Answer {
            id: id.clone(),
            text: text.clone(),
        })
        .map_err(|err| AgentError::Protocol(describe(&err)))?;
    for (option, value) in settings {
        connection
            .call(acp::SetSessionConfigOptionRequest::new(
                id.clone(),
                option,
                acp::SessionConfigOptionValue::value_id(acp::SessionConfigValueId::new(value)),
            ))
            .await
            .map_err(|err| AgentError::Provider(describe(&err)))?;
    }
    let response = connection
        .call(acp::PromptRequest::new(
            id.clone(),
            vec![acp::ContentBlock::Text(acp::TextContent::new(question))],
        ))
        .await;
    let (status, error) = prompt_status(&response);
    if status != TurnStatus::Completed {
        return Err(AgentError::Provider(error.unwrap_or_else(|| {
            "Antigravity cancelled the side question.".into()
        })));
    }
    let text = std::mem::take(&mut *text.lock_recover());
    Ok(SideAnswer {
        text: (!text.trim().is_empty()).then_some(text),
        instructions: Some(INSTRUCTIONS.to_owned()),
    })
}

struct Answer {
    id: acp::SessionId,
    text: Arc<Mutex<String>>,
}

impl sdk::HandleDispatchFrom<sdk::Agent> for Answer {
    async fn handle_dispatch_from(
        &mut self,
        message: Dispatch,
        _: sdk::ConnectionTo<sdk::Agent>,
    ) -> Result<Handled<Dispatch>, sdk::Error> {
        match message {
            Dispatch::Notification(message) if message.method == "session/update" => {
                if let Ok(notification) =
                    serde_json::from_value::<acp::SessionNotification>(message.params)
                    && notification.session_id == self.id
                    && let acp::SessionUpdate::AgentMessageChunk(chunk) = notification.update
                    && let acp::ContentBlock::Text(text) = chunk.content
                {
                    self.text.lock_recover().push_str(&text.text);
                }
            }
            Dispatch::Request(request, responder) => match request.method.as_str() {
                "session/request_permission" => {
                    responder.respond(json!({"outcome":{"outcome":"cancelled"}}))?
                }
                super::questions::METHOD => responder.respond(json!({"action":"cancel"}))?,
                _ => responder.respond_with_error(sdk::Error::request_cancelled())?,
            },
            message => {
                return Ok(Handled::No {
                    message,
                    retry: false,
                });
            }
        }
        Ok(Handled::Yes)
    }

    fn describe_chain(&self) -> impl std::fmt::Debug {
        "Antigravity side question"
    }
}

#[cfg(test)]
mod tests;
