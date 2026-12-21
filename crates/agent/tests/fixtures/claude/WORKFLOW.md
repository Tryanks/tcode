# Workflow fixtures

`workflow_run_trace.jsonl` and `workflow_stopped_trace.jsonl` were captured on
2026-12-21 from new Claude Code 2.1.353 sessions in empty temporary
directories: `claude --print --input-format stream-json --output-format
stream-json --verbose --replay-user-messages --permission-mode
bypassPermissions --allow-dangerously-skip-permissions --model sonnet
--settings '{"ultracode":true}'`, the first also with
`--include-partial-messages`. Each session got one prompt asking for a
Workflow script written for the probe:

- `workflow_run`: `scout-wrap`, two agents in phase Scout and one in phase
  Wrap, each told to reply with one word.
- `workflow_stopped`: `fail-stop`, an agent on the model
  `claude-does-not-exist-9`, an agent told to reply `ok`, and an agent told to
  run `sleep 90`; a `stop_task` control request for the run was sent once that
  agent had started.

Kept from stdout, in order: the `Workflow` `tool_use` and `tool_result`
blocks, in their lines' `type`, `message` (`id`, `role`), `parent_tool_use_id`,
`session_id`, `uuid` and `tool_use_result`, and every
`background_tasks_changed`, `task_started`, `task_progress`, `task_updated`
and `task_notification` line whole. Everything else was left out.

The directories hold, for each agent, the `user` and `assistant` rows of
`subagents/workflows/<runId>/agent-<agentId>.jsonl`, with only `type`, `uuid`,
`parentUuid`, `isSidechain`, `agentId`, `isApiErrorMessage`, `toolUseResult`,
`timestamp` and the message's `id`, `role`, `model`, `content` and
`stop_reason` kept. The CLI writes these files in batches about 100 ms apart,
so a row can reach the file after the frame that reports its agent done or
stopped: the `long` agent's last two rows are stamped after every frame of its
run.

Session, event, message, tool-use, task, run and agent ids are zero UUIDs or
zero-padded serials that keep their prefix and length, mapped consistently
across the traces and transcripts. Paths are `/home/user/.claude/projects/
-home-user-project/<session>` and `/tmp/claude-1000/-home-user-project/
<session>`. Timestamps, models, usage numbers and the probe prompts are as
recorded.
