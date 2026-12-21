using System.Text.Json.Nodes;

namespace Tcode;

internal sealed record RewindChoice(long Turn, string Checkpoint, string? Steer, string[] Modes, string Preview, string BlockedReason, bool Pending)
{
    internal bool Blocked => BlockedReason.Length > 0;
    public bool Equals(RewindChoice? other) => other != null && Turn == other.Turn && Checkpoint == other.Checkpoint &&
        Steer == other.Steer && Preview == other.Preview && BlockedReason == other.BlockedReason && Pending == other.Pending &&
        Modes.AsSpan().SequenceEqual(other.Modes);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Turn);
        hash.Add(Checkpoint);
        hash.Add(Steer);
        hash.Add(Preview);
        hash.Add(BlockedReason);
        hash.Add(Pending);
        foreach (string mode in Modes) hash.Add(mode);
        return hash.ToHashCode();
    }
}
internal sealed record ForkChoice(long Turn, string? Checkpoint, bool Blocked);

internal sealed partial class ConversationLog
{
    internal string? LastPromptCheckpoint => timeline.LastPromptCheckpoint;

    private static readonly JsonNode RelayControls = ReadRelayControls();
    private static JsonNode ReadRelayControls()
    {
        using var input = typeof(ConversationLog).Assembly.GetManifestResourceStream("Tcode.RelayTurns")!;
        return JsonNode.Parse(input)!;
    }

    private (int Index, JsonNode Event)? LeftSession(int first)
    {
        for (int i = first; i < timeline.Turns.Count; i++)
            if (timeline.Turns[i].Relay is { } relay &&
                (relay["left"] != null || relay["moved_from"] != null || Get(relay, "from_provider") != Get(relay, "to_provider") ||
                 (bool?)RelayControls[Get(relay, "from_provider")]?["relayed"] != true))
                return (i, relay);
        return null;
    }

    internal RewindChoice? RewindFor(string key, JsonNode? status)
    {
        if (status?["rewind"] is not { } control || !byKey.TryGetValue(key, out var entry)) return null;
        bool steer = entry.Kind == "steer_accepted";
        if (!steer && entry.Kind != "user_message") return null;
        int index = entry.Turn;
        long turn = snapshotOffset + index;
        var meta = timeline.Turns[index];
        var left = LeftSession(index);
        string? checkpoint = meta.Checkpoint;
        string? steerId = null;
        string[] modes;
        string preview = Get(control, "preview");
        if (left is { } previous)
        {
            if (steer || previous.Event["left"] is not { } prior) return null;
            if (previous.Index == index) checkpoint = Get(prior, "id");
            else if ((bool?)RelayControls[Get(previous.Event, "from_provider")]?[turn == 0 ? "rewindFirst" : "rewind"] != true) return null;
            modes = ["conversation"];
            preview = "none";
        }
        else
        {
            if (steer)
            {
                steerId = Get(entry.Data, "request_id");
                checkpoint = meta.SteerCheckpoints.GetValueOrDefault(steerId);
                if ((bool?)control["steer_targets"] != true) return null;
            }
            modes = (control["modes"] as JsonArray ?? []).Select(m => m?.ToString() ?? "")
                .Where(mode => (!steer || mode == "conversation") && (turn > 0 || steer || (bool?)control["first_turn_conversation"] == true || mode == "files")).ToArray();
        }
        if (string.IsNullOrEmpty(checkpoint) || modes.Length == 0) return null;
        var pending = control["pending"];
        bool inProgress = Get(pending, "checkpoint_id") == checkpoint && (bool?)pending?["undo"] != true;
        return new(turn, checkpoint, steerId, modes, preview, Get(control, "blocked"), inProgress);
    }

    internal (int Turns, long? StartedAt, JsonNode? Return) RewindDetails(string key)
    {
        var entry = byKey[key];
        int first = entry.Turn;
        bool steer = entry.Kind == "steer_accepted";
        int count = timeline.Entries.Where(item => item.Kind == "user_message" &&
            item.Turn >= first + (steer ? 1 : 0)).Select(item => item.Turn).Distinct().Count();
        return (count, timeline.Turns[first].StartedAt, LeftSession(first)?.Event);
    }

    internal ForkChoice? ForkFor(string key, JsonNode? status)
    {
        if (status?["fork_at"] is not { } control || !byKey.TryGetValue(key, out var entry)) return null;
        int index = entry.Turn;
        var meta = timeline.Turns[index];
        if (meta.Status == null || lastAnswers[index] != key || (long?)status?["running_turn"]?["turn"] == snapshotOffset + index) return null;
        var left = LeftSession(index + 1);
        if (left is { } previous)
        {
            if (previous.Event["left"] == null || (bool?)RelayControls[Get(previous.Event, "from_provider")]?["fork"] != true) return null;
            if (previous.Index != index + 1 && timeline.Turns[index + 1].Checkpoint == null) return null;
        }
        else
        {
            if ((bool?)control["left_only"] == true) return null;
            if (index + 1 < timeline.Turns.Count && timeline.Turns[index + 1].Checkpoint == null &&
                (index + 2 < timeline.Turns.Count || prompts[index + 1])) return null;
        }
        return new(snapshotOffset + index, meta.Checkpoint, (bool?)control["blocked"] == true);
    }
}
