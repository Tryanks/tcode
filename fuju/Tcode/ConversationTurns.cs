using System.Text.Json.Nodes;

namespace Tcode;

internal sealed record RewindChoice(long Turn, string Checkpoint, string? Steer, string[] Modes, string Preview, bool Blocked, bool Pending)
{
    public bool Equals(RewindChoice? other) => other != null && Turn == other.Turn && Checkpoint == other.Checkpoint &&
        Steer == other.Steer && Preview == other.Preview && Blocked == other.Blocked && Pending == other.Pending &&
        Modes.AsSpan().SequenceEqual(other.Modes);

    public override int GetHashCode()
    {
        var hash = new HashCode();
        hash.Add(Turn);
        hash.Add(Checkpoint);
        hash.Add(Steer);
        hash.Add(Preview);
        hash.Add(Blocked);
        hash.Add(Pending);
        foreach (string mode in Modes) hash.Add(mode);
        return hash.ToHashCode();
    }
}
internal sealed record ForkChoice(long Turn, string? Checkpoint, bool Blocked);

internal sealed partial class ConversationLog
{
    private sealed record ActionTurn(string? ProviderCheckpoint = null, string? LastAnswer = null, bool HasPrompt = false, bool Completed = false, JsonNode? Relay = null);
    private readonly SortedList<int, ActionTurn> turns = [];
    private long snapshotOffset;
    private static readonly JsonNode RelayControls = ReadRelayControls();
    private static JsonNode ReadRelayControls()
    {
        using var input = typeof(ConversationLog).Assembly.GetManifestResourceStream("Tcode.RelayTurns")!;
        return JsonNode.Parse(input)!;
    }

    private void EnsureTurn(int start) => turns.TryAdd(start, new());
    private int TurnOf(int position)
    {
        int lower = 0, upper = turns.Count;
        while (lower < upper)
        {
            int mid = lower + (upper - lower) / 2;
            if (turns.Keys[mid] <= position) lower = mid + 1;
            else upper = mid;
        }
        return lower - 1;
    }

    private (int Index, JsonNode Event)? LeftSession(int first)
    {
        for (int i = first; i < turns.Count; i++)
            if (turns.Values[i].Relay is { } relay &&
                (relay["left"] != null || relay["moved_from"] != null || Get(relay, "from_provider") != Get(relay, "to_provider") ||
                 (bool?)RelayControls[Get(relay, "from_provider")]?["relayed"] != true))
                return (i, relay);
        return null;
    }

    internal RewindChoice? RewindFor(string key, JsonNode? status)
    {
        if (status?["rewind"] is not { } control || !positions.TryGetValue(key, out var row)) return null;
        var entry = entries[row];
        bool steer = entry.Kind == "steer_accepted";
        if (!steer && !prompts.ContainsKey(entry.Position)) return null;
        int index = TurnOf(entry.Position);
        if (index < 0) return null;
        long turn = snapshotOffset + index;
        var meta = turns.Values[index];
        var left = LeftSession(index);
        string? checkpoint = meta.ProviderCheckpoint;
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
                checkpoint = checkpoints.FirstOrDefault(mark => mark.Value == entry.Position).Key;
                if ((bool?)control["steer_targets"] != true) return null;
            }
            modes = (control["modes"] as JsonArray ?? []).Select(m => m?.ToString() ?? "")
                .Where(mode => (!steer || mode == "conversation") && (turn > 0 || steer || (bool?)control["first_turn_conversation"] == true || mode == "files")).ToArray();
        }
        if (string.IsNullOrEmpty(checkpoint) || modes.Length == 0) return null;
        var pending = control["pending"];
        bool inProgress = Get(pending, "checkpoint_id") == checkpoint && (bool?)pending?["undo"] != true;
        return new(turn, checkpoint, steerId, modes, preview, control["blocked"] != null, inProgress);
    }

    internal ForkChoice? ForkFor(string key, JsonNode? status)
    {
        if (status?["fork_at"] is not { } control || !positions.TryGetValue(key, out var row)) return null;
        var entry = entries[row];
        int index = TurnOf(entry.Position);
        if (index < 0) return null;
        var meta = turns.Values[index];
        if (!meta.Completed || meta.LastAnswer != key || (long?)status?["running_turn"]?["turn"] == snapshotOffset + index) return null;
        var left = LeftSession(index + 1);
        if (left is { } previous)
        {
            if (previous.Event["left"] == null || (bool?)RelayControls[Get(previous.Event, "from_provider")]?["fork"] != true) return null;
            if (previous.Index != index + 1 && turns.Values[index + 1].ProviderCheckpoint == null) return null;
        }
        else
        {
            if ((bool?)control["left_only"] == true) return null;
            if (index + 1 < turns.Count && turns.Values[index + 1] is { ProviderCheckpoint: null } next &&
                (index + 2 < turns.Count || next.HasPrompt)) return null;
        }
        return new(snapshotOffset + index, meta.ProviderCheckpoint, (bool?)control["blocked"] == true);
    }
}
