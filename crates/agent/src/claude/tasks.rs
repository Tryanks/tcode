use super::workflow::is_workflow_task;
use super::*;

pub(super) fn background_command_ended(
    tool_use_id: &str,
    command: String,
    output: String,
    status: ItemStatus,
) -> AgentEvent {
    AgentEvent::ItemCompleted(ThreadItem::new(
        tool_use_id,
        ItemContent::command(
            command,
            output,
            (status == ItemStatus::Completed).then_some(0),
            status,
        ),
    ))
}

pub(super) type OutputReply = smol::channel::Sender<Result<crate::BackgroundOutput, String>>;

pub(super) enum OutputReader {
    Client(OutputReply),
    Ended {
        tool_use_id: String,
        command: String,
        launched: String,
        status: ItemStatus,
    },
}

fn task_output(response: &Value) -> Result<crate::BackgroundOutput, String> {
    if response.str_at("subtype") == Some("error") {
        return Err(response
            .str_owned("error")
            .unwrap_or_else(|| response.to_string()));
    }
    let text = response
        .str_ptr("/response/output")
        .ok_or_else(|| response.to_string())?;
    Ok(crate::BackgroundOutput {
        text: crate::strip_ansi(text).to_string(),
        truncated: response
            .pointer("/response/truncated")
            .and_then(Value::as_bool)
            .unwrap_or_default(),
    })
}

impl Mapper {
    pub(super) fn read_task_output(&mut self, task_id: &str, reader: OutputReader) -> Value {
        let msg = self.control_request(json!({
            "subtype": "get_task_output",
            "task_id": task_id,
        }));
        self.pending_task_outputs.insert(
            msg["request_id"].as_str().unwrap_or_default().to_owned(),
            reader,
        );
        msg
    }

    pub(super) fn read_ended_output(
        &mut self,
        task_id: &str,
        tool_use_id: &str,
        command: &str,
        launched: &str,
        status: ItemStatus,
    ) {
        let request = self.read_task_output(
            task_id,
            OutputReader::Ended {
                tool_use_id: tool_use_id.to_owned(),
                command: command.to_owned(),
                launched: launched.to_owned(),
                status,
            },
        );
        self.outgoing.push(request);
    }

    pub(super) fn on_task_output(
        &mut self,
        reader: OutputReader,
        response: &Value,
    ) -> Vec<AgentEvent> {
        let output = task_output(response);
        match reader {
            OutputReader::Client(reply) => {
                let _ = reply.try_send(output);
                Vec::new()
            }
            OutputReader::Ended {
                tool_use_id,
                command,
                launched,
                status,
            } => match output {
                Ok(output) if !output.text.is_empty() => vec![background_command_ended(
                    &tool_use_id,
                    command,
                    format!("{launched}\n\n{}", output.text),
                    status,
                )],
                Ok(_) => Vec::new(),
                Err(error) => {
                    log::debug!("claude: the output of {tool_use_id} could not be read: {error}");
                    Vec::new()
                }
            },
        }
    }

    pub(super) fn on_task_started(&mut self, msg: &Value) -> Vec<AgentEvent> {
        let Some(tool_use_id) = msg.str_at("tool_use_id") else {
            return Vec::new();
        };
        if is_workflow_task(msg) {
            return self.on_workflow_started(msg, tool_use_id);
        }
        let mut parent_id = tool_use_id.to_owned();
        if let Some(task_id) = msg.str_at("task_id") {
            parent_id = self
                .task_tools
                .entry(task_id.to_owned())
                .or_insert(parent_id)
                .clone();
            if msg.str_at("task_type") != Some("local_bash") {
                self.tailed.insert(parent_id.clone());
                self.tail_requests.push(TailRequest::Start {
                    parent_id: parent_id.clone(),
                    task_id: task_id.to_owned(),
                    session_id: self.frame_session_id(msg),
                });
            }
        }
        if self.deferred_background_moves.remove(tool_use_id) && !msg.flag("is_backgrounded") {
            let request = self.move_to_background_request(tool_use_id.to_owned());
            self.outgoing.push(request);
        }
        let spawner = msg
            .str_at("parent_task_id")
            .and_then(|task_id| self.task_tools.get(task_id))
            .filter(|_| msg.str_at("task_type") == Some("local_agent"))
            .cloned();
        if let Some(spawner) = &spawner {
            match self.tool_items.get_mut(&parent_id) {
                Some(ToolItem::Subagent { parent_item_id, .. }) => {
                    *parent_item_id = Some(spawner.clone());
                }
                Some(_) => {}
                None => {
                    if let Some(tool) =
                        ToolItem::subagent(&spawned_subagent(msg), Some(spawner.clone()))
                    {
                        self.tool_items.insert(parent_id.clone(), tool);
                    }
                }
            }
        }
        let mut events = self.update_subagent(&parent_id, ItemStatus::InProgress, None);
        if let Some((from, to)) = msg
            .str_at("task_id")
            .and_then(|task_id| self.subagent_worktrees.remove(task_id))
        {
            events.push(AgentEvent::SessionMoved {
                from,
                to,
                parent_item_id: Some(parent_id.clone()),
            });
        }
        if spawner.is_some() && msg.flag("is_backgrounded") {
            events.push(AgentEvent::ItemBackgrounded {
                item_id: parent_id,
                parent_item_id: spawner,
            });
        }
        events.extend(self.link_background_tasks());
        events
    }

    pub(super) fn on_background_tasks_changed(&mut self, msg: &Value) -> Vec<AgentEvent> {
        let now = crate::now_unix_millis();
        let current = msg
            .arr_slice("tasks")
            .iter()
            .filter_map(|task| {
                let id = task.str_at("task_id")?;
                let known = self.background_tasks.iter().find(|known| known.id == id);
                Some(crate::BackgroundTask {
                    id: id.to_owned(),
                    name: task.str_at("description").unwrap_or(id).to_owned(),
                    kind: match task.str_at("task_type") {
                        Some("local_bash") => crate::BackgroundKind::Command,
                        Some("local_agent" | "remote_agent" | "in_process_teammate") => {
                            crate::BackgroundKind::Agent
                        }
                        _ => crate::BackgroundKind::Other,
                    },
                    item_id: self.task_tools.get(id).cloned(),
                    started_at: known.map_or(now, |known| known.started_at),
                    started_reported: false,
                })
            })
            .collect::<Vec<_>>();
        let had_background_tasks = !self.background_tasks.is_empty();
        self.background_tasks = current;
        let list = AgentEvent::BackgroundTaskList {
            tasks: self.background_tasks.clone(),
        };
        self.background_drain_withheld = self.background_tasks.is_empty() && had_background_tasks;
        if self.background_drain_withheld {
            vec![list]
        } else {
            vec![
                list,
                AgentEvent::BackgroundTasksChanged {
                    count: self.background_tasks.len(),
                },
            ]
        }
    }

    pub(super) fn on_task_updated(&mut self, msg: &Value) -> Vec<AgentEvent> {
        let Some(task_id) = msg.str_at("task_id") else {
            return Vec::new();
        };
        let Some(tool_use_id) = self.task_tools.get(task_id).cloned() else {
            return Vec::new();
        };
        let Some(status) = msg.str_ptr("/patch/status") else {
            return Vec::new();
        };
        let status = match status {
            "completed" => ItemStatus::Completed,
            "failed" => ItemStatus::Failed,
            "killed" => ItemStatus::Interrupted,
            _ => ItemStatus::InProgress,
        };
        self.update_subagent(&tool_use_id, status, None)
    }

    pub(super) fn on_task_notification(&mut self, msg: &Value) -> Vec<AgentEvent> {
        if let Some(events) = self.finish_workflow_run(msg) {
            return events;
        }
        let task_id = msg.str_owned("task_id");
        let tool_use_id = task_id
            .as_ref()
            .and_then(|task_id| self.task_tools.get(task_id).cloned())
            .or_else(|| msg.str_owned("tool_use_id"));
        let Some(tool_use_id) = tool_use_id else {
            return Vec::new();
        };
        if let Some(path) = msg.non_empty_str("output_file") {
            self.tail_requests.push(TailRequest::PreferPath {
                parent_id: tool_use_id.clone(),
                path: PathBuf::from(path),
            });
        }
        self.tail_requests.push(TailRequest::Stop {
            parent_id: tool_use_id.clone(),
        });
        let status = match msg.str_at("status") {
            Some("completed") => ItemStatus::Completed,
            Some("stopped") => ItemStatus::Interrupted,
            _ => ItemStatus::Failed,
        };
        let summary = handback_summary(
            msg.get("handback"),
            msg.get("handback_report"),
            msg.str_owned("summary"),
        );
        match self.tool_items.get_mut(&tool_use_id) {
            Some(ToolItem::Command {
                command,
                stage: CommandStage::Backgrounded { output },
            }) => {
                let (command, output) = (command.clone(), output.clone());
                self.tool_items.remove(&tool_use_id);
                if let Some(task_id) = &task_id {
                    self.read_ended_output(task_id, &tool_use_id, &command, &output, status);
                }
                let event = background_command_ended(&tool_use_id, command, output, status);
                vec![event]
            }
            Some(ToolItem::Command { stage, .. }) => {
                *stage = CommandStage::EndedBeforeResult(status);
                Vec::new()
            }
            _ => self.update_subagent(&tool_use_id, status, summary),
        }
    }

    pub(super) fn subagent_progress(&self, msg: &Value) -> Option<AgentEvent> {
        let item_id = self.task_tools.get(msg.str_at("task_id")?)?;
        if !matches!(
            self.tool_items.get(item_id),
            Some(ToolItem::Subagent { .. })
        ) {
            return None;
        }
        Some(AgentEvent::SubagentProgressed {
            item_id: item_id.clone(),
            progress: crate::SubagentProgress {
                tokens: msg.u64_ptr("/usage/total_tokens")?,
                tool_uses: msg.u64_ptr("/usage/tool_uses")?,
                last_tool: msg.str_owned("last_tool_name"),
                summary: msg.str_owned("summary"),
            },
        })
    }

    pub(super) fn update_subagent(
        &mut self,
        tool_use_id: &str,
        status: ItemStatus,
        summary: Option<String>,
    ) -> Vec<AgentEvent> {
        let Some(tool) = self.tool_items.get_mut(tool_use_id) else {
            return Vec::new();
        };
        let ToolItem::Subagent {
            status: saved_status,
            summary: saved_summary,
            in_run,
            parent_item_id,
            ..
        } = tool
        else {
            return Vec::new();
        };
        if summary.is_some() {
            *saved_summary = summary;
        }
        *saved_status = status;
        let ended_in_run = in_run.is_some() && status != ItemStatus::InProgress;
        let parent_item_id = parent_item_id.clone();
        let content = tool
            .subagent_content()
            .expect("the item was matched as a subagent");
        let item = ThreadItem::child(tool_use_id, parent_item_id, content);
        let event = if ended_in_run {
            AgentEvent::ItemCompleted(item)
        } else {
            AgentEvent::ItemUpdated(item)
        };
        if status == ItemStatus::InProgress {
            self.pending_subagent_terminals.remove(tool_use_id);
            vec![event]
        } else {
            self.gate_subagent_terminal(tool_use_id, event)
        }
    }

    pub(super) fn gate_subagent_terminal(
        &mut self,
        tool_use_id: &str,
        event: AgentEvent,
    ) -> Vec<AgentEvent> {
        if self.tailed.contains(tool_use_id) {
            self.pending_subagent_terminals
                .insert(tool_use_id.to_owned(), event);
            Vec::new()
        } else {
            vec![event]
        }
    }

    pub(super) fn fold_child_events(&mut self, events: Vec<AgentEvent>) -> Vec<AgentEvent> {
        let mut out = Vec::new();
        for event in events {
            if !self.advance_child_item(&event) {
                continue;
            }
            let event = match event {
                AgentEvent::ItemCompleted(mut item)
                    if item
                        .id
                        .rsplit(':')
                        .next()
                        .is_some_and(|call| self.denied_calls.remove(call)) =>
                {
                    item.content.set_status(ItemStatus::Declined);
                    AgentEvent::ItemCompleted(item)
                }
                event => event,
            };
            match &event {
                AgentEvent::ItemStarted(item)
                    if matches!(item.content, ItemContent::Subagent { .. }) =>
                {
                    if let Some(tool) =
                        ToolItem::subagent(&item.content, item.parent_item_id.clone())
                    {
                        self.tool_items.entry(item.id.clone()).or_insert(tool);
                    }
                    out.push(event);
                }
                AgentEvent::ItemCompleted(item)
                    if matches!(item.content, ItemContent::Subagent { .. })
                        && matches!(
                            self.tool_items.get(&item.id),
                            Some(ToolItem::Subagent { .. })
                        ) =>
                {
                    let mut item = item.clone();
                    let id = item.id.clone();
                    if let (
                        Some(ToolItem::Subagent {
                            summary: Some(notified),
                            ..
                        }),
                        ItemContent::Subagent { summary, .. },
                    ) = (self.tool_items.remove(&id), &mut item.content)
                    {
                        *summary = Some(notified);
                    }
                    out.extend(self.gate_subagent_terminal(&id, AgentEvent::ItemCompleted(item)));
                }
                _ => out.push(event),
            }
        }
        out
    }

    pub(super) fn advance_child_item(&mut self, event: &AgentEvent) -> bool {
        let (item, stage) = match event {
            AgentEvent::ItemStarted(item) => (item, ChildItemStage::Started),
            AgentEvent::ItemUpdated(item) => (
                item,
                ChildItemStage::Updated(Box::new(item.content.clone())),
            ),
            AgentEvent::ItemCompleted(item) => (item, ChildItemStage::Completed),
            _ => return true,
        };
        match (self.child_items.get(&item.id), &stage) {
            (Some(ChildItemStage::Completed), _) | (Some(_), ChildItemStage::Started) => false,
            (Some(ChildItemStage::Updated(previous)), ChildItemStage::Updated(content))
                if previous == content =>
            {
                false
            }
            _ => {
                self.child_items.insert(item.id.clone(), stage);
                true
            }
        }
    }

    pub(crate) fn on_tail_notice(&mut self, notice: SubagentTailNotice) -> Vec<AgentEvent> {
        let mut events = match notice.model {
            Some((model, effort)) => self.note_subagent_model(&notice.parent_id, model, effort),
            None => Vec::new(),
        };
        events.extend(self.fold_child_events(notice.events));
        if notice.stopped {
            let reopened = self.reopened_workflow_tail(&notice.parent_id);
            if reopened.is_empty() {
                self.tailed.remove(&notice.parent_id);
                events.extend(self.pending_subagent_terminals.remove(&notice.parent_id));
            }
            self.tail_requests.extend(reopened);
        }
        events
    }

    pub(super) fn take_pending_subagent_terminals(&mut self) -> Vec<AgentEvent> {
        self.tailed.clear();
        std::mem::take(&mut self.pending_subagent_terminals)
            .into_values()
            .collect()
    }

    pub(crate) fn note_subagent_model(
        &mut self,
        tool_use_id: &str,
        model: Option<String>,
        effort: Option<String>,
    ) -> Vec<AgentEvent> {
        let Some(ToolItem::Subagent {
            status,
            model: saved_model,
            effort: saved_effort,
            ..
        }) = self.tool_items.get_mut(tool_use_id)
        else {
            return Vec::new();
        };
        let model = model.or_else(|| saved_model.clone());
        let effort = effort.or_else(|| saved_effort.clone());
        if model == *saved_model && effort == *saved_effort {
            return Vec::new();
        }
        *saved_model = model;
        *saved_effort = effort;
        let status = *status;
        self.update_subagent(tool_use_id, status, None)
    }
}
