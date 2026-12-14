using System.Text.Json.Nodes;

namespace Tcode;

internal sealed record ConversationEntry(string Key, string Kind, JsonNode Data, string Text, string Author, int Position, long Elided, string ItemId = "")
{
    internal IReadOnlyList<ConversationEntry>? Activities { get; init; }
    internal long? FinishedAt { get; init; }
    internal bool Streaming { get; init; }
    internal bool ActionsInFooter { get; init; }
    internal bool HasFollowingTurn { get; init; }
    internal ConversationEntry? FooterMessage { get; init; }
}

internal sealed partial class ConversationLog
{
    private readonly List<ConversationEntry> entries = [];
    private readonly Dictionary<string, int> positions = [];
    private readonly Dictionary<string, int> turnStarts = [];
    private readonly Dictionary<string, int> checkpoints = [];
    private readonly Dictionary<int, int> prompts = [];
    private readonly Dictionary<string, int> steerStarts = [];
    private (string Checkpoint, List<ConversationEntry> Entries, Dictionary<string, int> Checkpoints, Dictionary<int, int> Prompts, SortedList<int, ActionTurn> Turns)? undo;
    private int turnStart = -1;
    private bool closed = true;
    private int consumed;
    private (string, string) thread;
    private JsonNode? first;
    private JsonNode? last;

    internal IReadOnlyList<ConversationEntry> Read(string host, string session, IReadOnlyList<JsonNode> records, long snapshotTurns = 0, int snapshotLength = 0)
    {
        if (thread != (host, session) || consumed > records.Count || consumed > 0 &&
            (!ReferenceEquals(records[0], first) || !ReferenceEquals(records[consumed - 1], last)))
        {
            entries.Clear();
            positions.Clear();
            turnStarts.Clear();
            turns.Clear();
            snapshotOffset = 0;
            checkpoints.Clear();
            prompts.Clear();
            steerStarts.Clear();
            undo = null;
            turnStart = -1;
            closed = true;
            consumed = 0;
        }
        thread = (host, session);
        while (consumed < records.Count)
        {
            Apply(records[consumed], consumed);
            consumed++;
            if (snapshotLength == consumed) snapshotOffset = Math.Max(0, snapshotTurns - turns.Count);
        }
        first = consumed == 0 ? null : records[0];
        last = consumed == 0 ? null : records[consumed - 1];
        return entries;
    }

    internal string? CheckpointFor(int prompt)
    {
        return prompts.TryGetValue(prompt, out int start) && turns.TryGetValue(start, out var turn) ? turn.ProviderCheckpoint : null;
    }

    internal void Invalidate() => first = null;

    private static string Get(JsonNode? node, string key) => node is JsonObject obj ? obj[key]?.ToString() ?? "" : "";

    private void Apply(JsonNode record, int position)
    {
        if (record["event"] is not { } entry) return;
        string type = Get(entry, "type");
        string author = Get(record["author"], "name");
        long elided = (long?)record["elided"] ?? 0;
        string key, kind, text;
        if (turnStart < 0 && (type is "steer_requested" or "served_model" or "delta" or "warning" or "error" or "web_search" or
                "request_retry" or "context_compacted" or "thread_moved" or "worktree_resolved" or "control_action" or
                "unreadable_record" or "record_withheld" || (type is "item_started" or "item_updated" or "item_completed") && entry["parent_item_id"] == null))
        {
            turnStart = position;
            EnsureTurn(turnStart);
            closed = false;
        }
        switch (type)
        {
            case "turn_started": case "provider_relay":
                if (closed) turnStart = position;
                closed = false;
                EnsureTurn(turnStart);
                if (type == "turn_started")
                {
                    turnStarts[Get(entry, "turn_id")] = turnStart;
                    return;
                }
                turns[turnStart] = turns[turnStart] with { Relay = entry };
                if (entry["left"] is { } left) checkpoints[Get(left, "id")] = turnStart;
                break;
            case "turn_completed":
                int finished = turnStarts.GetValueOrDefault(Get(entry, "turn_id"), turnStart);
                if (turns.TryGetValue(finished, out var ended)) turns[finished] = ended with { Completed = entry["status"] != null };
                for (int at = entries.Count - 1; at >= 0 && entries[at].Position >= finished; at--)
                    if (entries[at].Streaming) entries[at] = entries[at] with { Streaming = false };
                closed = true;
                break;
            case "turn_checkpoint":
                var turnId = Get(entry, "turn_id");
                if (turnStart < 0) turnStart = position;
                int boundary = turnStarts.GetValueOrDefault(turnId, turnStart);
                EnsureTurn(boundary);
                if (Get(entry, "checkpoint_id") is { Length: > 0 } checkpoint)
                {
                    checkpoints[checkpoint] = boundary;
                    turns[boundary] = turns[boundary] with { ProviderCheckpoint = checkpoint };
                }
                return;
            case "steer_requested":
                if (turnStart < 0) turnStart = position;
                EnsureTurn(turnStart);
                turns[turnStart] = turns[turnStart] with { HasPrompt = true };
                steerStarts[Get(entry, "request_id")] = position;
                undo = null;
                break;
            case "steer_checkpoint":
                if (steerStarts.TryGetValue(Get(entry, "request_id"), out int steerPosition))
                    checkpoints[Get(entry, "checkpoint_id")] = steerPosition;
                return;
            case "rewind_undo_closed": undo = null; return;
            case "checkpoints_cleared":
                checkpoints.Clear();
                foreach (int keyToClear in turns.Keys.ToArray())
                {
                    var turn = turns[keyToClear];
                    turns[keyToClear] = turn with { ProviderCheckpoint = null };
                    if (turn.Relay?["left"]?["id"]?.ToString() is { Length: > 0 } leftId) checkpoints[leftId] = keyToClear;
                }
                undo = null;
                return;
            case "relay_undone": case "rewind_completed":
                string cutId = Get(entry, type == "relay_undone" ? "relay" : "checkpoint_id");
                if (Get(entry, "mode") == "files" || !checkpoints.TryGetValue(cutId, out int start)) break;
                undo = entry["undo_token"] is not null
                    ? (cutId, [..entries], new(checkpoints), new(prompts), new(turns)) : null;
                entries.RemoveAll(e => e.Position >= start);
                foreach (var keyToRemove in checkpoints.Where(kv => kv.Value >= start).Select(kv => kv.Key).ToArray()) checkpoints.Remove(keyToRemove);
                foreach (int keyToRemove in prompts.Keys.Where(i => i >= start).ToArray()) prompts.Remove(keyToRemove);
                foreach (var removed in turns.Keys.Where(key => key >= start).ToArray()) turns.Remove(removed);
                Reindex();
                turnStart = position;
                closed = false;
                break;
            case "rewind_undone":
                if (undo is { } old && old.Checkpoint == Get(entry, "checkpoint_id"))
                {
                    entries.Clear(); entries.AddRange(old.Entries);
                    turns.Clear(); foreach (var (keyToRestore, turn) in old.Turns) turns.Add(keyToRestore, turn);
                    checkpoints.Clear(); foreach (var mark in old.Checkpoints) checkpoints.Add(mark.Key, mark.Value);
                    prompts.Clear(); foreach (var prompt in old.Prompts) prompts.Add(prompt.Key, prompt.Value);
                    Reindex();
                    undo = null; closed = true;
                }
                return;
        }
        switch (type)
        {
            case "item_started":
            case "item_updated":
            case "item_completed":
                if (entry["content"] is not { } content) return;
                key = "item/" + Get(entry, "parent_item_id") + "/" + Get(entry, "id");
                kind = Get(content, "kind");
                if (kind == "user_message" && entry["parent_item_id"] is null && !positions.ContainsKey(key))
                {
                    if (closed || turnStart < 0) turnStart = position;
                    EnsureTurn(turnStart);
                    turns[turnStart] = turns[turnStart] with { HasPrompt = true };
                    prompts[position] = turnStart;
                    closed = false;
                    undo = null;
                }
                if (kind == "assistant_message" && entry["parent_item_id"] == null && !positions.ContainsKey(key) && turnStart >= 0)
                {
                    EnsureTurn(turnStart);
                    turns[turnStart] = turns[turnStart] with { LastAnswer = key };
                }
                text = Get(content, kind switch { "command_execution" => "output", "plan" => "markdown", _ => "text" });
                long? finishedAt = type == "item_completed" ? (long?)record["ts"] : null;
                if (positions.TryGetValue(key, out int oldIndex))
                {
                    var old = entries[oldIndex];
                    if (old.Text.StartsWith(text, StringComparison.Ordinal)) text = old.Text;
                    position = old.Position;
                    finishedAt ??= old.FinishedAt;
                    if (author.Length == 0) author = old.Author;
                }
                Put(new(key, kind, content, text, author, position, elided, Get(entry, "id"))
                {
                    FinishedAt = finishedAt,
                    Streaming = kind is "assistant_message" or "plan" && type != "item_completed" && finishedAt == null
                });
                return;
            case "delta":
                key = "item//" + Get(entry, "item_id");
                kind = Get(entry, "kind") switch { "reasoning_text" => "reasoning", "command_output" => "command_execution", _ => "assistant_message" };
                if (positions.TryGetValue(key, out int index))
                {
                    var old = entries[index];
                    entries[index] = old with { Text = old.Text + Get(entry, "text") };
                }
                else
                {
                    if (kind == "assistant_message" && turnStart >= 0)
                    {
                        EnsureTurn(turnStart);
                        turns[turnStart] = turns[turnStart] with { LastAnswer = key };
                    }
                    Put(new(key, kind, entry, Get(entry, "text"), "", position, 0, Get(entry, "item_id"))
                        { Streaming = kind == "assistant_message" });
                }
                return;
            case "turn_changes_updated":
                Put(new("changes/" + Get(entry, "turn_id"), type, entry, "", "", position, 0));
                return;
            case "steer_requested":
                Put(new("steer/" + Get(entry, "request_id"), type, entry, Get(entry, "text"), author, position, 0));
                return;
            case "steer_rejected":
                entries.RemoveAll(e => e.Key == "steer/" + Get(entry, "request_id"));
                Reindex();
                return;
            case "steer_accepted":
                key = "steer/" + Get(entry, "request_id");
                if (positions.TryGetValue(key, out int steer))
                    entries[steer] = entries[steer] with { Kind = type };
                return;
            case "approval_resolved":
                if (entry["decision"] is JsonObject feedback && feedback["feedback"] is { } body)
                    Put(new("notice/" + position, "user_message", entry, body.ToString(), author, position, 0));
                return;
            case "turn_completed":
                if (Get(entry, "status") != "failed" && Get(entry, "status") != "interrupted")
                {
                    if (record["ts"] is JsonValue time && time.TryGetValue<long>(out long end))
                    {
                        int start = turnStarts.GetValueOrDefault(Get(entry, "turn_id"), turnStart);
                        Put(new("turn-end/" + position, "turn_time", entry, end.ToString(), "", position, 0, start.ToString()));
                    }
                    return;
                }
                break;
            case "warning":
            case "error":
            case "provider_start_failed":
            case "request_retry":
            case "provider_relay":
            case "context_compacted":
            case "control_action":
            case "settings_kept":
            case "session_moved":
            case "rewind_completed":
            case "rewind_failed":
            case "rewind_undone":
            case "record_withheld":
            case "unreadable_record":
            case "worktree_resolved":
            case "user_input_resolved":
                break;
            default:
                return;
        }
        Put(new("notice/" + position, type, entry, "", author, position, 0));
    }

    private void Reindex()
    {
        positions.Clear();
        for (int index = 0; index < entries.Count; index++)
            positions[entries[index].Key] = index;
    }

    private void Put(ConversationEntry entry)
    {
        if (positions.TryGetValue(entry.Key, out int index)) entries[index] = entry;
        else
        {
            positions.Add(entry.Key, entries.Count);
            entries.Add(entry);
        }
    }
}
