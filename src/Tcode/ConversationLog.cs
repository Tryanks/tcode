using System.Text.Json.Nodes;
using Tcode.Host;

namespace Tcode;

internal sealed record ConversationEntry(string Key, string Kind, JsonNode Data, string Text, string Author, int Position, long Elided, string ItemId = "")
{
    internal IReadOnlyList<ConversationEntry>? Activities { get; init; }
    internal int Turn { get; init; }
    internal long? StartedAt { get; init; }
    internal long? FinishedAt { get; init; }
    internal bool Streaming { get; init; }
    internal string? Origin { get; init; }
    internal bool Background { get; init; }
    internal bool UndoAvailable { get; init; }
    internal bool OriginalBranch { get; init; }
    internal IReadOnlyList<SessionEntry> Removed { get; init; } = [];
    internal int RemovedTurns { get; init; }
    internal bool ActionsInFooter { get; init; }
    internal bool HasFollowingTurn { get; init; }
    internal ConversationEntry? FooterMessage { get; init; }
}

internal sealed partial class ConversationLog
{
    private readonly List<ConversationEntry> entries = [];
    private readonly Dictionary<string, ConversationEntry> byKey = [];
    private SessionTimeline timeline = new();
    private string?[] lastAnswers = [];
    private bool[] prompts = [];
    private long snapshotOffset;
    private (string Host, string Session, long Start) thread;
    private JsonNode? first;
    private JsonNode? last;

    internal IReadOnlyList<ConversationEntry> Read(string host, string session, IReadOnlyList<JsonNode> records,
        long snapshotTurns = 0, int snapshotLength = 0, long historyFrom = 0)
    {
        int consumed = timeline.Count;
        if (thread != (host, session, historyFrom) || consumed > records.Count || consumed > 0 &&
            (!ReferenceEquals(records[0], first) || !ReferenceEquals(records[consumed - 1], last)))
        {
            timeline = new();
            snapshotOffset = 0;
            thread = (host, session, historyFrom);
        }
        else if (consumed == records.Count)
        {
            if (snapshotLength == consumed) snapshotOffset = Math.Max(0, snapshotTurns - timeline.Turns.Count);
            return entries;
        }
        while (timeline.Count < records.Count)
        {
            timeline.Apply(records[timeline.Count] as JsonObject ?? new JsonObject());
            if (snapshotLength == timeline.Count) snapshotOffset = Math.Max(0, snapshotTurns - timeline.Turns.Count);
        }
        first = records.Count == 0 ? null : records[0];
        last = records.Count == 0 ? null : records[^1];
        Project();
        return entries;
    }

    internal void Invalidate() => first = null;
    internal long AbsoluteTurn(ConversationEntry entry) => snapshotOffset + entry.Turn;

    internal string? CheckpointFor(int prompt)
    {
        var entry = timeline.Entries.FirstOrDefault(entry => entry.Row == prompt && entry.Kind == "user_message");
        return entry == null ? null : timeline.Turns[entry.Turn].Checkpoint;
    }

    internal string? ItemKey(string id, long? turn = null)
    {
        if (turn is { } target)
            return entries.FirstOrDefault(row => row.ItemId == id && AbsoluteTurn(row) == target)?.Key;
        return timeline.Last(id) is { } entry ? Key(entry) : null;
    }

    private static string Get(JsonNode? node, string key) => node is JsonObject obj ? obj[key]?.ToString() ?? "" : "";

    // Item IDs can repeat in later turns. The row counted back from the history end stays fixed when history is prepended.
    private string Key(SessionEntry entry)
    {
        string key = Get(entry.Event, "type") is "item_started" or "item_updated" or "item_completed" or "steer_requested"
            ? entry.Id : entry.Kind;
        return $"{thread.Start + entry.Row}/{key}";
    }

    private void Project()
    {
        byKey.Clear();
        entries.Clear();
        lastAnswers = new string?[timeline.Turns.Count];
        prompts = new bool[timeline.Turns.Count];
        int nextTurn = 0;
        foreach (var entry in timeline.Entries)
        {
            while (nextTurn < entry.Turn) FinishTurn(nextTurn++);
            string key = Key(entry);
            var data = entry.Content;
            var turn = timeline.Turns[entry.Turn];
            string kind = entry.Kind switch
            {
                "steer_requested" when entry.Accepted => "steer_accepted",
                "feedback" => "user_message",
                _ => entry.Kind
            };
            if (kind == "assistant_message") lastAnswers[entry.Turn] = key;
            if (entry.Kind is "user_message" or "steer_requested") prompts[entry.Turn] = true;
            string text = Get(data, kind switch { "command_execution" => "output", "plan" => "markdown", _ => "text" });
            var row = new ConversationEntry(key, kind, data, text, Get(entry.Author, "name"), entry.Row, entry.Elided ?? 0, entry.Id)
            {
                Turn = entry.Turn,
                Origin = entry.Origin,
                StartedAt = entry.StartedAt,
                FinishedAt = entry.EndedAt,
                Streaming = kind is "assistant_message" or "plan" && turn.Status == null &&
                    Get(entry.Event, "type") != "item_completed" && entry.EndedAt == null,
                Background = entry.Background,
                UndoAvailable = entry.UndoToken != null,
                OriginalBranch = entry.Branch != null,
                Removed = entry.Removed,
                RemovedTurns = entry.RemovedTurns.Count
            };
            if (entry.Kind is "user_message" or "steer_requested" or "assistant_message" or "plan") byKey[key] = row;
            entries.Add(row);
        }
        while (nextTurn < timeline.Turns.Count) FinishTurn(nextTurn++);
    }

    private void FinishTurn(int index)
    {
        var turn = timeline.Turns[index];
        long origin = thread.Start + turn.StartRow;
        int row = turn.EndRow ?? turn.StartRow;
        if (turn.Changes is { } changes && changes["changes"] is JsonArray { Count: > 0 })
            entries.Add(new($"changes/{origin}", "turn_changes_updated", changes, "", "", row, 0,
                turn.ProviderId ?? "") { Turn = index, FinishedAt = turn.EndedAt });
        if (turn.Status is null) return;
        if (turn.Status is "failed" or "interrupted")
            entries.Add(new($"notice/{origin}", "turn_completed", new JsonObject { ["status"] = turn.Status }, "", "",
                row, 0) { Turn = index });
        else if (turn.EndedAt is { } end)
            entries.Add(new($"turn-end/{origin}", "turn_time", new JsonObject(), end.ToString(), "", row, 0)
                { Turn = index, StartedAt = turn.StartedAt, FinishedAt = end });
    }
}
