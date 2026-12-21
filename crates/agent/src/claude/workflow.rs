use std::collections::BTreeMap;

use super::*;

const WORKFLOW_TOOL: &str = "Workflow";
const WORKFLOW_TASK: &str = "local_workflow";
const WORKFLOW_AGENT_TYPE: &str = "workflow-subagent";

#[derive(Default)]
pub(super) struct WorkflowRun {
    call: Option<(String, Value)>,
    transcript_dir: Option<PathBuf>,
    agents: BTreeMap<u64, WorkflowAgent>,
}

#[derive(Default)]
struct WorkflowAgent {
    transcript: Option<String>,
    closed: bool,
}

pub(super) fn is_workflow_task(msg: &Value) -> bool {
    msg.str_at("task_type") == Some(WORKFLOW_TASK)
}

pub(super) fn launched_workflow(msg: &Value) -> bool {
    msg.str_ptr("/tool_use_result/status") == Some("async_launched")
        && msg.str_ptr("/tool_use_result/taskType") == Some(WORKFLOW_TASK)
}

fn agent_item_id(run_id: &str, index: u64) -> String {
    format!("{run_id}:{index}")
}

fn agent_state(entry: &Value) -> (ItemStatus, Option<String>) {
    let text = |key| entry.non_empty_str(key).map(str::to_owned);
    match entry.str_at("state") {
        Some("done") => (ItemStatus::Completed, text("resultPreview")),
        Some("error") if entry.non_empty_str("endedWithRun").is_some() => {
            (ItemStatus::Interrupted, text("error"))
        }
        Some("error") => (ItemStatus::Failed, text("error")),
        _ => (ItemStatus::InProgress, None),
    }
}

impl Mapper {
    fn begin_workflow_run(
        &mut self,
        run_id: &str,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Vec<AgentEvent> {
        if self.workflow_runs.contains_key(run_id) {
            return Vec::new();
        }
        let Some(ToolItem::Tool { name: tool, input }) = self.tool_items.get(run_id) else {
            return Vec::new();
        };
        if tool != WORKFLOW_TOOL {
            return Vec::new();
        }
        let call = (tool.clone(), input.clone());
        let content = ItemContent::Subagent {
            agent_type: name
                .filter(|name| !name.is_empty())
                .unwrap_or(tool)
                .to_owned(),
            description: description.unwrap_or_default().to_owned(),
            status: ItemStatus::InProgress,
            summary: None,
            model: None,
            effort: None,
        };
        if let Some(subagent) = ToolItem::subagent(&content, None) {
            self.tool_items.insert(run_id.to_owned(), subagent);
        }
        let (_, started) = ToolItem::started(call.0.clone(), call.1.clone());
        self.workflow_runs.insert(
            run_id.to_owned(),
            WorkflowRun {
                call: Some(call),
                ..WorkflowRun::default()
            },
        );
        vec![
            AgentEvent::ItemUpdated(ThreadItem::new(run_id, content)),
            AgentEvent::ItemStarted(ThreadItem::child(
                format!("{run_id}:call"),
                Some(run_id.to_owned()),
                started,
            )),
        ]
    }

    pub(super) fn on_workflow_started(
        &mut self,
        msg: &Value,
        tool_use_id: &str,
    ) -> Vec<AgentEvent> {
        if let Some(task_id) = msg.str_at("task_id") {
            self.task_tools
                .insert(task_id.to_owned(), tool_use_id.to_owned());
        }
        let mut events = self.begin_workflow_run(
            tool_use_id,
            msg.str_at("workflow_name"),
            msg.str_at("description"),
        );
        events.extend(self.link_background_tasks());
        events
    }

    pub(super) fn workflow_launched(&mut self, run_id: &str, msg: &Value) -> Vec<AgentEvent> {
        let mut events = self.begin_workflow_run(
            run_id,
            msg.str_ptr("/tool_use_result/workflowName"),
            msg.str_ptr("/tool_use_result/summary"),
        );
        if let Some(run) = self.workflow_runs.get_mut(run_id) {
            run.transcript_dir = msg
                .str_ptr("/tool_use_result/transcriptDir")
                .filter(|dir| !dir.is_empty())
                .map(PathBuf::from);
        }
        if let Some(task_id) = msg.str_ptr("/tool_use_result/taskId") {
            self.task_tools
                .insert(task_id.to_owned(), run_id.to_owned());
            events.extend(self.link_background_tasks());
        }
        events
    }

    pub(super) fn is_workflow_run(&self, run_id: &str) -> bool {
        self.workflow_runs.contains_key(run_id)
    }

    pub(super) fn workflow_call_finished(
        &mut self,
        run_id: &str,
        block: &Value,
        tool_use_result: Option<&Value>,
    ) -> Option<AgentEvent> {
        let (name, input) = self.workflow_runs.get_mut(run_id)?.call.take()?;
        let content = ToolItem::Tool { name, input }.finished(block, tool_use_result);
        Some(AgentEvent::ItemCompleted(ThreadItem::child(
            format!("{run_id}:call"),
            Some(run_id.to_owned()),
            content,
        )))
    }

    fn workflow_run_of(&self, msg: &Value) -> Option<String> {
        let run_id = msg.str_owned("tool_use_id").or_else(|| {
            msg.str_at("task_id")
                .and_then(|task_id| self.task_tools.get(task_id))
                .cloned()
        })?;
        self.workflow_runs.contains_key(&run_id).then_some(run_id)
    }

    pub(super) fn on_task_progress(&mut self, msg: &Value) -> Vec<AgentEvent> {
        let Some(entries) = msg.get("workflow_progress").and_then(Value::as_array) else {
            return Vec::new();
        };
        let Some(run_id) = self.workflow_run_of(msg) else {
            return Vec::new();
        };
        let session_id = self.frame_session_id(msg);
        self.fold_workflow_progress(&run_id, entries, &session_id)
    }

    pub(super) fn finish_workflow_run(&mut self, msg: &Value) -> Option<Vec<AgentEvent>> {
        let run_id = self.workflow_run_of(msg)?;
        let session_id = self.frame_session_id(msg);
        let mut events = Vec::new();
        if let Some(entries) = msg.get("workflow_progress").and_then(Value::as_array) {
            events.extend(self.fold_workflow_progress(&run_id, entries, &session_id));
        }
        let run = self.workflow_runs.remove(&run_id).unwrap_or_default();
        for (index, agent) in run.agents {
            let item_id = agent_item_id(&run_id, index);
            if matches!(
                self.tool_items.get(&item_id),
                Some(ToolItem::Subagent {
                    status: ItemStatus::InProgress,
                    ..
                })
            ) {
                events.extend(self.update_subagent(&item_id, ItemStatus::Interrupted, None));
            }
            if agent.transcript.is_some() && !agent.closed {
                self.tail_requests
                    .push(TailRequest::Drain { parent_id: item_id });
            }
        }
        let status = match msg.str_at("status") {
            Some("completed") => ItemStatus::Completed,
            Some("stopped") => ItemStatus::Interrupted,
            _ => ItemStatus::Failed,
        };
        let summary = msg.non_empty_str("summary").map(str::to_owned);
        events.extend(self.update_subagent(&run_id, status, summary));
        Some(events)
    }

    pub(super) fn reopened_workflow_tail(&self, item_id: &str) -> Vec<TailRequest> {
        for (run_id, run) in &self.workflow_runs {
            for (index, agent) in &run.agents {
                if agent.closed || agent_item_id(run_id, *index) != item_id {
                    continue;
                }
                let Some(agent_id) = &agent.transcript else {
                    return Vec::new();
                };
                let mut requests = vec![TailRequest::Start {
                    parent_id: item_id.to_owned(),
                    task_id: agent_id.clone(),
                    session_id: self.session_id.clone().unwrap_or_default(),
                }];
                if let Some(dir) = &run.transcript_dir {
                    requests.push(TailRequest::PreferPath {
                        parent_id: item_id.to_owned(),
                        path: dir.join(format!("agent-{agent_id}.jsonl")),
                    });
                }
                return requests;
            }
        }
        Vec::new()
    }

    fn fold_workflow_progress(
        &mut self,
        run_id: &str,
        entries: &[Value],
        session_id: &str,
    ) -> Vec<AgentEvent> {
        let mut events = Vec::new();
        for entry in entries {
            if entry.str_at("type") != Some("workflow_agent") {
                continue;
            }
            let Some(index) = entry.get("index").and_then(Value::as_u64) else {
                continue;
            };
            let item_id = agent_item_id(run_id, index);
            let agent_id = entry.non_empty_str("agentId");
            let (status, summary) = agent_state(entry);
            let agent_type = entry
                .non_empty_str("phaseTitle")
                .unwrap_or(WORKFLOW_AGENT_TYPE)
                .to_owned();
            let description = entry.str_at("label").unwrap_or_default().to_owned();
            let model = entry.non_empty_str("model").map(str::to_owned);
            let changed = match self.tool_items.get_mut(&item_id) {
                Some(ToolItem::Subagent {
                    agent_type: known_type,
                    description: known_description,
                    status: known_status,
                    summary: known_summary,
                    model: known_model,
                    ..
                }) => {
                    let seeds_model = known_model.is_none() && model.is_some();
                    let changed = *known_status != status
                        || (summary.is_some() && *known_summary != summary)
                        || *known_type != agent_type
                        || *known_description != description
                        || seeds_model;
                    *known_type = agent_type;
                    *known_description = description;
                    if seeds_model {
                        *known_model = model;
                    }
                    changed
                }
                _ => {
                    let content = ItemContent::Subagent {
                        agent_type,
                        description,
                        status: ItemStatus::InProgress,
                        summary: None,
                        model,
                        effort: None,
                    };
                    if let Some(tool) = ToolItem::subagent(&content, Some(run_id.to_owned())) {
                        self.tool_items.insert(item_id.clone(), tool);
                    }
                    events.push(AgentEvent::ItemStarted(ThreadItem::child(
                        item_id.clone(),
                        Some(run_id.to_owned()),
                        content,
                    )));
                    status != ItemStatus::InProgress || summary.is_some()
                }
            };
            let Some(run) = self.workflow_runs.get_mut(run_id) else {
                continue;
            };
            let transcript_dir = run.transcript_dir.clone();
            let agent = run.agents.entry(index).or_default();
            let mut requests = Vec::new();
            let mut first_seen = None;
            if let Some(agent_id) = agent_id
                && agent.transcript.as_deref() != Some(agent_id)
            {
                requests.push(if agent.transcript.is_none() {
                    TailRequest::Start {
                        parent_id: item_id.clone(),
                        task_id: agent_id.to_owned(),
                        session_id: session_id.to_owned(),
                    }
                } else {
                    TailRequest::Follow {
                        parent_id: item_id.clone(),
                        task_id: agent_id.to_owned(),
                        session_id: session_id.to_owned(),
                    }
                });
                if let Some(dir) = transcript_dir {
                    requests.push(TailRequest::PreferPath {
                        parent_id: item_id.clone(),
                        path: dir.join(format!("agent-{agent_id}.jsonl")),
                    });
                }
                agent.transcript = Some(agent_id.to_owned());
                agent.closed = false;
                first_seen = Some(agent_id.to_owned());
            }
            let close =
                (status != ItemStatus::InProgress && agent.transcript.is_some() && !agent.closed)
                    .then(|| TailRequest::Drain {
                        parent_id: item_id.clone(),
                    });
            if close.is_some() {
                agent.closed = true;
            }
            if let Some(agent_id) = first_seen {
                self.tailed.insert(item_id.clone());
                self.task_tools.insert(agent_id.clone(), item_id.clone());
                if let Some((from, to)) = self.subagent_worktrees.remove(&agent_id) {
                    events.push(AgentEvent::SessionMoved {
                        from,
                        to,
                        parent_item_id: Some(item_id.clone()),
                    });
                }
            }
            self.tail_requests.extend(requests);
            if changed {
                events.extend(self.update_subagent(&item_id, status, summary));
            }
            self.tail_requests.extend(close);
        }
        events
    }
}
