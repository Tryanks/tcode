using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class ClaudeSession
{
    private readonly Dictionary<string, JsonObject> activeTools = [];
    private readonly Dictionary<string, string> taskTools = [];
    private readonly Dictionary<string, string> parents = [];
    private readonly Dictionary<string, (string From, string To)> childTrees = [];
    private readonly Dictionary<string, Task> tails = [];
    private readonly Dictionary<string, JsonObject> draining = [];
    private readonly HashSet<string> childRecords = [];
    private string? previousCwd;

    internal static JsonObject StartContent(string name, JsonObject input)
        => name switch
        {
            "Agent" or "Task" => new JsonObject
            {
                ["kind"] = "subagent", ["agent_type"] = input.Text("subagent_type") ?? "general-purpose",
                ["description"] = input.Text("description") ?? input.Text("prompt") ?? "", ["model"] = input.Text("model"),
                ["effort"] = input.Text("effort"), ["status"] = "in_progress"
            },
            "Bash" or "PowerShell" => CommandItem(input.Text("command") ?? "", ""),
            "Write" or "Edit" or "MultiEdit" or "NotebookEdit" =>
                new JsonObject { ["kind"] = "file_change", ["changes"] = Changes(name, input), ["status"] = "in_progress" },
            "ExitPlanMode" => new JsonObject { ["kind"] = "plan", ["markdown"] = input.Text("plan") ?? "" },
            "EnterPlanMode" => new JsonObject { ["kind"] = "plan_mode_entered", ["reason"] = input.Text("reason") },
            _ => ToolItem(name, input)
        };

    internal static JsonObject FinishContent(JsonObject item, JsonObject block, JsonObject? result, string status)
    {
        var kind = item.Text("kind");
        var name = item.Text("name") ?? "";
        item = item.Copy();
        var mapped = ToolItem(name, item["input"], block["content"], status);
        var output = mapped.Text("output");
        if (item.ContainsKey("status")) item["status"] = status;
        switch (kind)
        {
            case "subagent":
                item["summary"] = result.Text("status") == "async_launched" ? null : Handback(result, output) ?? item.Text("summary");
                break;
            case "command_execution":
                item["exit_code"] = result.Number("exitCode");
                if ((block.Flag("is_error") || status == "failed") && output?.StartsWith("Exit code ") == true)
                {
                    var parts = output.Split('\n', 2);
                    if (int.TryParse(parts[0]["Exit code ".Length..].Trim(), out int code))
                    {
                        item["exit_code"] = code;
                        output = parts.Length == 2 ? parts[1] : "";
                    }
                }
                item["output"] = output ?? "";
                break;
            case "file_change":
                item["output"] = string.IsNullOrEmpty(output) ? null : output;
                if (result?["structuredPatch"] is JsonArray patch)
                {
                    var diff = StructuredPatch(patch);
                    foreach (var change in item.Rows("changes"))
                    {
                        if (result.Text("filePath") is { } path) change["path"] = path;
                        if (diff is not null) change["diff"] = diff;
                    }
                }
                break;
            case "tool_call":
                item = mapped;
                if (name == "Read" && item.Object("family") is { } family)
                {
                    var file = result.Object("file");
                    var parsed = NumberedRead(output);
                    var first = file.Number("startLine") ?? parsed?.First;
                    if (first is not null) family["first_line"] = first;
                    if (file.Text("content") is "")
                    {
                        family["note"] = output;
                        item["output"] = "";
                    }
                    else if (parsed is { } lines && lines.First == first &&
                             (result is null || file.Text("content") == lines.Content))
                        item["output"] = lines.Content;
                }
                else if (name == "WebSearch" && item.Object("family") is { } web && result?["results"] is JsonArray)
                    web["links"] = result.Rows("results").SelectMany(row => row.Rows("content")).Where(link => link.Text("url") is not null)
                        .Select(link => new JsonObject { ["url"] = link.Text("url"), ["title"] = link.Text("title") ?? "" }).Copies();
                else if (name is "Glob" or "Grep" && item.Object("family") is { } search && result?["filenames"] is JsonArray)
                    search["hits"] = result.Strings("filenames").Select(path => new JsonObject { ["path"] = path }).Copies();
                break;
        }
        return item;
    }

    internal static JsonObject? CommandChanges(string id, JsonObject? result)
    {
        if (result.Object("bashEditDiff") is not { } edits) return null;
        var changes = new JsonArray();
        var known = new HashSet<string>();
        foreach (var file in edits.Rows("files"))
        {
            if (file.Text("filePath") is not { } path) continue;
            known.Add(path);
            changes.Add(new JsonObject
            {
                ["path"] = path, ["kind"] = file.Flag("created") ? "create" : file.Flag("deleted") ? "delete" : "modify",
                ["diff"] = file["hunks"] is JsonArray hunks ? StructuredPatch(hunks) : null
            });
        }
        foreach (var path in edits.Strings("changedFiles"))
            if (known.Add(path)) changes.Add(new JsonObject { ["path"] = path, ["kind"] = "changed", ["diff"] = null });
        return changes.Count == 0 ? null : new JsonObject
        {
            ["kind"] = "file_change", ["status"] = "completed", ["command"] = id, ["changes"] = changes
        };
    }

    private static string? StructuredPatch(JsonArray patch)
    {
        var lines = new List<string>();
        foreach (var hunk in patch)
        {
            if (hunk.Number("oldStart") is not { } start || hunk.Number("oldLines") is not { } count ||
                hunk.Number("newStart") is not { } next || hunk.Number("newLines") is not { } length ||
                hunk?["lines"] is not JsonArray) return null;
            lines.Add($"@@ -{start},{count} +{next},{length} @@");
            lines.AddRange(hunk.Strings("lines"));
        }
        return lines.Count == 0 ? null : string.Join('\n', lines);
    }

    private static (long First, string Content)? NumberedRead(string? output)
    {
        if (string.IsNullOrEmpty(output)) return null;
        var lines = output.Split('\n');
        var tab = lines[0].IndexOf('\t');
        if (tab < 1 || !long.TryParse(lines[0][..tab], out var first)) return null;
        for (int i = 0; i < lines.Length; i++)
        {
            var prefix = $"{first + i}\t";
            if (!lines[i].StartsWith(prefix, StringComparison.Ordinal)) return null;
            lines[i] = lines[i][prefix.Length..];
        }
        return (first, string.Join('\n', lines));
    }

    private void StartTool(JsonObject block, string? parent)
    {
        if (block.Text("id") is not { } id || block.Text("name") is not { } name) return;
        var input = block.Object("input") ?? new();
        if (name is "TodoWrite" or "TodoRead" && input["todos"] is JsonArray && parent is null)
            Emit(AgentKind.PlanUpdated, new JsonObject { ["turn_id"] = TurnId, ["steps"] = ProviderContent.Steps(input, "todos") });
        var item = StartContent(name, input);
        activeTools[id] = item;
        if (parent is not null) parents[id] = parent;
        if (!JsonNode.DeepEquals(item, Content(id))) Item(id, item, parent: parent);
    }

    private void EndTool(JsonObject block, JsonObject? result, string? parent)
    {
        if (block.Text("tool_use_id") is not { } id || !activeTools.TryGetValue(id, out var item)) return;
        deferredMoves.Remove(id);
        var kind = item.Text("kind");
        var name = item.Text("name") ?? "";
        var backgroundId = kind switch
        {
            "subagent" when result.Text("status") == "async_launched" => result.Text("agentId"),
            "command_execution" => result.Text("backgroundTaskId"),
            _ => null
        };
        var failed = block.Flag("is_error");
        parent ??= parents.GetValueOrDefault(id);
        if (!failed)
        {
            if (parent == null && !result.Flag("interrupted") && plan.Apply(item, result) is { } steps)
                Emit(AgentKind.PlanUpdated, new JsonObject { ["turn_id"] = TurnId, ["steps"] = steps });
            if (name == "EnterWorktree" && result.Text("worktreePath") is { } entered && knownWorktrees.Contains(entered))
            {
                previousCwd = Cwd;
                Move(entered);
            }
            if (name == "ExitWorktree" && (previousCwd ?? result.Text("restoredCwd")) is { } restored)
            {
                Move(restored);
                previousCwd = null;
            }
        }
        var status = failed ? "failed" : backgroundId is not null ? "in_progress" : "completed";
        item = FinishContent(item, block, result, status);
        if (backgroundId is not null)
        {
            activeTools[id] = item;
            taskTools[backgroundId] = id;
            Item(id, item, parent: parent);
            Background(id, parent);
            LinkTasks();
        }
        else CompleteTool(id, item, parent);
        if (kind == "command_execution" && CommandChanges(id, result) is { } changes)
            Item(id + ":changes", changes, true, parent);
    }

    private void CompleteTool(string id, JsonObject item, string? parent)
    {
        if (!activeTools.Remove(id)) return;
        if (parent is not null) completedChildren.Add(id);
        deferredMoves.Remove(id);
        parents.Remove(id);
        if (!tails.Remove(id, out var tail)) Item(id, item, true, parent);
        else
        {
            draining[id] = item;
            Observe(DrainAsync());
            async Task DrainAsync()
            {
                try { await tail; }
                finally
                {
                    draining.Remove(id);
                    preferredTranscripts.Remove(id);
                    Item(id, item, true, parent);
                }
            }
        }
    }

    private void TaskEvent(JsonObject data)
    {
        if (data.Text("subtype") == "background_tasks_changed")
        {
            var previous = background;
            background = data.Rows("tasks").Where(row => row.Text("task_id") is not null).Select(row =>
            {
                var key = row.Required("task_id");
                var old = previous.FirstOrDefault(known => known.Text("id") == key);
                return new JsonObject
                {
                    ["id"] = key, ["name"] = row.Text("description") ?? key, ["started_at"] = old.Number("started_at") ?? Wire.Now,
                    ["kind"] = row.Text("task_type") switch
                    {
                        "local_bash" => "command", "local_agent" or "remote_agent" or "in_process_teammate" => "agent", _ => "other"
                    }
                };
            }).Copies();
            LinkTasks();
            pendingDrain = background.Count == 0 && previous.Count > 0;
            if (!pendingDrain) BackgroundCount();
            return;
        }
        var task = data.Text("task_id");
        if ((taskTools.GetValueOrDefault(task ?? "") ?? data.Text("tool_use_id")) is not { } id) return;
        if (task is not null) taskTools[task] = id;
        if (data.Text("subtype") == "task_started")
        {
            if (data.Text("parent_task_id") is { } owner && taskTools.TryGetValue(owner, out var spawner)) parents[id] = spawner;
            if (!activeTools.TryGetValue(id, out var initial) && data.Text("task_type") != "local_bash")
            {
                initial = new JsonObject
                {
                    ["kind"] = "subagent", ["agent_type"] = data.Text("subagent_type") ?? "general-purpose",
                    ["description"] = data.Text("description") ?? "", ["status"] = "in_progress"
                };
                activeTools[id] = initial;
            }
            if (initial is not null) Item(id, initial, parent: parents.GetValueOrDefault(id));
            if (deferredMoves.Remove(id) && !data.Flag("is_backgrounded")) Observe(MoveTaskAsync(id, Stopping));
            if (parents.ContainsKey(id) && data.Flag("is_backgrounded")) Background(id, parents.GetValueOrDefault(id));
            if (task is not null && childTrees.Remove(task, out var movement))
                Emit(AgentKind.SessionMoved, new JsonObject { ["from"] = movement.From, ["to"] = movement.To, ["parent_item_id"] = id });
            if (task is not null && initial.Text("kind") == "subagent" && !tails.ContainsKey(id) && SessionId is { } session)
            {
                var tail = TailChildAsync(session, task, id);
                tails.Add(id, tail);
                Observe(tail);
            }
            LinkTasks();
            return;
        }
        if (!activeTools.TryGetValue(id, out var item)) return;
        if (data.Text("subtype") == "task_updated")
        {
            if (item.Text("kind") != "subagent" || data.Object("patch").Text("status") is not { } state) return;
            item["status"] = state switch
            {
                "completed" or "failed" => state, "killed" => "interrupted", _ => "in_progress"
            };
            if (!tails.ContainsKey(id) || item.Text("status") == "in_progress")
                Item(id, item, parent: parents.GetValueOrDefault(id));
            return;
        }
        if (tails.ContainsKey(id) && data.Trimmed("output_file") is { } output && Path.IsPathFullyQualified(output) &&
            Path.GetFileName(output) == task + ".output") preferredTranscripts[id] = output;
        string status = data.Text("status") switch
        {
            "completed" => "completed", "killed" or "stopped" => "interrupted", _ => "failed"
        };
        item["status"] = status;
        var summary = Handback(data, data.Text("summary"));
        if (item.Text("kind") == "command_execution")
        {
            if (item.Trimmed("output") is null) item["output"] = summary ?? "";
            item["exit_code"] = status == "completed" ? 0 : null;
        }
        else if (summary is not null || data.ContainsKey("handback")) item["summary"] = summary;
        CompleteTool(id, item, parents.GetValueOrDefault(id));
    }

    private void LinkTasks()
    {
        foreach (var row in background.OfType<JsonObject>()) row["item_id"] = taskTools.GetValueOrDefault(row.Required("id"));
        Emit(AgentKind.BackgroundTaskList, new JsonObject { ["tasks"] = background.DeepClone() });
    }

    private void BackgroundCount()
    {
        pendingDrain = false;
        Emit(AgentKind.BackgroundTasksChanged, new JsonObject { ["count"] = background.Count });
    }

    private void SetGoal(JsonObject? update)
    {
        if (JsonNode.DeepEquals(goal, update)) return;
        goal = update;
        Emit(AgentKind.GoalUpdated, new JsonObject { ["goal"] = goal?.DeepClone() });
    }

    internal static JsonObject? FoldGoal(JsonObject? previous, JsonObject record, bool live)
    {
        var status = record.Object("attachment");
        if (record.Text("type") != "attachment" || status.Text("type") != "goal_status" ||
            status.Text("condition") is not { } objective) return previous;
        bool sentinel = status.Flag("sentinel");
        bool terminal = status.Flag("failed") || status.Flag("met");
        if (sentinel && status.Flag("met") || !live && terminal) return null;
        var checks = previous.Text("objective") == objective ? previous.Number("checks") ?? 0 : 0;
        var update = new JsonObject
        {
            ["objective"] = objective, ["status"] = status.Flag("failed") ? "blocked" : terminal ? "complete" : "active",
            ["checks"] = terminal ? status.Number("iterations") : sentinel ? 0 : checks + 1, ["last_check"] = status.Text("reason")
        };
        if (terminal)
        {
            update["tokens_used"] = status.Number("tokens");
            update["time_used_secs"] = status.Number("durationMs") / 1000;
        }
        return update;
    }

    private async Task ReadGoalsAsync(string id)
    {
        bool live = Resume("session_id") is null;
        var reader = new TranscriptReader();
        while (!Stopping.IsCancellationRequested)
        {
            reader.Path ??= await Task.Run(() => Transcript(id), Stopping);
            if (reader.Path is not null)
            {
                var records = await reader.ReadAsync("\"goal_status\"", Stopping);
                var update = goal;
                foreach (var record in records) update = FoldGoal(update, record, live);
                SetGoal(update);
                live = true;
            }
            await Task.Delay(700, Stopping);
        }
    }
}

internal sealed class TranscriptReader
{
    internal string? Path { get; set; }
    private long offset;

    internal Task<List<JsonObject>> ReadAsync(string? contains, CancellationToken cancel) => Task.Run(() =>
    {
        var result = new List<JsonObject>();
        using var file = new FileStream(Path!, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        if (file.Length < offset) offset = 0;
        if (file.Length == offset) return result;
        file.Seek(offset, SeekOrigin.Begin);
        var buffer = new byte[32 * 1024];
        using var row = new MemoryStream();
        int length;
        while ((length = file.Read(buffer)) > 0)
        {
            cancel.ThrowIfCancellationRequested();
            int start = 0;
            while (Array.IndexOf(buffer, (byte)'\n', start, length - start) is var end && end >= 0)
            {
                row.Write(buffer, start, end - start);
                offset += row.Length + 1;
                var line = System.Text.Encoding.UTF8.GetString(row.GetBuffer(), 0, (int)row.Length);
                row.SetLength(0);
                start = end + 1;
                if (contains is not null && !line.Contains(contains, StringComparison.Ordinal)) continue;
                if (ParseObject(line) is { } entry) result.Add(entry);
            }
            row.Write(buffer, start, length - start);
            if (row.Length > 64 * 1024 * 1024) throw new InvalidDataException("Excessively large transcript entry.");
        }
        return result;
    }, cancel);
}
