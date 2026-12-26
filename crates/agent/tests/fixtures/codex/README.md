# Codex app-server fixtures

- `v2_messages.jsonl`: written by hand in the shape given by the
  codex-cli 0.167.0 app-server protocol, generated with
  `codex app-server generate-ts --experimental`:
  `v2/FileChangeRequestApprovalParams.ts`. Ids and times are invented.
- `mcp_tool_results.jsonl`: `item/completed` notifications of `mcpToolCall`
  items in the shape an app-server session sent them (`df411764c`; the
  `mcpToolCall` item of `v2/ThreadItem.ts`, with the `_meta` keys it
  carried). The content is invented: ids, titles, code, app ids and the
  query are made up, and the image is a 1x1 JPEG.
- The inline notifications in
  `compaction_notifications_do_not_append_developer_messages` use
  codex-cli 0.178.0's `v2/ItemStartedNotification.ts` and
  `v2/ItemCompletedNotification.ts` with the `contextCompaction` item from
  `v2/ThreadItem.ts`. The IDs, timestamps and text are invented.
