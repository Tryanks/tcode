using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed class SessionTurn(int startRow, long? startedAt)
{
    public int StartRow { get; } = startRow;
    public int? EndRow { get; internal set; }
    public long? StartedAt { get; internal set; } = startedAt;
    public long? EndedAt { get; internal set; }
    public string? ProviderId { get; internal set; }
    public string? Checkpoint { get; internal set; }
    public string? Status { get; internal set; }
    public string? ServedModel { get; internal set; }
    public bool Running { get; internal set; }
    public JsonObject? Changes { get; internal set; }
    internal int? ChangesRow;
    public JsonObject? Relay { get; internal set; }
    public JsonObject? Usage { get; internal set; }
    public Dictionary<string, string> SteerCheckpoints { get; } = [];
    public long ToolMilliseconds { get; private set; }
    public long? Elapsed => EndedAt - StartedAt;
    internal bool Closed;
    private readonly HashSet<string> open = [];
    private long? started;

    internal void Tool(string id, long? ts, bool active)
    {
        if (active)
        {
            open.Add(id);
            started ??= ts;
        }
        else if (open.Remove(id) && open.Count == 0) EndTools(ts);
    }

    internal void EndTools(long? ts)
    {
        if (started is { } since && ts > since) ToolMilliseconds += ts.Value - since;
        open.Clear();
        started = null;
    }
}

public sealed class SessionEntry(string id, int turn, int row, long? startedAt, JsonObject data)
{
    private StringBuilder? streamed;
    private JsonObject Payload => data["content"] as JsonObject ?? data;
    public string Id { get; } = id;
    public int Turn { get; internal set; } = turn;
    public int Row { get; } = row;
    public long? StartedAt { get; } = startedAt;
    public long? EndedAt { get; internal set; }
    public bool Background { get; internal set; }
    public JsonObject Event
    {
        get
        {
            if (streamed != null)
            {
                Payload[TextField(Kind)] = streamed.ToString();
                streamed = null;
            }
            return data;
        }
        internal set { streamed = null; data = value; }
    }
    public JsonObject Content => Event["content"] as JsonObject ?? Event;
    public string Kind => Payload["kind"] is JsonValue value && value.TryGetValue<string>(out var kind)
        ? kind : (string?)data["type"] ?? "";

    internal static string McpToolName(string wire)
    {
        var separator = wire.IndexOf("__", StringComparison.Ordinal);
        if (separator <= 0 || separator + 2 == wire.Length || wire.StartsWith("mcp__", StringComparison.Ordinal) || wire.Contains('/'))
            return wire;
        return wire[..separator] + "/" + wire[(separator + 2)..];
    }

    internal static JsonObject? McpArguments(string? name, JsonNode? value)
    {
        if (value is not JsonObject wrapper || wrapper["tool_input"] is not JsonObject arguments ||
            wrapper["tool_name"] is not JsonValue field || !field.TryGetValue<string>(out var wire)) return null;
        wire = wire.Trim();
        if (!wire.Contains("__", StringComparison.Ordinal) && !wire.Contains('/')) return null;
        return name == McpToolName(wire) || name == "mcp__" + wire ? arguments : null;
    }

    internal static string TextField(string kind) => kind switch
    {
        "command_execution" => "output",
        "plan" => "markdown",
        _ => "text"
    };

    internal void Append(string text)
    {
        streamed ??= new StringBuilder((string?)Payload[TextField(Kind)]);
        streamed.Append(text);
    }

    public string? Origin { get; internal set; }
    public JsonObject? Author { get; internal set; }
    public long? Elided { get; internal set; }
    public bool Accepted { get; internal set; }
    internal bool Finished { get; set; }
    internal List<int>? StreamRows;
    public string? UndoToken { get; internal set; }
    public string? Branch { get; internal set; }
    public IReadOnlyList<SessionEntry> Removed { get; internal set; } = [];
    public IReadOnlyList<SessionTurn> RemovedTurns { get; internal set; } = [];
    public bool Work => Kind is "command_execution" or "file_change" or "tool_call" or "subagent"
        or "image_read" or "web_search" or "other";
}

public sealed class SessionTimeline
{
    internal Action<int>? Superseded { get; init; }
    private readonly List<SessionEntry> entries = [];
    private readonly List<SessionTurn> turns = [];
    private readonly Dictionary<string, SessionEntry> latest = [];
    private readonly Dictionary<string, SessionEntry> users = [];
    private readonly Dictionary<string, JsonObject> approvals = [];
    private readonly Dictionary<(string Child, string Request), JsonNode?> childAnswers = [];
    private SessionEntry? undo;
    private int undoKept;
    private Dictionary<string, string>? removedSteers;
    private long nextSynthetic;
    private string? lastServed;
    private string? beforeCompaction;
    public IReadOnlyList<SessionTurn> Turns => turns;
    public IReadOnlyList<SessionEntry> Entries => entries;
    public IReadOnlyCollection<JsonObject> PendingApprovals => approvals.Values;
    public IReadOnlyDictionary<(string Child, string Request), JsonNode?> ChildAnswers => childAnswers;
    public JsonObject? PendingInput { get; private set; }
    public JsonObject? Usage { get; private set; }
    public JsonObject? Goal { get; private set; }
    public JsonObject? Resume { get; private set; }
    public JsonObject? Retry { get; private set; }
    public string? Model { get; private set; }
    public string? ProviderSessionId { get; private set; }
    public string? RewindUnavailable { get; private set; }
    public JsonArray Steps { get; private set; } = [];
    public string? Explanation { get; private set; }
    public int Count { get; private set; }
    public bool Running => turns.Count > 0 && turns[^1].Running;
    public SessionTurn? Current => turns.Count == 0 ? null : turns[^1];
    public string? LastPromptCheckpoint
    {
        get
        {
            if (Current is not { } turn) return null;
            if (turn.SteerCheckpoints.Count > 0)
                for (int i = entries.Count - 1; i >= 0 && entries[i].Turn == turns.Count - 1; i--)
                    if (entries[i] is { Kind: "steer_requested", Accepted: true } steer &&
                        turn.SteerCheckpoints.TryGetValue(steer.Id, out var checkpoint)) return checkpoint;
            return turn.Checkpoint;
        }
    }

    public SessionEntry? Last(string id) => latest.GetValueOrDefault(id);

    private static JsonObject? VisualInput(JsonObject content)
    {
        var name = content["name"]?.ToString();
        return name is "mcp__tcode_visualize__visualize" or "tcode_visualize/visualize"
            || name == "visualize" && content["server"]?.ToString() == "tcode_visualize"
            ? content["input"] as JsonObject : null;
    }

    internal SessionEntry? FindVisual(JsonObject input, bool fromGateway)
    {
        var html = input["html"]?.ToString();
        string key = string.IsNullOrWhiteSpace(html) ? "path" : "html";
        for (int i = entries.Count - 1; i >= 0 && entries[i].Turn == turns.Count - 1; i--)
        {
            var entry = entries[i];
            if (entry.Kind != "tool_call" || entry.Finished != fromGateway) continue;
            if (fromGateway && entry.Event["from_visualize"] is null) break;
            if (VisualInput(entry.Content) is { } source &&
                source["title"]?.ToString().Trim() == input["title"]?.ToString().Trim() &&
                JsonNode.DeepEquals(source[key], input[key])) return entry;
        }
        return null;
    }

    public static SessionTimeline Fold(IReadOnlyList<JsonObject> records)
    {
        var result = new SessionTimeline();
        foreach (var record in records) result.Apply(record);
        return result;
    }

    public JsonArray TurnMarks()
    {
        JsonArray marks = [];
        var work = new int[turns.Count];
        var messages = new string?[turns.Count];
        foreach (var entry in entries)
        {
            if (entry.Kind == "user_message") messages[entry.Turn] ??= (string?)entry.Content["text"] ?? "";
            else if (entry.Work) work[entry.Turn]++;
        }
        for (int i = 0; i < turns.Count; ++i)
        {
            if (messages[i] is not { } message) continue;
            var turn = turns[i];
            var collapsed = string.Join(' ', message.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
            var head = new StringBuilder();
            int length = 0;
            foreach (var rune in collapsed.EnumerateRunes())
            {
                if (++length > 200) break;
                head.Append(rune.ToString());
            }
            JsonObject mark = new()
            {
                ["turn"] = i, ["message"] = length > 200 ? head.ToString().TrimEnd() + "…" : collapsed
            };
            if (turn.StartedAt is { } start) mark["started_at"] = start;
            if (turn.EndedAt is { } end) mark["ended_at"] = end;
            if (turn.Status != null) mark["status"] = turn.Status;
            if (turn.Running) mark["running"] = true;
            if (work[i] > 0) mark["work"] = work[i];
            marks.Add((JsonNode)mark);
        }
        return marks;
    }

    public void MarkIdle()
    {
        Retry = null;
        foreach (var turn in turns) turn.Running = false;
        approvals.Clear();
        PendingInput = null;
    }

    private static long? Number(JsonNode? node)
    {
        if (node is not JsonValue value) return null;
        if (value.TryGetValue<long>(out var n)) return n;
        if (value.TryGetValue<int>(out var i)) return i;
        return value.TryGetValue<ulong>(out var u) ? (long)Math.Min(u, long.MaxValue) : null;
    }

    private static JsonObject Payload(JsonObject data)
    {
        var copy = (JsonObject)data.DeepClone();
        copy.Remove("type");
        return copy;
    }

    public void Apply(JsonObject record) => ApplyRecord(record);

    private static string? WithoutWindow(string? model)
        => model != null && (model.EndsWith("[1m]", StringComparison.OrdinalIgnoreCase) ||
            model.EndsWith("[2m]", StringComparison.OrdinalIgnoreCase)) ? model[..^4] : model;

    private static bool IsText(JsonNode? value)
        => value is JsonValue scalar && scalar.TryGetValue<string>(out _);

    private static bool Readable(JsonObject data)
    {
        if (!IsText(data["type"])) return false;
        static bool TextFields(JsonObject value, params ReadOnlySpan<string> keys)
        {
            foreach (var key in keys)
                if (value[key] is { } field && !IsText(field)) return false;
            return true;
        }
        if (!TextFields(data, "id", "request_id", "turn_id", "checkpoint_id", "parent_item_id")) return false;
        return (string?)data["type"] switch
        {
            "item_started" or "item_updated" or "item_completed" =>
                data["id"] != null && data["content"] is JsonObject item && IsText(item["kind"]) &&
                TextFields(item, "status", "text", "markdown", "output") && (string?)item["kind"] switch
                {
                    "command_execution" => TextFields(item, "command"),
                    "tool_call" => TextFields(item, "name") && (item["image_reads"] is not JsonArray pictures ||
                        pictures.OfType<JsonObject>().All(image => TextFields(image, "data_base64"))),
                    "subagent" => TextFields(item, "agent_type", "description", "summary"),
                    _ => true
                },
            "provider_relay" => IsText(data["from_provider"]) && IsText(data["to_provider"]) &&
                (data["left"] == null || data["left"] is JsonObject left && IsText(left["id"])),
            "session_started" or "served_model" => TextFields(data, "provider_session_id", "model"),
            "provider_start_failed" => TextFields(data, "status"),
            "turn_completed" => TextFields(data, "status") &&
                (data["usage"] is not JsonObject usage || TextFields(usage, "freshness")),
            "turn_changes_updated" => TextFields(data, "completeness"),
            "steer_requested" => TextFields(data, "text"),
            "user_input_requested" => TextFields(data, "delivery"),
            "delta" => IsText(data["kind"]) && IsText(data["item_id"]) && IsText(data["text"]),
            "item_backgrounded" => IsText(data["item_id"]),
            "token_usage" => TextFields(data, "freshness"),
            "context_compacted" => data["in_progress"] == null ||
                data["in_progress"] is JsonValue progress && progress.TryGetValue<bool>(out _),
            "rewind_completed" => TextFields(data, "mode", "undo_token", "later_history", "relay"),
            "rewind_availability" => TextFields(data, "unavailable"),
            "relay_undone" => IsText(data["relay"]) && TextFields(data, "mode", "undo_token", "later_history"),
            "child_request_settled" => IsText(data["child_id"]),
            "plan_updated" => TextFields(data, "explanation"),
            _ => true
        };
    }

    internal static JsonObject ReadEvent(JsonObject record)
        => record["event"] is JsonObject data && Readable(data) ? data :
            new JsonObject { ["type"] = "unreadable_record", ["line"] = record.ToJsonString() };

    internal JsonObject ApplyRecord(JsonObject record)
    {
        int row = Count++;
        var data = ReadEvent(record);
        string type = (string?)data["type"] ?? "";
        long? ts = Number(record["ts"]);
        string request = (string?)data["request_id"] ?? "";
        string id = (string?)data["id"] ?? "";
        string? checkpoint = (string?)data["checkpoint_id"];
        var parent = data["parent_item_id"];
        var kind = type is "item_started" or "item_updated" or "item_completed"
            ? (string?)data["content"]?["kind"] : null;
        bool opens = type switch
        {
            "turn_started" or "provider_relay" => Current is null or { Closed: true },
            "item_started" or "item_updated" or "item_completed" => parent == null &&
                (kind == "user_message" ? Current is null or { Closed: true } &&
                    (!users.TryGetValue(id, out var previous) || type != "item_updated" &&
                        previous is { Kind: "user_message", Finished: true }) : Current == null),
            "steer_requested" or "served_model" or "turn_changes_updated" or "turn_checkpoint" or
                "provider_start_failed" or "error" or "warning" or "request_retry" or "delta" or
                "context_window_changed" or "settings_kept" or "session_moved" or "thread_moved" or
                "worktree_resolved" or "control_action" or "unreadable_record" or "record_withheld" => Current == null,
                "context_compacted" => Current == null && !((bool?)data["in_progress"] == true && (string?)Usage?["freshness"] == "compacting"),
            "session_closed" => data["reason"] != null && Current == null,
            _ => false
        };
        if (opens) turns.Add(new(row, ts));
        SessionEntry? added = null;
        switch (type)
        {
            case "session_started":
                Resume = data["resume"] as JsonObject;
                ProviderSessionId = (string?)data["provider_session_id"];
                Model = (string?)data["model"] ?? Model;
                lastServed = Model;
                break;
            case "served_model":
                var served = (string?)data["model"];
                if (Current != null) Current.ServedModel = served;
                if (WithoutWindow(lastServed) != WithoutWindow(served)) added = Note("model", data, row, ts);
                lastServed = served;
                break;
            case "turn_started":
                Retry = null;
                if ((string?)Usage?["freshness"] == "current") Usage!["freshness"] = "last_known";
                var started = turns[^1];
                started.ProviderId = (string?)data["turn_id"];
                started.StartedAt = ts ?? started.StartedAt;
                started.Running = true;
                break;
            case "turn_retry":
                Retry = data["retry"] as JsonObject;
                break;
            case "turn_completed":
                var final = data["usage"] as JsonObject;
                if (final != null) UpdateUsage(final, true);
                if (Current is { } completed)
                {
                    completed.EndRow = row;
                    completed.EndedAt = ts ?? completed.EndedAt;
                    completed.Status = (string?)data["status"];
                    completed.Running = false;
                    completed.Closed = true;
                    completed.Usage = final == null ? null : Usage?.DeepClone().AsObject();
                    completed.EndTools(ts);
                }
                break;
            case "session_closed":
                MarkIdle();
                if (data["reason"] != null) added = Note("error", data, row, ts);
                break;
            case "turn_checkpoint":
            case "turn_changes_updated":
                string? providerId = (string?)data["turn_id"];
                var target = turns.LastOrDefault(t => providerId != null && t.ProviderId == providerId) ?? turns[^1];
                if (!string.IsNullOrEmpty(providerId) || type == "turn_checkpoint") target.ProviderId = providerId;
                if (type == "turn_checkpoint") target.Checkpoint = checkpoint;
                else
                {
                    if (target.ChangesRow is { } prior && data["changes"] is JsonArray) Superseded?.Invoke(prior);
                    target.Changes = data;
                    target.ChangesRow = row;
                }
                break;
            case "steer_checkpoint":
                if (users.TryGetValue(request, out var steer) && checkpoint != null)
                    turns[steer.Turn].SteerCheckpoints[request] = checkpoint;
                break;
            case "checkpoints_cleared":
                foreach (var turn in turns)
                {
                    turn.Checkpoint = null;
                    turn.SteerCheckpoints.Clear();
                }
                CloseUndo();
                foreach (var entry in entries) entry.Branch = null;
                break;
            case "rewind_undo_closed":
                CloseUndo();
                break;
            case "rewind_availability":
                RewindUnavailable = (string?)data["unavailable"];
                break;
            case "rewind_completed":
            case "relay_undone":
                added = Rewind(data, row, ts);
                break;
            case "rewind_undone":
                if (undo != null && (string?)undo.Content["checkpoint_id"] == checkpoint) UndoRewind(undo);
                break;
            case "provider_relay":
                turns[^1].Relay = data;
                added = Note("relay", data, row, ts);
                break;
            case "item_started":
            case "item_updated":
            case "item_completed":
                if (parent != null || kind == null) break;
                added = Merge(id, row, ts, data, kind, type == "item_completed");
                break;
            case "delta":
                added = Delta(data, row, ts);
                if (Superseded != null && added != null && (string?)data["text"] is { Length: > 0 })
                    (added.StreamRows ??= []).Add(row);
                break;
            case "item_backgrounded":
                if (parent == null && Last((string?)data["item_id"] ?? "") is { } background)
                {
                    background.Background = true;
                    Current?.Tool(background.Id, ts, false);
                }
                break;
            case "steer_requested":
                CloseUndo();
                if (!users.ContainsKey(request)) added = Add(request, row, ts, data);
                break;
            case "steer_accepted":
            case "steer_rejected":
                if (users.TryGetValue(request, out var pending) && !pending.Accepted && pending.Kind == "steer_requested")
                {
                    entries.Remove(pending);
                    if (type == "steer_accepted")
                    {
                        pending.Accepted = true;
                        if (Running) pending.Turn = turns.Count - 1;
                        entries.Add(pending);
                    }
                    Reindex();
                }
                break;
            case "approval_requested":
                approvals[id] = Payload(data);
                break;
            case "approval_resolved":
                approvals.Remove(request);
                if (data["decision"] is JsonObject decision && decision["feedback"] is { } feedback)
                    added = Note("feedback", new() { ["type"] = "feedback", ["text"] = feedback.DeepClone() }, row, ts);
                break;
            case "user_input_requested":
                PendingInput = Payload(data);
                PendingInput["delivery"] ??= "blocking";
                break;
            case "user_input_resolved":
                if ((string?)PendingInput?["request_id"] == request) PendingInput = null;
                break;
            case "child_request_settled":
                childAnswers[((string?)data["child_id"] ?? "", request)] = data["answer"];
                break;
            case "token_usage":
                UpdateUsage(Payload(data), false);
                break;
            case "plan_updated":
                Steps = data["steps"] as JsonArray ?? [];
                Explanation = (string?)data["explanation"];
                break;
            case "goal_updated":
                Goal = data["goal"] as JsonObject;
                break;
            case "warning" when data["operation"]?.ToString() == "compact":
                if ((string?)Usage?["freshness"] == "compacting")
                    Usage!["freshness"] = beforeCompaction ?? "awaiting_observation";
                beforeCompaction = null;
                added = Note("warning", data, row, ts);
                break;
            case "context_compacted":
                Usage ??= new();
                bool compacting = (bool?)data["in_progress"] == true;
                if (compacting && (string?)Usage["freshness"] == "compacting") break;
                beforeCompaction = compacting ? (string?)Usage["freshness"] : null;
                Usage["freshness"] = compacting ? "compacting" : "awaiting_observation";
                if (!compacting)
                    foreach (var key in new[] { "used_tokens", "input_tokens", "cached_input_tokens", "output_tokens" })
                        Usage[key] = null;
                added = Note("compacted", data, row, ts);
                break;
            case "usage_limit_reached":
                var error = entries.LastOrDefault(e => e.Kind == "error");
                if (error != null) error.Event["limit_resets_at"] = data["resets_at"]?.DeepClone();
                break;
            case "request_retry" when entries.LastOrDefault()?.Kind == "request_retry":
                entries[^1].Event = (JsonObject)data.DeepClone();
                break;
            case "turn_accepted" or "provider_options" or "provider_commands" or "provider_models" or "session_model"
                or "mcp_servers_not_attached" or "background_tasks_changed" or "background_task_list"
                or "settings_applied" or "rewind_previewed" or "worktree_requested":
                break;
            default:
                if (Current != null) added = Note(Prefix(type), data, row, ts);
                break;
        }
        if (added != null)
        {
            if (IsText(record["origin"])) added.Origin ??= (string?)record["origin"];
            added.Author ??= record["author"] as JsonObject;
            added.Elided = Number(record["elided"]) ?? added.Elided;
        }
        return data;
    }

    private void UpdateUsage(JsonObject data, bool final)
    {
        var updated = (JsonObject)data.DeepClone();
        updated["context_window"] ??= Usage?["context_window"]?.DeepClone();
        var processed = Number(data["turn_processed_tokens"]);
        if (final && processed is { } tokens)
        {
            long previous = Number(Usage?["total_processed_tokens"]) ?? 0;
            updated["total_processed_tokens"] = Current?.Status == null
                ? previous + Math.Min(tokens, long.MaxValue - previous)
                : previous;
        }
        else if (!final && (processed != null || data["total_processed_tokens"] == null)
            && Usage?["total_processed_tokens"] is { } previous)
            updated["total_processed_tokens"] = previous.DeepClone();
        Usage = updated;
    }

    private static string Prefix(string type) => type switch
    {
        "provider_start_failed" => "error",
        "worktree_resolved" => "worktree",
        "request_retry" => "retry",
        "control_action" => "control",
        "session_moved" => "moved",
        "unreadable_record" => "unreadable",
        "record_withheld" => "withheld",
        "rewind_failed" or "rewind_undo_failed" => "rewind-failed",
        _ => type.Replace('_', '-')
    };

    private SessionEntry Note(string prefix, JsonObject data, int row, long? ts)
    {
        string basis = $"{prefix}-{ts ?? ++nextSynthetic}";
        string id = basis;
        for (int n = 1; latest.ContainsKey(id); ++n) id = $"{basis}-{n}";
        return Add(id, row, ts, data);
    }

    private SessionEntry Add(string id, int row, long? ts, JsonObject data)
    {
        if (turns.Count == 0) turns.Add(new(row, ts));
        var entry = new SessionEntry(id, turns.Count - 1, row, ts, (JsonObject)data.DeepClone());
        entries.Add(entry);
        Index(entry);
        return entry;
    }

    private void Index(SessionEntry entry)
    {
        latest[entry.Id] = entry;
        if (entry.Kind is "steer_requested" or "user_message") users[entry.Id] = entry;
    }

    private void Reindex()
    {
        latest.Clear();
        users.Clear();
        foreach (var entry in entries) Index(entry);
    }

    private SessionEntry Merge(string id, int row, long? ts, JsonObject data, string kind, bool complete)
    {
        SessionEntry? entry = Last(id);
        if (kind == "tool_call" && data["content"] is JsonObject item &&
            SessionEntry.McpArguments(item["name"]?.ToString(), item["input"]) is { } arguments)
        {
            data = (JsonObject)data.DeepClone();
            data["content"]!["input"] = arguments.DeepClone();
        }
        if (kind == "tool_call" && data["from_visualize"] is null && data["content"] is JsonObject content &&
            content["status"]?.ToString() is "completed" or "in_progress" && VisualInput(content) is { } input &&
            FindVisual(input, fromGateway: true) is { } fallback &&
            (entry is null ? complete : entry.Row < fallback.Row))
        {
            entries.Remove(fallback);
            Reindex();
        }
        if (entry == null || entry.Finished && !entry.Background && entry.Turn < turns.Count - 1)
        {
            if (kind == "user_message") CloseUndo();
            entry = Add(id, row, ts, data);
        }
        else
        {
            var incoming = (JsonObject)data.DeepClone();
            var next = incoming["content"]!.AsObject();
            var before = entry.Content;
            if (entry.Kind == "steer_requested" && kind == "user_message")
            {
                before["text"] = next["text"]?.DeepClone();
                before["attachments"] = next["attachments"]?.DeepClone();
            }
            else
            {
                if (kind == entry.Kind || kind == "plan" && entry.Kind == "assistant_message")
                {
                    switch (kind)
                    {
                        case "assistant_message":
                        case "reasoning":
                        case "plan":
                        case "command_execution":
                            var key = SessionEntry.TextField(kind);
                            string old = (string?)before[SessionEntry.TextField(entry.Kind)] ?? "";
                            string replacement = (string?)next[key] ?? "";
                            if (complete && entry.StreamRows != null && replacement.Length != 0 &&
                                replacement.StartsWith(old, StringComparison.Ordinal))
                                foreach (int position in entry.StreamRows) Superseded?.Invoke(position);
                            if (old.StartsWith(replacement, StringComparison.Ordinal)) next[key] = old;
                            break;
                        case "plan_mode_entered":
                            next["reason"] ??= before["reason"]?.DeepClone();
                            break;
                        case "file_change":
                            if (next["changes"] is JsonArray changed && before["changes"] is JsonArray prior)
                                foreach (var file in changed.OfType<JsonObject>())
                                    file["diff"] ??= prior.OfType<JsonObject>()
                                        .FirstOrDefault(f => JsonNode.DeepEquals(f["path"], file["path"]))?["diff"]?.DeepClone();
                            break;
                        case "subagent":
                            foreach (string name in new[] { "summary", "model", "effort" })
                                next[name] ??= before[name]?.DeepClone();
                            break;
                    }
                }
                entry.Event = incoming;
            }
        }
        entry.StreamRows = null;
        if (complete)
        {
            entry.Finished = true;
            entry.EndedAt = ts ?? entry.EndedAt;
        }
        if (entry.Work && Current is { Closed: false } current)
            current.Tool(id, ts, !entry.Background && !complete && ((string?)data["type"] == "item_started"
                || (string?)entry.Content["status"] is null or "in_progress"));
        if (kind == "file_change" && complete && (string?)entry.Content["status"] == "completed")
            FoldChanges(entry.Turn);
        return entry;
    }

    private void FoldChanges(int turn)
    {
        var target = turns[turn];
        if ((string?)target.Changes?["completeness"] == "exact") return;
        var files = new Dictionary<string, JsonObject>(StringComparer.Ordinal);
        foreach (var entry in entries)
        {
            if (entry.Turn != turn || entry.Kind != "file_change" || !entry.Finished ||
                (string?)entry.Content["status"] != "completed" || entry.Content["changes"] is not JsonArray changes)
                continue;
            foreach (var change in changes.OfType<JsonObject>())
            {
                if (change["path"] is not JsonValue path || !path.TryGetValue<string>(out var key)) continue;
                if (!files.TryGetValue(key, out var previous))
                {
                    files[key] = (JsonObject)change.DeepClone();
                    continue;
                }
                previous["kind"] = change["kind"]?.DeepClone();
                if (change["diff"] is not { } fragment) continue;
                string prior = previous["diff"]?.ToString() ?? "";
                string separator = prior.Length > 0 && !prior.EndsWith('\n') ? "\n" : "";
                previous["diff"] = prior + separator + fragment;
            }
        }
        target.Changes = new() { ["completeness"] = "partial", ["changes"] = new JsonArray([.. files.Values]) };
    }

    private SessionEntry? Delta(JsonObject data, int row, long? ts)
    {
        string id = (string?)data["item_id"] ?? "";
        string text = (string?)data["text"] ?? "";
        string? kind = (string?)data["kind"] switch
        {
            "command_output" => "command_execution", "reasoning_text" => "reasoning",
            "assistant_text" => "assistant_message", _ => null
        };
        if (kind == null) return null;
        if (Last(id) is { } entry && (entry.Background || entry.Turn == turns.Count - 1))
        {
            if (entry.Kind != kind && !(kind == "assistant_message" && entry.Kind == "plan")) return null;
            entry.Append(text);
            return entry;
        }
        var content = new JsonObject { ["kind"] = kind, [SessionEntry.TextField(kind)] = text };
        if (kind == "command_execution")
        {
            content["command"] = "";
            content["status"] = "in_progress";
            content["exit_code"] = null;
        }
        return Add(id, row, ts, new() { ["type"] = "item_started", ["id"] = id, ["content"] = content });
    }

    private void CloseUndo()
    {
        if (undo != null) undo.UndoToken = null;
        undo = null;
        removedSteers = null;
    }

    private SessionEntry? Rewind(JsonObject data, int row, long? ts)
    {
        if (turns.Count == 0) return null;
        var relay = (string?)data["relay"];
        var checkpoint = (string?)data["checkpoint_id"];
        int cut = relay != null ? turns.FindIndex(t => (string?)t.Relay?["left"]?["id"] == relay)
            : checkpoint != null && (string?)data["mode"] != "files" ? turns.FindIndex(t => t.Checkpoint == checkpoint) : -1;
        SessionEntry? steer = null;
        if (cut < 0 && checkpoint != null && (string?)data["mode"] != "files")
        {
            foreach (var turn in turns)
            {
                if (turn.SteerCheckpoints.FirstOrDefault(kv => kv.Value == checkpoint).Key is not { } request
                    || !users.TryGetValue(request, out steer)) continue;
                cut = steer.Turn;
                break;
            }
        }
        if (cut < 0) return Note("rewound", data, row, ts);
        CloseUndo();
        int kept = cut + (steer == null ? 0 : 1);
        int from = steer == null ? entries.FindIndex(e => e.Turn >= cut) : entries.IndexOf(steer);
        if (from < 0) from = entries.Count;
        var removed = entries.GetRange(from, entries.Count - from);
        var removedTurns = turns.GetRange(kept, turns.Count - kept);
        entries.RemoveRange(from, removed.Count);
        turns.RemoveRange(kept, removedTurns.Count);
        if (steer != null)
        {
            var retained = turns[cut];
            retained.Closed = true;
            retained.Running = false;
            removedSteers = new(retained.SteerCheckpoints);
            foreach (var item in removed) retained.SteerCheckpoints.Remove(item.Id);
        }
        Reindex();
        MarkIdle();
        Steps = [];
        Explanation = null;
        Usage = null;
        beforeCompaction = null;
        turns.Add(new(row, ts));
        var divider = Note("rewound", data, row, ts);
        divider.Removed = removed;
        divider.RemovedTurns = removedTurns;
        if (data["undo_token"] is JsonNode token)
        {
            divider.UndoToken = token.GetValue<string>();
            if ((string?)data["later_history"] == "branch") divider.Branch = divider.UndoToken;
            undo = divider;
            undoKept = kept;
        }
        return divider;
    }

    private void UndoRewind(SessionEntry divider)
    {
        var tail = entries.Where(e => e.Turn >= divider.Turn && e != divider).ToArray();
        entries.RemoveAll(e => e.Turn >= divider.Turn);
        turns.RemoveRange(undoKept, turns.Count - undoKept);
        if (removedSteers != null && Current != null)
            foreach (var (id, checkpoint) in removedSteers) Current.SteerCheckpoints[id] = checkpoint;
        turns.AddRange(divider.RemovedTurns);
        entries.AddRange(divider.Removed);
        foreach (var entry in tail)
        {
            entry.Turn = Math.Max(0, turns.Count - 1);
            entries.Add(entry);
        }
        CloseUndo();
        Reindex();
    }
}
