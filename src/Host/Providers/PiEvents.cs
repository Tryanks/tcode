using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class PiSession
{
    private readonly Dictionary<long, (string Id, int Count)> messages = [];
    private string? assistant;
    private string? failure;
    private long processed;
    private JsonObject? turnUsage;
    private string? served;
    private JsonObject? ending;

    protected override void Receive(JsonObject data)
    {
        switch (data.Text("type"))
        {
            case "response": Response(Pipe, data); break;
            case "extension_ui_request": Dialog(data); break;
            case "agent_start" when ending != null:
                CompletePending(ending);
                Event(data);
                break;
            case "agent_settled" when TurnId is { } turn:
                if (ending == null) Observe(SettleAsync(turn, data));
                break;
            default: Event(data); break;
        }
    }

    private async Task SettleAsync(string turn, JsonObject settled)
    {
        ending = settled;
        using var read = CancellationTokenSource.CreateLinkedTokenSource(Stopping);
        read.CancelAfter(TimeSpan.FromSeconds(5));
        try { await ReadEntriesAsync(turn, read.Token); }
        catch (OperationCanceledException) when (read.IsCancellationRequested && !Stopping.IsCancellationRequested)
        {
            Warn("pi did not return the turn checkpoint in time.");
        }
        catch (RpcFailure error) { Warn(error.Message); }
        finally { CompletePending(settled); }
    }

    private void CompletePending(JsonObject settled)
    {
        if (ending != settled) return;
        ending = null;
        Event(settled);
    }

    internal void Event(JsonObject data)
    {
        switch (data.Text("type"))
        {
            case "agent_start":
                failure = null;
                if (TurnId is null) { turnUsage = null; Begin(); }
                break;
            case "agent_end":
                if (failure is not null && !data.Flag("willRetry")) Error(failure);
                break;
            case "agent_settled":
                if (data.Flag("aborted")) Interrupted = true;
                messages.Clear();
                tools.Clear();
                assistant = null;
                Finish(failure is not null ? "failed" : "completed", usage: turnUsage);
                break;
            case "message_start" when data.Object("message").Text("role") == "assistant":
                var timestamp = data.Object("message").Number("timestamp") ?? 0;
                var count = messages.GetValueOrDefault(timestamp).Count + 1;
                assistant = count > 1 ? $"pi-assistant-{timestamp}-{count}" : $"pi-assistant-{timestamp}";
                messages[timestamp] = (assistant, count);
                break;
            case "message_update" when data.Object("assistantMessageEvent") is { } update:
                var id = $"{assistant}:{update.Number("contentIndex") ?? 0}";
                switch (update.Text("type"))
                {
                    case "text_delta" when assistant is not null: Delta(id, "assistant_text", update.Text("delta") ?? ""); break;
                    case "thinking_delta" when assistant is not null: Delta(id, "reasoning_text", update.Text("delta") ?? ""); break;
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
                if (!start && data["result"] is null)
                    Emit(AgentKind.Warning, new JsonObject
                    {
                        ["operation"] = "compact",
                        ["message"] = "pi compaction failed. " + Command.Redact(data.Text("errorMessage") ?? "Aborted.")
                    });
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
            var summary = message.Text("content") ?? string.Join('\n', message.Rows("content").Where(c => c.Text("type") == "text").Select(c => c.Text("text")).OfType<string>());
            if (summary.Trim().Length > 0) Item($"pi-custom-{message.Number("timestamp") ?? 0}", new JsonObject
            {
                ["kind"] = "other", ["provider_kind"] = message.Trimmed("customType") ?? "pi-extension", ["summary"] = summary
            }, true);
            return;
        }
        if (message.Text("role") == "toolResult") AddCost(message.Object("usage"));
        if (message.Text("role") != "assistant") return;
        if (message.Text("stopReason") == "error") failure = message.Text("errorMessage") ?? "pi returned an agent error.";
        if (!messages.TryGetValue(message.Number("timestamp") ?? 0, out var frame)) return;
        var messageId = frame.Id;
        if (messageId == assistant) assistant = null;
        var index = 0;
        foreach (var part in message.Rows("content"))
        {
            string id = $"{messageId}:{index++}";
            if (part.Text("type") == "text") Item(id, TextItem(part.Text("text") ?? ""), true);
            if (part.Text("type") == "thinking") Item(id, TextItem(part.Text("thinking") ?? "", true), true);
        }
        if (message.Text("model") is { } model && message.Text("provider") is { } provider && served != $"{provider}/{model}")
        {
            var current = $"{provider}/{model}";
            Emit(AgentKind.ServedModel, new JsonObject { ["model"] = current, ["from"] = served });
            served = current;
        }
        if (message.Object("usage") is not { } usage) return;
        var input = usage.Number("input");
        var output = usage.Number("output");
        var cached = usage.Number("cacheRead");
        if (input is null && output is null && cached is null) return;
        var tokens = usage.Number("totalTokens");
        processed += tokens ?? (input ?? 0) + (output ?? 0) + (cached ?? 0);
        var observed = ProviderContent.Usage(input, output, cached, tokens, window);
        observed["used_tokens"] = tokens;
        observed["turn_processed_tokens"] = null;
        observed["total_processed_tokens"] = processed;
        observed["cost_usd"] = usage.Object("cost")?["total"]?.DeepClone();
        turnUsage ??= new JsonObject();
        foreach (var key in new[] { "input_tokens", "cached_input_tokens", "output_tokens" })
            if (observed.Number(key) is { } count) turnUsage[key] = (turnUsage.Number(key) ?? 0) + count;
        turnUsage["freshness"] = "current";
        turnUsage["context_window"] = window;
        turnUsage["used_tokens"] = tokens;
        turnUsage["total_processed_tokens"] = processed;
        AddCost(usage);
        Usage(observed);
    }

    private void AddCost(JsonObject? usage)
    {
        if (usage.Object("cost")?["total"] is not JsonValue cost || !cost.TryGetValue<double>(out var value)) return;
        turnUsage ??= new JsonObject();
        turnUsage["cost_usd"] = (turnUsage["cost_usd"]?.GetValue<double>() ?? 0) + value;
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
            if (data.Trimmed("message") is { } note) Warn(note);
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
            if (PendingApproval(id)) await AnswerAsync(id, "confirmed", false, cancel);
            else await AnswerAsync(id, "cancelled", true, cancel);
            Withdraw(id);
        }
        await SendAsync("abort", null, cancel);
    }
}
