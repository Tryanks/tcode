use std::collections::BTreeMap;

use crate::{RunPlace, Workflow, WorkflowPhase};

use super::*;

const WORKFLOW_TASK: &str = "local_workflow";
const WORKFLOW_AGENT_TYPE: &str = "workflow-subagent";

pub(super) struct WorkflowRun {
    tool: String,
    input: Value,
    output: Option<String>,
    workflow: Workflow,
    transcript_dir: Option<PathBuf>,
    agents: BTreeMap<u64, WorkflowAgent>,
}

#[derive(Default)]
struct WorkflowAgent {
    transcript: Option<String>,
    closed: bool,
}

impl WorkflowRun {
    fn item(&self, run_id: &str, status: ItemStatus) -> ThreadItem {
        ThreadItem::new(
            run_id,
            ItemContent::ToolCall {
                image_reads: Vec::new(),
                name: self.tool.clone(),
                input: self.input.clone(),
                output: self.output.clone(),
                status,
                family: None,
                workflow: Some(Box::new(self.workflow.clone())),
            },
        )
    }

    fn fold_phases(&mut self, entries: &[Value]) -> bool {
        let mut changed = false;
        for entry in entries {
            if entry.str_at("type") != Some("workflow_phase") {
                continue;
            }
            let (Some(index), Some(title)) = (entry.u64_at("index"), entry.str_at("title")) else {
                continue;
            };
            let phases = &mut self.workflow.phases;
            match phases.iter_mut().find(|phase| phase.index == index) {
                Some(phase) if phase.title == title => continue,
                Some(phase) => phase.title = title.to_owned(),
                None => phases.push(WorkflowPhase {
                    index,
                    title: title.to_owned(),
                }),
            }
            changed = true;
        }
        changed
    }
}

pub(super) fn is_workflow_task(msg: &Value) -> bool {
    msg.str_at("task_type") == Some(WORKFLOW_TASK)
}

pub(super) fn launched_workflow(msg: &Value) -> bool {
    msg.str_ptr("/tool_use_result/status") == Some("async_launched")
        && msg.str_ptr("/tool_use_result/taskType") == Some(WORKFLOW_TASK)
}

fn agent_state(entry: &Value) -> Option<(ItemStatus, Option<String>)> {
    let text = |key| entry.non_empty_str(key).map(str::to_owned);
    Some(match entry.str_at("state")? {
        "done" => (ItemStatus::Completed, text("resultPreview")),
        "error" if entry.non_empty_str("endedWithRun").is_some() => {
            (ItemStatus::Interrupted, text("error"))
        }
        "error" => (ItemStatus::Failed, text("error")),
        _ => (ItemStatus::InProgress, None),
    })
}

impl Mapper {
    fn begin_workflow_run(
        &mut self,
        run_id: &str,
        name: Option<&str>,
        description: Option<&str>,
    ) -> Vec<AgentEvent> {
        let Some(ToolItem::Tool { name: tool, input }) = self.tool_items.get(run_id) else {
            return Vec::new();
        };
        let run = WorkflowRun {
            tool: tool.clone(),
            input: input.clone(),
            output: None,
            workflow: Workflow {
                name: name.unwrap_or_default().to_owned(),
                description: description.unwrap_or_default().to_owned(),
                phases: Vec::new(),
                summary: None,
            },
            transcript_dir: None,
            agents: BTreeMap::new(),
        };
        let started = AgentEvent::ItemUpdated(run.item(run_id, ItemStatus::InProgress));
        self.tool_items.remove(run_id);
        self.workflow_runs.insert(run_id.to_owned(), run);
        vec![started]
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

    pub(super) fn workflow_launched(
        &mut self,
        run_id: &str,
        block: &Value,
        msg: &Value,
    ) -> Vec<AgentEvent> {
        let launch = &msg["tool_use_result"];
        let mut events = self.begin_workflow_run(
            run_id,
            launch.str_at("workflowName"),
            launch.str_at("summary"),
        );
        let Some(run) = self.workflow_runs.get_mut(run_id) else {
            return events;
        };
        run.output =
            Some(ToolOutput::from_content(block.get("content").unwrap_or(&Value::Null)).text);
        run.transcript_dir = launch.non_empty_str("transcriptDir").map(PathBuf::from);
        events.push(AgentEvent::ItemUpdated(
            run.item(run_id, ItemStatus::InProgress),
        ));
        events.push(AgentEvent::ItemBackgrounded {
            item_id: run_id.to_owned(),
            parent_item_id: None,
        });
        if let Some(task_id) = launch.str_at("taskId") {
            self.task_tools
                .insert(task_id.to_owned(), run_id.to_owned());
            events.extend(self.link_background_tasks());
        }
        events
    }

    pub(super) fn names_workflow_run(&self, msg: &Value) -> bool {
        is_workflow_task(msg) || self.workflow_run_of(msg).is_some()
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
        let status = match msg.str_at("status") {
            Some("completed") => ItemStatus::Completed,
            Some("stopped") => ItemStatus::Interrupted,
            _ => ItemStatus::Failed,
        };
        let entries = msg.arr_slice("workflow_progress");
        let mut events = self.fold_workflow_progress(&run_id, entries, &session_id);
        let rows_missing = msg
            .u64_at("workflow_progress_omitted")
            .is_some_and(|omitted| omitted > 0);
        let mut run = self.workflow_runs.remove(&run_id)?;
        for (index, agent) in std::mem::take(&mut run.agents) {
            let item_id = RunPlace::item_id(&run_id, index);
            if matches!(
                self.tool_items.get(&item_id),
                Some(ToolItem::Subagent {
                    status: ItemStatus::InProgress,
                    ..
                })
            ) {
                let unreported = rows_missing
                    && !entries.iter().any(|entry| {
                        entry.str_at("type") == Some("workflow_agent")
                            && entry.u64_at("index") == Some(index)
                    });
                let ended = if unreported && status == ItemStatus::Completed {
                    ItemStatus::Completed
                } else {
                    ItemStatus::Interrupted
                };
                events.extend(self.update_subagent(&item_id, ended, None));
            }
            if agent.transcript.is_some() && !agent.closed {
                self.tail_requests
                    .push(TailRequest::Drain { parent_id: item_id });
            }
        }
        run.workflow.summary = msg.non_empty_str("summary").map(str::to_owned);
        events.push(AgentEvent::ItemCompleted(run.item(&run_id, status)));
        Some(events)
    }

    pub(super) fn reopened_workflow_tail(&self, item_id: &str) -> Vec<TailRequest> {
        for (run_id, run) in &self.workflow_runs {
            for (index, agent) in &run.agents {
                if agent.closed || RunPlace::item_id(run_id, *index) != item_id {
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
        if let Some(run) = self.workflow_runs.get_mut(run_id)
            && run.fold_phases(entries)
        {
            events.push(AgentEvent::ItemUpdated(
                run.item(run_id, ItemStatus::InProgress),
            ));
        }
        for entry in entries {
            if entry.str_at("type") == Some("workflow_agent")
                && let Some(index) = entry.u64_at("index")
            {
                events.extend(self.fold_workflow_agent(run_id, index, entry, session_id));
            }
        }
        events
    }

    fn fold_workflow_agent(
        &mut self,
        run_id: &str,
        index: u64,
        entry: &Value,
        session_id: &str,
    ) -> Vec<AgentEvent> {
        let Some(run) = self.workflow_runs.get_mut(run_id) else {
            return Vec::new();
        };
        let item_id = RunPlace::item_id(run_id, index);
        let agent = run.agents.entry(index).or_default();
        let agent_id = entry.non_empty_str("agentId");
        let new_agent_id = agent_id.filter(|id| agent.transcript.as_deref() != Some(*id));
        let retried = new_agent_id.is_some() && agent.transcript.is_some();
        let cached_from = new_agent_id
            .filter(|_| entry.flag("cached"))
            .and_then(|id| self.task_tools.get(id))
            .cloned();
        let reused = cached_from.is_some();

        let mut events = Vec::new();
        let known = self
            .tool_items
            .get(&item_id)
            .and_then(ToolItem::subagent_content);
        let tool = self
            .tool_items
            .entry(item_id.clone())
            .or_insert_with(|| ToolItem::Subagent {
                agent_type: WORKFLOW_AGENT_TYPE.to_owned(),
                description: String::new(),
                status: ItemStatus::InProgress,
                summary: None,
                model: None,
                effort: None,
                in_run: Some(RunPlace {
                    queued: true,
                    ..RunPlace::default()
                }),
                parent_item_id: Some(run_id.to_owned()),
            });
        let ToolItem::Subagent {
            agent_type,
            description,
            model,
            in_run: Some(place),
            ..
        } = tool
        else {
            return events;
        };
        if let Some(said) = entry.non_empty_str("agentType") {
            *agent_type = said.to_owned();
        }
        if let Some(said) = entry.non_empty_str("label") {
            *description = said.to_owned();
        }
        if model.is_none() {
            *model = entry.non_empty_str("model").map(str::to_owned);
        }
        place.phase = entry.u64_at("phaseIndex").or(place.phase);
        place.queued &= agent_id.is_none() && entry.get("startedAt").is_none();
        if new_agent_id.is_some() {
            place.cached_from = cached_from;
        }
        let known = known.or_else(|| {
            let content = tool.subagent_content()?;
            events.push(AgentEvent::ItemStarted(ThreadItem::child(
                item_id.clone(),
                Some(run_id.to_owned()),
                content.clone(),
            )));
            Some(content)
        });
        let ToolItem::Subagent {
            status,
            summary,
            in_run: Some(place),
            ..
        } = tool
        else {
            return events;
        };
        if retried {
            *summary = Some(String::new());
        }
        if let Some((said, text)) = agent_state(entry) {
            *status = said;
            if text.is_some() {
                *summary = text;
            }
        }
        let status = *status;
        let ended = status != ItemStatus::InProgress;
        if retried || !ended {
            place.tokens = None;
            place.tool_calls = None;
        }
        if ended {
            place.tokens = entry.u64_at("tokens").or(place.tokens);
            place.tool_calls = entry.u64_at("toolCalls").or(place.tool_calls);
        }
        let changed = tool.subagent_content() != known;

        if let Some(agent_id) = new_agent_id {
            agent.transcript = Some(agent_id.to_owned());
            agent.closed = reused;
        }
        let transcript = new_agent_id.filter(|_| !reused);
        let transcript_dir = run.transcript_dir.clone();
        let closes = ended && agent.transcript.is_some() && !agent.closed;
        agent.closed |= closes;

        if let Some(agent_id) = transcript {
            let (parent_id, task_id, session_id) =
                (item_id.clone(), agent_id.to_owned(), session_id.to_owned());
            self.tail_requests.push(if retried {
                TailRequest::Follow {
                    parent_id,
                    task_id,
                    session_id,
                }
            } else {
                TailRequest::Start {
                    parent_id,
                    task_id,
                    session_id,
                }
            });
            if let Some(dir) = transcript_dir {
                self.tail_requests.push(TailRequest::PreferPath {
                    parent_id: item_id.clone(),
                    path: dir.join(format!("agent-{agent_id}.jsonl")),
                });
            }
            self.tailed.insert(item_id.clone());
            self.task_tools.insert(agent_id.to_owned(), item_id.clone());
            if let Some((from, to)) = self.subagent_worktrees.remove(agent_id) {
                events.push(AgentEvent::SessionMoved {
                    from,
                    to,
                    parent_item_id: Some(item_id.clone()),
                });
            }
        }
        if changed {
            events.extend(self.update_subagent(&item_id, status, None));
        }
        if closes {
            self.tail_requests
                .push(TailRequest::Drain { parent_id: item_id });
        }
        events
    }
}
