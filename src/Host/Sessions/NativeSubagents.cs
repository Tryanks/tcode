using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private readonly Dictionary<(string Thread, string Item), Resident> streams = [];

    private Resident Mirror(Resident owner, Resident parent, string id, JsonObject? details)
    {
        var existing = Family(owner).FirstOrDefault(r => r.Mirror && (string?)r.Meta["native_subagent"] == id);
        if (existing == null)
        {
            var session = NewSession(parent.State.ProjectId ?? "", parent.State.Cwd, parent.Provider);
            foreach (var key in new[] { "project_id", "model", "profile_id", "acp_agent_id", "option_selections" })
                Put(session.Meta, key, parent.Meta[key]);
            session.Meta["parent_session_id"] = parent.Id;
            session.Meta["native_subagent"] = id;
            session.Meta["title"] = "subagent";
            SeedCommands(session);
            existing = Install(session);
        }
        if (details == null) return existing;
        if (Parent(existing) != parent && !Family(existing).Contains(parent))
        {
            existing.Meta["parent_session_id"] = parent.Id;
            Reparent(existing, parent.Id);
        }
        var m = existing.Meta;
        if ((string?)m["title"] == "subagent")
        {
            var first = ((string?)details["description"] ?? "").Split('\n')[0].Trim();
            m["title"] = $"{(string?)details["agent_type"] ?? "subagent"}: {first}";
        }
        if (details["model"] != null) Put(m, "model", details["model"]);
        if (details["effort"] != null) Select(ArrayAt(m, "option_selections"), "reasoningEffort", details["effort"]);
        string status = (string?)details["status"] switch
        {
            "in_progress" => "in_progress",
            "failed" or "declined" => "failed",
            "interrupted" => "interrupted",
            _ => "completed"
        };
        SyncMirror(existing, status);
        if (status != "in_progress")
        {
            CheckSettlement(owner);
            Wake(owner);
        }
        return existing;
    }

    private void SyncMirror(Resident mirror, string status)
    {
        bool running = status == "in_progress";
        mirror.MirrorReported = true;
        mirror.Turn = running;
        if (running == mirror.History.Running)
        {
            Signal(mirror);
            return;
        }
        var fields = new JsonObject { ["turn_id"] = mirror.Meta["native_subagent"]?.DeepClone() };
        if (!running)
        {
            fields["status"] = status;
            fields["usage"] = null;
        }
        host.Append(mirror.State, new(running ? AgentKind.TurnStarted : AgentKind.TurnCompleted, fields));
    }

    private bool RouteMirror(Resident owner, AgentEvent message)
    {
        var data = message.Fields;
        if (message.Kind == AgentKind.Delta)
        {
            if (!streams.TryGetValue((owner.Id, data.Required("item_id")), out var target) || !Alive(target)) return false;
            host.Append(target.State, message);
            return true;
        }
        if (message.Kind is not (AgentKind.ItemStarted or AgentKind.ItemUpdated or AgentKind.ItemCompleted
            or AgentKind.ItemBackgrounded or AgentKind.SessionMoved)) return false;
        var destination = owner;
        if ((string?)data["parent_item_id"] is { } parent)
        {
            destination = Mirror(owner, owner, parent, null);
            var nested = Copy(data);
            nested.Remove("parent_item_id");
            if (message.Kind == AgentKind.SessionMoved) destination.Meta["cwd"] = data.Required("to");
            else if (message.Kind != AgentKind.ItemBackgrounded)
            {
                if (!destination.MirrorReported && destination.History.Turns.Count == 0) SyncMirror(destination, "in_progress");
                var key = (owner.Id, data.Required("id"));
                if (message.Kind == AgentKind.ItemCompleted) streams.Remove(key);
                else streams[key] = destination;
            }
            host.Append(destination.State, new(message.Kind, nested));
        }
        if (data["content"] is JsonObject content && (string?)content["kind"] == "subagent")
            Mirror(owner, destination, data.Required("id"), content);
        return destination != owner;
    }

    private void CloseMirrors(Resident r)
    {
        foreach (var key in streams.Keys.Where(k => k.Thread == r.Id).ToArray()) streams.Remove(key);
        foreach (var mirror in Family(r).Where(s => s.Mirror && s.History.Running).ToArray())
            SyncMirror(mirror, "interrupted");
    }
}
