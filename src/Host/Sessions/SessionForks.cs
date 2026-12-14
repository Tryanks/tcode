using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private void RegisterBranches()
    {
        host.Command("fork_thread", Fork);
        host.Command("open_rewound_branch", ReopenBranch);
        host.Command("preview_rewind", PreviewRewind);
        host.Command("rewind_turn", StartRewind);
        host.Command("undo_rewind", StartRewind);
    }

    private static ProtocolException CannotFork() => new("fork_unavailable", "This thread cannot be forked through that turn now.");
    private static ProtocolException CannotRewind() => new("rewind_unavailable", "This message cannot be rewound to now.");

    private bool LeftSession(SessionTurn turn)
        => turn.Relay is { } relay && (relay["left"] != null || relay["moved_from"] != null ||
            (string?)relay["from_provider"] != (string?)relay["to_provider"] ||
            !Flag(Caps(relay.Required("from_provider"))["relayed_history"]));

    private JsonObject? ForkStatus(Resident r)
    {
        if (r.Mirror) return null;
        bool own = Flag(Caps(r.Provider)["fork_at"]) && (r.Meta["resume_cursor"] != null || Flag(r.Meta["handoff_due"])) &&
            (r.Meta["pending_fork"] is not JsonObject fork || fork["branch"] == null);
        return own || r.History.Turns.Any(LeftSession)
            ? new JsonObject { ["blocked"] = r.PendingRewind != null, ["left_only"] = !own } : null;
    }

    private JsonObject Fork(HostCall call)
    {
        var r = Thread(call.Args.Required("id"));
        RequireVisible(r, call.Peer);
        if (r.Mirror || r.PendingRewind != null) throw CannotFork();
        var turns = r.History.Turns;
        int bound = r.State.Records.Count;
        JsonObject? backend = null;
        JsonNode point = r.Meta["pending_fork"]?.DeepClone() ?? "tail";
        if (call.Args["at"] is JsonObject at)
        {
            var status = ForkStatus(r) ?? throw CannotFork();
            long number = RequiredInt(at, "turn");
            if (number < 0 || number >= turns.Count) throw CannotFork();
            var selected = turns[(int)number];
            if (selected.Running || selected.Status == null || selected.Checkpoint != (string?)at["checkpoint_id"]) throw CannotFork();
            int next = (int)number + 1;
            backend = turns.Skip(next).FirstOrDefault(LeftSession)?.Relay;
            if (backend != null)
            {
                if (backend["left"] == null || !Flag(Caps(backend.Required("from_provider"))["fork_at"])) throw CannotFork();
            }
            else if (Flag(status["left_only"])) throw CannotFork();
            if (next < turns.Count && LeftSession(turns[next]))
            {
                bound = turns[next].StartRow;
                point = "tail";
            }
            else if (next < turns.Count && turns[next].Checkpoint is { } checkpoint)
            {
                point = new JsonObject { ["before"] = new JsonObject { ["checkpoint_id"] = checkpoint } };
                bound = turns[next].StartRow;
                if (r.History.Entries.FirstOrDefault(e => e.Turn == next)?.Kind == "rewind_completed") bound++;
            }
            else if (backend != null || r.Turn || turns.Count > next + 1 || r.History.Entries.Any(e => e.Turn == next &&
                (e.Kind is "user_message" or "steer_requested" || (string?)e.Content["later_history"] == "hidden_until_next_send")))
                throw CannotFork();
        }
        else
        {
            if (!Flag(Caps(r.Provider)["supports_fork"]))
                throw new ProtocolException("fork_unavailable", "This provider does not support conversation forks.");
            if (r.Meta["resume_cursor"] == null && !Flag(r.Meta["handoff_due"]))
                throw new ProtocolException("fork_unavailable", "This conversation is empty and cannot be forked.");
            if (r.Turn) throw new ProtocolException("fork_unavailable", "Wait for the running turn to finish before forking.");
        }
        return MakeFork(r, point, bound, backend, null);
    }

    private JsonObject ReopenBranch(HostCall call)
    {
        var r = Writable(call);
        long index = RequiredInt(call.Args, "turn");
        string checkpoint = call.Args.Required("checkpoint_id");
        var divider = r.History.Entries.FirstOrDefault(e => e.Turn == index && e.Kind == "rewind_completed" &&
            (string?)e.Content["checkpoint_id"] == checkpoint && e.UndoToken == null && e.Branch != null);
        if (divider?.Branch is not { } token) throw CannotRewind();
        var other = All().FirstOrDefault(thread => (string?)thread.Meta["fork_origin"]?["branch"] == token);
        if (other != null)
        {
            RequireVisible(other, call.Peer);
            return Wire.Tag("session_id", other.Id);
        }
        var point = new JsonObject { ["branch"] = new JsonObject { ["token"] = token } };
        return MakeFork(r, point, divider.Row, null, token);
    }

    private static void UsePriorBackend(JsonObject m, JsonObject relay)
    {
        var left = relay["left"]!.AsObject();
        m["provider"] = relay.Required("from_provider");
        m["model"] = relay["from_model"]?.DeepClone();
        m["option_selections"] = left["options"]?.DeepClone() ?? new JsonArray();
        Put(m, "profile_id", left["profile"]);
        Put(m, "acp_agent_id", left["acp_agent"]);
        Put(m, "resume_cursor", left["resume"]);
        foreach (var field in new[] { "pending_fork", "session_transfer_from", "pending_relay" }) m.Remove(field);
    }

    private JsonObject MakeFork(Resident source, JsonNode point, int bound, JsonObject? backend, string? branch)
    {
        var session = NewSession(source.State.ProjectId ?? "", source.State.Cwd, source.Provider);
        var m = session.Meta;
        foreach (var field in new[] { "project_id", "model", "profile_id", "acp_agent_id", "option_selections",
            "resume_cursor", "session_transfer_from", "pending_relay" })
            Put(m, field, source.Meta[field]);
        m["title"] = $"{source.Meta["title"]} (fork)";
        if (backend != null) UsePriorBackend(m, backend);
        if (Flag(Caps(m.Required("provider"))["relayed_history"]))
        {
            m["resume_cursor"] = null;
            m.Remove("session_transfer_from");
            m["handoff_due"] = true;
        }
        else m["pending_fork"] = point;
        var origin = new JsonObject { ["thread_id"] = source.Id, ["title"] = source.Meta["title"]?.DeepClone() };
        Put(origin, "branch", branch);
        m["fork_origin"] = origin;
        foreach (var row in source.State.Records.Take(bound)) session.Records.Add(Copy(row));
        SeedCommands(session);
        var r = Install(session);
        host.Append(session, new(branch == null ? AgentKind.CheckpointsCleared : AgentKind.RewindUndoClosed, new()));
        host.Git?.Refresh(r.State);
        Signal(r);
        return Wire.Tag("session_id", r.Id);
    }
}
