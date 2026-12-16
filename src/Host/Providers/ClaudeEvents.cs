using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class ClaudeSession
{
    private readonly Dictionary<string, (int Count, string? Model)> blocks = [];
    private string? streamId;
    private readonly HashSet<string> skills = [];
    private readonly HashSet<string> results = [];
    private readonly HashSet<string> stopReasons = [];
    private readonly JsonObject requestUsage = new();
    private readonly HashSet<string> observedRequests = [];
    private JsonObject? priorUsage;
    private string? usageMessage;
    private string? served;
    private long? reset;
    private long? window;
    private bool awaitingCheckpoint;
    private bool pendingDrain;
    private bool hasRequestBoundaries;

    protected override void Receive(JsonObject data)
    {
        switch (data.Text("type"))
        {
            case "control_request" when data.Text("request_id") is { } id && data.Object("request") is { } request:
                ControlRequest(id, request);
                break;
            case "control_response": Response(Pipe, data); break;
            case "control_cancel_request" when data.Text("request_id") is { } key: Withdraw(key); break;
            default:
                Event(data);
                if (data.Text("type") == "result" && TurnId is null && priorUsage is { } completed)
                    Observe(ReadWindowAsync(completed));
                break;
        }
    }

    internal void Event(JsonObject data)
    {
        if (data.Trimmed("parent_tool_use_id") is { } parent)
        {
            ChildRecord(parent, data);
            return;
        }
        switch (data.Text("type"))
        {
            case "system": SystemEvent(data); break;
            case "rate_limit_event":
                var info = data.Object("rate_limit_info");
                reset = info.Text("status") == "rejected" && info.Number("resetsAt") is { } at &&
                    at >= 0 && at <= DateTimeOffset.MaxValue.ToUnixTimeSeconds() ? at : null;
                break;
            case "assistant":
            case "stream_event":
                if (TurnId is null) Begin();
                if (data.Object("event") is { } chunk) Stream(chunk);
                else
                {
                    if (!hasRequestBoundaries) AcceptSteers();
                    Assistant(data);
                }
                break;
            case "user": User(data); break;
            case "result": Result(data); break;
        }
    }

    private void SystemEvent(JsonObject data)
    {
        var kind = data.Text("subtype");
        switch (kind)
        {
            case "init":
            case "status":
                if (data.Text("status") == "requesting")
                {
                    hasRequestBoundaries = true;
                    AcceptSteers();
                }
                if (data.Text("status") == "compacting") Emit(AgentKind.ContextCompacted, new JsonObject { ["in_progress"] = true });
                if (data.Text("permissionMode") is { } selected)
                {
                    if (selected == "auto") unavailable = null;
                    else if (SessionId is null && mode == "auto") unavailable = "The session started in another mode.";
                    mode = selected;
                    SetSelection("permissionMode", mode);
                }
                if (kind == "init")
                {
                    if (data.Text("model") is { } model) SessionModel(model);
                    if (SessionId is null && data.Text("session_id") is { } id)
                    {
                        Connected(id, new JsonObject { ["session_id"] = id });
                        Emit(AgentKind.RewindAvailability, new JsonObject { ["unavailable"] = null });
                        Commands(data);
                        Observe(ReadGoalsAsync(id));
                    }
                    FastMode(data);
                    if (data.Text("cwd") is { } path && path != Cwd && knownWorktrees.Contains(path)) Move(path);
                }
                if (kind == "init" || data.ContainsKey("permissionMode")) Permissions();
                break;
            case "compact_boundary":
                requestUsage.Clear();
                usageMessage = null;
                priorUsage = null;
                streamId = null;
                var compact = data.Object("compact_metadata");
                Emit(AgentKind.ContextCompacted, new JsonObject
                {
                    ["in_progress"] = false, ["trigger"] = compact.Text("trigger"), ["pre_tokens"] = compact.Number("pre_tokens"),
                    ["post_tokens"] = compact.Number("post_tokens"), ["duration_ms"] = compact.Number("duration_ms"),
                    ["dropped_tokens"] = compact.Number("cumulative_dropped_tokens")
                });
                break;
            case "task_started":
            case "task_updated":
            case "task_notification":
            case "background_tasks_changed":
                TaskEvent(data);
                break;
            case "session_state_changed" when data.Text("state") == "idle" && pendingDrain:
                BackgroundCount();
                break;
            case "commands_changed": Commands(data); break;
            case "model_fallback":
            case "model_consent_fallback":
            case "model_refusal_fallback":
                Served(data.Text("fallback_model"), data.Text("original_model"), data.Trimmed("content"));
                break;
            case "api_retry":
                var cause = data.Text("error") ?? data.Number("error_status")?.ToString() ?? "unknown cause";
                var delay = data.Number("retry_delay_ms") / 1000.0;
                Emit(AgentKind.RequestRetry, new JsonObject
                {
                    ["message"] = $"Claude request failed ({cause}), retry {data.Number("attempt")}/{data.Number("max_retries")} in {delay:0.0}s."
                });
                break;
            case "session_writes_lost": Warn("Claude could not save " + string.Join(", ", data.Strings("lost"))); break;
            case "informational":
            case "notification":
                if ((data.Trimmed("content") ?? data.Trimmed("text")) is { } text) Warn(text);
                break;
        }
    }

    private void AcceptSteers()
    {
        if (steers.Count == 0) return;
        var batch = steers.ToArray();
        steers.Clear();
        foreach (var id in batch) Steered(id, true);
    }

    private void Commands(JsonObject data)
    {
        if (data.ContainsKey("skills"))
        {
            skills.Clear();
            skills.UnionWith(data.Strings("skills"));
        }
        var commands = new JsonArray();
        foreach (var name in data.Strings("slash_commands")) Add(name);
        foreach (var entry in data.Rows("commands"))
        {
            if (entry.Trimmed("name") is not { } name) continue;
            Add(name, entry.Trimmed("description"));
            foreach (var alias in entry.Strings("aliases").Prepend(name).Where(skills.Contains)) Add(alias, entry.Trimmed("description"), true);
        }
        if (data.ContainsKey("skills")) foreach (var skill in skills) Add(skill, skill: true);
        if (commands.Count > 0 || data.Text("subtype") == "commands_changed")
            Emit(AgentKind.ProviderCommands, new JsonObject { ["commands"] = commands });

        void Add(string name, string? description = null, bool skill = false)
        {
            var kind = skill ? "skill" : "command";
            if (string.IsNullOrWhiteSpace(name) || commands.Any(item => item.Text("name") == name && item.Text("kind") == kind)) return;
            commands.Add(new JsonObject { ["name"] = name, ["description"] = description, ["kind"] = kind });
        }
    }

    private void SessionModel(string name)
    {
        name = name.Split('[')[0];
        if (Model == name || name.Length == 0) return;
        Model = name;
        if (SessionId is not null) Emit(AgentKind.SessionModel, new JsonObject { ["model"] = Model });
    }

    private void FastMode(JsonObject data)
    {
        if (data.Text("fast_mode_state") is not ("on" or "off" or "cooldown")) return;
        var active = data.Text("fast_mode_state") != "off";
        SetSelection("fastMode", active);
        ReportOptions([], new JsonArray(Selection("fastMode", active)));
    }

    private void Served(string? model, string? from = null, string? reason = null)
    {
        if (string.IsNullOrEmpty(model) || model == "<synthetic>" || served == model) return;
        Emit(AgentKind.ServedModel, new JsonObject { ["model"] = model, ["from"] = from ?? served, ["reason"] = reason });
        served = model;
    }

    private void StopReason(string? reason)
    {
        if (reason is null || !stopReasons.Add(reason)) return;
        if (reason == "refusal") Warn("Claude declined this request.");
        if (reason == "max_tokens") Warn("Claude reached the output limit and truncated the response.");
    }

    private void Stream(JsonObject data)
    {
        var id = $"{streamId ?? "msg"}:{data.Number("index") ?? 0}";
        var delta = data.Object("delta");
        switch (data.Text("type"))
        {
            case "message_start" when data.Object("message") is { } message:
                streamId = message.Text("id");
                Served(message.Text("model"));
                ObserveUsage(streamId, message.Object("usage"), true);
                break;
            case "content_block_start" when data.Object("content_block").Text("type") == "thinking":
                Item(id, TextItem("", true));
                break;
            case "content_block_delta" when delta.Text("type") == "text_delta": Delta(id, "assistant_text", delta.Text("text") ?? ""); break;
            case "content_block_delta" when delta.Text("type") == "thinking_delta":
                Delta(id, "reasoning_text", delta.Text("thinking") ?? delta.Text("text") ?? "");
                break;
            case "message_delta":
                StopReason(delta.Text("stop_reason"));
                ObserveUsage(streamId, data.Object("usage"));
                break;
        }
    }

    private void ObserveUsage(string? id, JsonObject? update, bool start = false)
    {
        if (id is null) return;
        if (usageMessage != id)
        {
            if (!observedRequests.Add(id)) return;
            usageMessage = id;
            requestUsage.Clear();
        }
        if (update is null && !start) return;
        foreach (var key in new[] { "input_tokens", "cache_read_input_tokens", "cache_creation_input_tokens", "output_tokens" })
            if (update.Number(key) is { } next && next >= 0 &&
                (key != "output_tokens" || !(requestUsage.Number(key) > next)))
                requestUsage[key] = next;
        var input = requestUsage.Number("input_tokens");
        var cached = requestUsage.Number("cache_read_input_tokens");
        var usage = ProviderContent.Usage(input, requestUsage.Number("output_tokens"), cached,
            input + (cached ?? 0) + (requestUsage.Number("cache_creation_input_tokens") ?? 0), window);
        if (input is null) usage["freshness"] = "awaiting_observation";
        usage["turn_processed_tokens"] = null;
        Usage(usage);
    }

    private void Assistant(JsonObject data)
    {
        if (data.Object("message") is not { } message) return;
        var id = message.Text("id") ?? data.Text("uuid") ?? "msg";
        ObserveUsage(message.Text("id"), message.Object("usage"));
        StopReason(message.Text("stop_reason"));
        var (start, previous) = blocks.GetValueOrDefault(id);
        var current = message.Text("model");
        if (current != previous) Served(current);
        var offset = 0;
        foreach (var block in message.Rows("content"))
        {
            var key = $"{id}:{start + offset}";
            switch (block.Text("type"))
            {
                case "text": Item(key, TextItem(block.Text("text") ?? ""), true); break;
                case "thinking":
                    var summary = data["narration_block_indexes"] is JsonArray list && list.Any(v => v?.ToString() == offset.ToString());
                    var thought = TextItem(block.Text("thinking") ?? block.Text("text") ?? "", !summary);
                    if (summary) thought["summarized"] = true;
                    Item(key, thought, true);
                    break;
                case "tool_use": StartTool(block, null); break;
                case "fallback": Served(block.Object("to").Text("model"), block.Object("from").Text("model")); break;
            }
            offset++;
        }
        blocks[id] = (start + offset, current);
    }

    private void User(JsonObject data)
    {
        var results = data.Object("message").Rows("content").Where(block => block.Text("type") == "tool_result").ToArray();
        if (data.Text("uuid") is { } uuid)
        {
            if (steerIds.Remove(uuid, out var request))
            {
                if (steers.Remove(request)) Steered(request, true);
                Emit(AgentKind.SteerCheckpoint, new JsonObject { ["request_id"] = request, ["checkpoint_id"] = uuid });
            }
            else if (awaitingCheckpoint && results.Length == 0 && TurnId is not null)
            {
                awaitingCheckpoint = false;
                Emit(AgentKind.TurnCheckpoint, new JsonObject { ["turn_id"] = TurnId, ["checkpoint_id"] = uuid });
            }
        }
        foreach (var result in results) EndTool(result, data.Object("tool_use_result"), null);
    }

    private async Task ReadWindowAsync(JsonObject completed)
    {
        var response = await ControlAsync("get_context_usage", new(), Stopping);
        if (ReferenceEquals(completed, priorUsage)) ObserveWindow(response);
    }

    internal void ObserveWindow(JsonObject response)
    {
        if (TurnId is not null || priorUsage is null || response.Number("maxTokens") is not { } limit || limit <= 0) return;
        window = limit;
        if (priorUsage.Number("context_window") == limit) return;
        priorUsage = priorUsage.Copy();
        priorUsage["context_window"] = limit;
        Usage(priorUsage);
    }

    private void Result(JsonObject data)
    {
        if (data.Text("uuid") is { } uuid && !results.Add(uuid)) return;
        if (TurnId is not null && data.Object("origin").Text("kind") == "task-notification" && data.Number("num_turns") == 0)
        { BackgroundCount(); return; }
        awaitingCheckpoint = false;
        StopReason(data.Text("stop_reason"));
        FastMode(data);
        var failed = data.Flag("is_error") || data.Text("subtype")?.StartsWith("error") == true;
        if (failed && !Interrupted)
        {
            Error(data.Trimmed("result") ?? data.Strings("errors").FirstOrDefault() ?? "Claude could not complete the request.");
            if (reset is not null) Emit(AgentKind.UsageLimitReached, new JsonObject { ["resets_at"] = reset });
        }
        reset = null;
        JsonObject? final = null;
        if (data.Object("usage") is { } aggregate)
        {
            var servedUsage = data.Object("modelUsage");
            var active = servedUsage?.FirstOrDefault(row => served is not null && (row.Key.Split('[')[0] == served ||
                row.Value.Text("canonicalModel") == served)).Value as JsonObject;
            active ??= servedUsage is { Count: 1 } ? servedUsage.First().Value as JsonObject : null;
            final = LastUsage?.Copy() ?? priorUsage?.Copy() ?? ProviderContent.Usage(null, null);
            if (LastUsage is null && final.Text("freshness") == "current") final["freshness"] = "last_known";
            var size = active.Number("contextWindow") ?? final.Number("context_window");
            final["context_window"] = window is { } limit && size is { } maximum ? Math.Min(limit, maximum) : window ?? size;
            var values = new[] { "input_tokens", "output_tokens", "cache_read_input_tokens", "cache_creation_input_tokens" }
                .Select(aggregate.Number).OfType<long>().ToArray();
            final["turn_processed_tokens"] = values.Length > 0 ? values.Sum() : null;
            final["total_processed_tokens"] = null;
            final["cost_usd"] = data["total_cost_usd"]?.DeepClone();
            final["duration_ms"] = data.Number("duration_ms");
            priorUsage = final;
        }
        if (!failed && blocks.Count == 0 && data.Trimmed("result") is { } output) Item(NewId("answer"), TextItem(output), true);
        BackgroundCount();
        if (!failed && blocks.Count > 0) Interrupted = false;
        Finish(failed ? "failed" : "completed", usage: final);
        blocks.Clear();
        observedRequests.Clear();
        stopReasons.Clear();
        streamId = null;
        usageMessage = null;
        requestUsage.Clear();
    }
}
