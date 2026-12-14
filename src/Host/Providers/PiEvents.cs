using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class PiSession
{
    private readonly Dictionary<string, (string Name, JsonNode? Input)> tools = [];
    private string? assistant;
    private string? failure;
    private long processed;
    private double cost;

    protected override void Receive(JsonObject data)
    {
        switch (data.Text("type"))
        {
            case "response": Response(Pipe, data); break;
            case "extension_ui_request": Dialog(data); break;
            case "agent_start":
                failure = null;
                if (TurnId is null) { processed = 0; cost = 0; Begin(); }
                break;
            case "agent_end":
                if (failure is not null && !data.Flag("willRetry")) Error(failure);
                break;
            case "agent_settled" when TurnId is { } turn:
                var usage = LastUsage?.Copy();
                if (usage is not null) { usage["turn_processed_tokens"] = processed; usage["cost_usd"] = cost; }
                Finish(failure is not null ? "failed" : "completed", usage: usage);
                Observe(ReadEntriesAsync(turn, Stopping));
                break;
            case "message_start" when data.Object("message").Text("role") == "assistant":
                assistant = NewId("message");
                break;
            case "message_update" when data.Object("assistantMessageEvent") is { } update:
                var id = $"{assistant ??= NewId("message")}:{update.Number("contentIndex") ?? 0}";
                switch (update.Text("type"))
                {
                    case "text_delta": Delta(id, "assistant_text", update.Text("delta") ?? ""); break;
                    case "thinking_delta": Delta(id, "reasoning_text", update.Text("delta") ?? ""); break;
                    case "toolcall_end" when update.Object("toolCall") is { } tool: Tool(tool, false); break;
                }
                break;
            case "message_end" when data.Object("message") is { } message: EndMessage(message); break;
            case "tool_execution_start":
            case "tool_execution_update":
            case "tool_execution_end":
                Tool(data, data.Text("type") == "tool_execution_end");
                break;
            case "compaction_start":
            case "compaction_end":
                var start = data.Text("type") == "compaction_start";
                if (!start && data["result"] is null) Warn("pi compaction failed. " + (data.Text("errorMessage") ?? "Aborted."));
                else Emit(AgentKind.ContextCompacted, new JsonObject
                {
                    ["in_progress"] = start, ["trigger"] = data.Text("reason"), ["pre_tokens"] = data.Object("result").Number("tokensBefore")
                });
                break;
            case "auto_retry_start":
                failure = null;
                Emit(AgentKind.RequestRetry, new JsonObject
                {
                    ["message"] = $"pi retry {data.Number("attempt")}/{data.Number("maxAttempts")} in {data.Number("delayMs")} ms. {data.Text("errorMessage")}"
                });
                break;
            case "auto_retry_end":
                if (data.Flag("success")) failure = null;
                else if (failure is null) Warn(failure = data.Text("finalError") ?? "pi could not retry.");
                break;
            case "thinking_level_changed" when data.Text("level") is { } level: Thinking(level); break;
            case "extension_error":
                if (registrationFile is not null && data.Text("event") == "register_mcp_server" &&
                    Path.GetFileName(registrationFile) == Path.GetFileName(data.Text("extensionPath")))
                    Emit(AgentKind.McpServersNotAttached);
                Warn($"pi extension {data.Text("event")} failed. {data.Text("error")}");
                break;
        }
    }

    private void EndMessage(JsonObject message)
    {
        if (message.Text("role") == "custom" && message.Flag("display"))
        {
            var summary = message.Text("content") ?? string.Join('\n', message.Rows("content").Select(c => c.Text("text")).OfType<string>());
            if (summary.Trim().Length > 0) Item(NewId("extension"), new JsonObject
            {
                ["kind"] = "other", ["provider_kind"] = message.Text("customType") ?? "pi-extension", ["summary"] = summary
            }, true);
            return;
        }
        if (message.Text("role") != "assistant") return;
        if (message.Text("stopReason") == "error") failure = message.Text("errorMessage") ?? "pi returned an agent error.";
        var messageId = assistant ?? NewId("message");
        assistant = null;
        var index = 0;
        foreach (var part in message.Rows("content"))
        {
            string id = $"{messageId}:{index++}";
            if (part.Text("type") == "text") Item(id, TextItem(part.Text("text") ?? ""), true);
            if (part.Text("type") == "thinking") Item(id, TextItem(part.Text("thinking") ?? "", true), true);
        }
        if (message.Text("model") is { } model && message.Text("provider") is { } provider)
            Emit(AgentKind.ServedModel, new JsonObject { ["model"] = $"{provider}/{model}" });
        if (message.Object("usage") is not { } usage) return;
        var observed = ProviderContent.Usage(usage.Number("input"), usage.Number("output"), usage.Number("cacheRead"), usage.Number("totalTokens"), window);
        observed["cost_usd"] = usage.Object("cost")?["total"]?.DeepClone();
        processed += usage.Number("totalTokens") ?? observed.Number("turn_processed_tokens") ?? 0;
        if (observed["cost_usd"] is JsonValue dollars && dollars.TryGetValue<double>(out var value)) cost += value;
        Usage(observed);
    }

    private void Tool(JsonObject data, bool done)
    {
        if ((data.Text("toolCallId") ?? data.Text("id")) is not { } id) return;
        var known = tools.GetValueOrDefault(id);
        var name = data.Text("toolName") ?? data.Text("name") ?? known.Name ?? "tool";
        var input = data["args"] ?? data["arguments"] ?? known.Input;
        if (done) tools.Remove(id);
        else tools[id] = (name, input);
        var result = data.Object("result") ?? data.Object("partialResult");
        var status = done ? data.Flag("isError") ? "failed" : "completed" : "in_progress";
        var item = ToolItem(name, input, result?["content"], status);
        if (name == "bash")
            item = CommandItem(input.Text("command") ?? "", item.Text("output") ?? "", status, result.Object("structuredContent").Number("exit_code"));
        if (name is "edit" or "write" && input.Text("path") is { } path)
        {
            var diff = name == "write" && input.Text("content") is { } text ? string.Join('\n', text.Split('\n').Select(line => "+" + line))
                : result.Object("details").Text("patch");
            item = new JsonObject
            {
                ["kind"] = "file_change", ["status"] = status, ["output"] = item.Text("output"),
                ["changes"] = new JsonArray(new JsonObject { ["path"] = path, ["kind"] = name == "write" ? "create" : "modify", ["diff"] = diff })
            };
        }
        Item(id, item, done);
    }

    internal static JsonObject Question(JsonObject data)
    {
        var title = data.Text("title") ?? "";
        if (data.Text("method") == "input" && data.Text("placeholder") is { } hint) title += $" ({hint})";
        return ProviderContent.Question(data.Required("id"), title, "pi", data["options"], prefill: data.Text("prefill"));
    }

    private void Dialog(JsonObject data)
    {
        var method = data.Text("method");
        if (method == "notify")
        {
            if (data.Text("message") is { } note) Warn(note);
            return;
        }
        if (method is "setStatus" or "setWidget" or "setTitle" or "set_editor_text") return;
        if (data.Text("id") is not { } id) { Warn($"pi {method} dialog omitted its id."); return; }
        if (method is not ("editor" or "input" or "select" or "confirm"))
        {
            Observe(Pipe.WriteAsync(new JsonObject { ["type"] = "extension_ui_response", ["id"] = id, ["cancelled"] = true }, Stopping));
            Warn($"Unsupported pi extension dialog {method}.");
            return;
        }
        var timer = CancellationTokenSource.CreateLinkedTokenSource(Stopping);
        dialogs.Add(id, timer);
        if (method == "confirm")
        {
            Approval(id, ToolApproval(data.Text("title") ?? "", null, data.Text("message") ?? ""),
                new JsonArray(ApprovalChoice("confirm", "Confirm", "allow_once"), ApprovalChoice("decline", "Decline", "reject_once")),
                async (decision, cancel) =>
                {
                    await AnswerAsync(id, "confirmed", Decision(decision) == "confirm", cancel);
                    if (Decision(decision) == "cancel")
                    {
                        Interrupted = true;
                        Observe(AbortAsync(Stopping));
                    }
                });
        }
        else Ask(id, new JsonArray(Question(data)), (answers, cancel) =>
            answers.Text(id) is { } answer ? AnswerAsync(id, "value", answer, cancel) : AnswerAsync(id, "cancelled", true, cancel));
        if (data.Number("timeout") is { } milliseconds) Observe(ExpireAsync(timer.Token, Math.Clamp(milliseconds, 0, int.MaxValue)));

        async Task ExpireAsync(CancellationToken cancel, long timeout)
        {
            try { await Task.Delay(TimeSpan.FromMilliseconds(timeout), cancel); }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { return; }
            if (!dialogs.Remove(id, out var source)) return;
            source.Dispose();
            Withdraw(id);
        }
    }

    private async Task AnswerAsync(string id, string field, JsonNode value, CancellationToken cancel)
    {
        if (!dialogs.ContainsKey(id)) throw new ProtocolException("request_withdrawn", "The pi dialog has timed out.");
        await Pipe.WriteAsync(new JsonObject { ["type"] = "extension_ui_response", ["id"] = id, [field] = value }, cancel);
        if (dialogs.Remove(id, out var timer)) { timer.Cancel(); timer.Dispose(); }
    }

    private async Task AbortAsync(CancellationToken cancel)
    {
        foreach (var id in dialogs.Keys.ToArray())
        {
            await AnswerAsync(id, "cancelled", true, cancel);
            Withdraw(id);
        }
        await SendAsync("abort", null, cancel);
    }
}
