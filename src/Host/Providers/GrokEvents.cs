using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class GrokSession
{
    private readonly HashSet<string> queued = [];
    private readonly Dictionary<string, string> backgrounded = [];
    private JsonArray running = [];
    private bool drained;
    private string? activePrompt;
    private string? proactive;
    private bool Sending => TurnId is not null && TurnId != proactive;

    protected override void Notification(string method, JsonObject data)
    {
        var update = data.Object("update");
        switch (method)
        {
            case "_x.ai/session/interjection":
                var index = steers.FindIndex(item => item.Text == data.Text("text"));
                if (index < 0) return;
                var accepted = steers[index];
                steers.RemoveAt(index);
                Steered(accepted.Request, true);
                break;
            case "_x.ai/queue/changed": QueueChanged(data); break;
            case "_x.ai/task_backgrounded" when update.Text("tool_call_id") is { } call && update.Text("task_id") is { } task:
                backgrounded[task] = call;
                if (running.OfType<JsonObject>().FirstOrDefault(entry => entry.Text("id") == task) is { } listed)
                {
                    listed["item_id"] = call;
                    Emit(AgentKind.BackgroundTaskList, new JsonObject { ["tasks"] = running.DeepClone() });
                }
                break;
            case "_x.ai/task_completed" when update.Object("task_snapshot") is { } snapshot:
                if (snapshot.Text("task_id") is not { } key || !backgrounded.Remove(key, out var id)) return;
                base.Update(NativeId, new JsonObject
                {
                    ["sessionUpdate"] = "tool_call_update", ["toolCallId"] = id, ["kind"] = "execute",
                    ["status"] = snapshot.Number("exit_code") == 0 ? "completed" : "failed",
                    ["rawOutput"] = new JsonObject { ["type"] = "Bash", ["exit_code"] = snapshot.Number("exit_code") },
                    ["content"] = TextBlock(snapshot.Text("output") ?? "")
                });
                break;
            case "_x.ai/session_notification" when update is not null:
                SessionNotification(update);
                break;
        }
        ReportDrained();
    }

    private void QueueChanged(JsonObject data)
    {
        foreach (var entry in data.Rows("entries"))
            if (entry.Text("id") is { } id) queued.Add(id);
        if (data.Text("runningPromptId") is not { } prompt || prompt == activePrompt || prompt == proactive) return;
        var index = nextPrompt;
        if (index is { } ordinal)
        {
            promptTexts[ordinal] = data.Text("runningText") ?? "";
            nextPrompt = ordinal + 1;
        }
        if (queued.Remove(prompt))
        {
            activePrompt = prompt;
            if (index is not null && TurnId is not null)
                Emit(AgentKind.TurnCheckpoint, new JsonObject { ["turn_id"] = TurnId, ["checkpoint_id"] = index.Value.ToString(CultureInfo.InvariantCulture) });
        }
        else
        {
            proactive = prompt;
            if (TurnId is null) Begin(prompt);
        }
    }

    private void SessionNotification(JsonObject update)
    {
        switch (update.Text("sessionUpdate"))
        {
            case "response_completed" when update.Object("usage") is { } usage:
                var read = usage.Number("cache_read_input_tokens") ?? 0;
                var input = (usage.Number("input_tokens") ?? 0) + read + (usage.Number("cache_creation_input_tokens") ?? 0);
                var current = ProviderContent.Usage(input, usage.Number("output_tokens") ?? 0, read, window: Window);
                current["turn_processed_tokens"] = null;
                Usage(current);
                break;
            case "retry_state" when update.Text("type") == "retrying":
                var reason = update.Text("reason") ?? "Grok's model request failed.";
                if (update.Number("attempt") is { } attempt && update.Number("max_retries") is { } max)
                    reason += $" (retry {attempt} of {max})";
                Emit(AgentKind.RequestRetry, new JsonObject { ["message"] = reason });
                break;
            case "image_dropped":
                var notes = string.Join('\n', update.Strings("notes"));
                if (notes.Length > 0) Warn(notes);
                break;
            case "background_tasks":
                var active = update.Rows("tasks").Where(task => task.Text("status") == "running" && task.Text("task_id") is not null)
                    .Select(task =>
                    {
                        var key = task.Required("task_id");
                        var parsed = DateTimeOffset.TryParse(task.Text("started_at"), CultureInfo.InvariantCulture, DateTimeStyles.RoundtripKind, out var when);
                        var prior = running.FirstOrDefault(entry => entry.Text("id") == key);
                        return new JsonObject
                        {
                            ["id"] = key, ["name"] = task.Text("command") ?? task.Text("description") ?? key,
                            ["kind"] = task.Text("kind") switch { "bash" or "shell" => "command", "agent" or "subagent" => "agent", _ => "other" },
                            ["item_id"] = backgrounded.GetValueOrDefault(key), ["started_reported"] = parsed,
                            ["started_at"] = parsed ? when.ToUnixTimeMilliseconds() : prior.Number("started_at") ?? DateTimeOffset.UtcNow.ToUnixTimeMilliseconds()
                        };
                    }).Copies();
                drained = active.Count == 0 && (running.Count > 0 || drained) && Sending;
                if (!JsonNode.DeepEquals(running, active))
                {
                    running = active;
                    Emit(AgentKind.BackgroundTaskList, new JsonObject { ["tasks"] = running.DeepClone() });
                }
                if (!drained) Emit(AgentKind.BackgroundTasksChanged, new JsonObject { ["count"] = running.Count });
                break;
            case "turn_completed" when update.Text("prompt_id") is { } prompt:
                if (prompt == proactive)
                {
                    proactive = null;
                    if (TurnId != prompt) { FlushText(); return; }
                }
                else if (prompt == activePrompt)
                {
                    activePrompt = null;
                    if (!Sending) return;
                }
                else return;
                FlushText();
                var stop = update.Text("stop_reason");
                var status = stop switch { null or "end_turn" => "completed", "cancelled" => "interrupted", _ => "failed" };
                if (status == "failed") Error(update.Text("agent_result") ?? $"Grok stopped. {stop}");
                var totals = LastUsage?.Copy();
                if (update.Object("usage") is { } used)
                {
                    totals ??= ProviderContent.Usage(null, null, window: Window);
                    totals["turn_processed_tokens"] = used.Number("totalTokens");
                }
                Finish(status, usage: totals);
                if (proactive is not null) Begin(proactive);
                break;
            case "auto_compact_started":
                Emit(AgentKind.ContextCompacted, new JsonObject
                {
                    ["in_progress"] = true, ["trigger"] = "auto", ["pre_tokens"] = update.Number("tokens_used")
                });
                break;
            case "auto_compact_completed":
                Emit(AgentKind.ContextCompacted, new JsonObject
                {
                    ["in_progress"] = false, ["pre_tokens"] = update.Number("tokens_before"),
                    ["post_tokens"] = update.Number("tokens_after"), ["duration_ms"] = update.Number("elapsed_ms")
                });
                break;
        }
    }

    private void ReportDrained()
    {
        if (!drained || Sending) return;
        drained = false;
        Emit(AgentKind.BackgroundTasksChanged, new JsonObject { ["count"] = 0 });
    }

    private static JsonArray TextBlock(string text) => new(new JsonObject
    {
        ["type"] = "content", ["content"] = new JsonObject { ["type"] = "text", ["text"] = text }
    });

    protected override void Update(string session, JsonObject data)
    {
        bool launched = false;
        var raw = data.Object("rawOutput");
        var id = data.Text("toolCallId");
        if (data.Text("sessionUpdate") == "tool_call_update")
        {
            if (id is not null && backgrounded.ContainsValue(id))
            {
                launched = raw.Text("type") == "BackgroundTaskStarted";
                if (launched || raw.Text("type") == "Bash") data["status"] = "in_progress";
            }
            if (raw.Text("type") == "MCP" && data["content"] is null && raw.Object("output")?["OkayOutput"] is { } value)
                data["content"] = TextBlock(value.ToString());
            if (raw.Text("type") == "Bash")
            {
                data["kind"] = "execute";
                if (data.Text("status") is not ("completed" or "failed")) raw!.Remove("exit_code");
                data["content"] ??= TextBlock("");
            }
            else if (raw is null && data.Text("kind") == "execute") data.Remove("content");
        }
        base.Update(session, data);
        if (launched) Background(id!);
    }

    protected override async Task CompletePromptAsync(JsonObject? response, string? failure)
    {
        if (response.Object("_meta") is { } meta)
        {
            Model = meta.Text("modelId") ?? Model;
            var usage = ProviderContent.Usage(meta.Number("inputTokens"), meta.Number("outputTokens"),
                meta.Number("cachedReadTokens"), meta.Number("totalTokens"), Window);
            usage["turn_processed_tokens"] = meta.Object("usage").Number("totalTokens");
            Usage(usage);
            response!.Remove("usage");
        }
        await base.CompletePromptAsync(response, failure);
        if (proactive is not null) Begin(proactive);
        ReportDrained();
    }
}
