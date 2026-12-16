using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private readonly Dictionary<HostCall, IndexView> indexes = new(ReferenceEqualityComparer.Instance);
    private readonly Dictionary<HostCall, JsonObject> projections = new(ReferenceEqualityComparer.Instance);
    private readonly HashSet<HostCall> subscriptions = new(ReferenceEqualityComparer.Instance);
    private readonly Dictionary<string, int> watchers = [];
    private IReadOnlySet<string>? changedRows;

    private void Subscribed(HostCall call)
    {
        if (call.Type is "index" or "space_index" or "session_status" or "session_plan")
            subscriptions.Add(call);
        if (call.Type is not ("session_events" or "session_status" or "session_plan")) return;
        int count = watchers.GetValueOrDefault(call.SessionId);
        watchers[call.SessionId] = count + 1;
        if (count == 0 && sessions.ContainsKey(call.SessionId)) InvalidateIndex(new HashSet<string> { call.SessionId });
    }

    private void Unsubscribed(HostCall call)
    {
        indexes.Remove(call);
        projections.Remove(call);
        subscriptions.Remove(call);
        if (call.Type is not ("session_events" or "session_status" or "session_plan")) return;
        if (!watchers.Remove(call.SessionId, out var count)) return;
        if (count > 1) watchers[call.SessionId] = count - 1;
        else if (sessions.TryGetValue(call.SessionId, out var r) && Alive(r)) Signal(r);
    }

    private bool Watched(Resident r) => watchers.ContainsKey(r.Id);

    private JsonObject? Projection(HostCall call, JsonObject snapshot, string kind)
    {
        if (!subscriptions.Contains(call)) return Wire.Tag(kind, snapshot);
        if (projections.TryGetValue(call, out var prior))
        {
            if (JsonNode.DeepEquals(prior, snapshot)) return null;
            if (call.Type == "session_status")
            {
                prior["usage"] = snapshot["usage"]?.DeepClone();
                prior["context_window"] = snapshot["context_window"]?.DeepClone();
                if (JsonNode.DeepEquals(prior, snapshot))
                    return Wire.Tag("session_usage_changed", new JsonObject
                    {
                        ["usage"] = prior["usage"]?.DeepClone(), ["context_window"] = prior["context_window"]?.DeepClone()
                    });
            }
        }
        projections[call] = Copy(snapshot);
        return Wire.Tag(kind, snapshot);
    }

    private void InvalidateIndex(IReadOnlySet<string>? changed = null)
    {
        var outer = changedRows;
        changedRows = changed;
        try
        {
            host.Invalidate("index");
            host.Invalidate("space_index");
        }
        finally { changedRows = outer; }
    }

    private sealed class IndexView
    {
        internal Dictionary<string, JsonObject> Projects { get; } = [];
        internal Dictionary<string, JsonObject> Sessions { get; } = [];
        internal Dictionary<string, JsonObject> Activity { get; } = [];
        internal HashSet<string> Outside { get; } = [];
        internal JsonObject Summary { get; } = new();

        internal JsonObject Baseline(bool summaryOnly = false)
        {
            var result = Copy(Summary);
            var activity = new JsonObject();
            foreach (var (id, item) in Activity)
                if (!Outside.Contains(id)) activity[id] = item.DeepClone();
            result["activity"] = activity;
            if (!summaryOnly)
            {
                result["projects"] = CloneRows(Projects.Values);
                result["sessions"] = CloneRows(Sessions.Values.Where(row => !Outside.Contains(row.Required("id")))
                    .OrderByDescending(r => Int(r["updated_at"])));
            }
            return result;
        }
    }

    private bool Listed(Resident r, HostPeer peer)
        => !Archived(r) && Visible(r, peer) && (!r.Draft || !string.IsNullOrWhiteSpace((string?)r.Meta["draft_text"])
            || Watched(r) || r.Queue.Count != 0 || r.Preparing);

    private IndexView ReadIndex(HostPeer peer)
    {
        var view = new IndexView();
        var archived = new JsonObject();
        var settled = new JsonObject();
        var outside = new JsonObject();
        foreach (var (id, project) in host.Projects)
            if (peer.AllowsProject(id)) view.Projects[id] = Copy(project);
        foreach (var r in sessions.Values)
        {
            if (host.Sessions.GetValueOrDefault(r.Id) != r.State || !Visible(r, peer)) continue;
            string? project = r.State.ProjectId;
            if (Archived(r))
            {
                if (project != null) archived[project] = 1 + (Int(archived[project]) ?? 0);
                continue;
            }
            if (!Listed(r, peer)) continue;
            view.Sessions.Add(r.Id, Copy(r.Meta));
            view.Activity.Add(r.Id, Activity(r));
            if (project != null && Settled(r.Meta) && Roster(r))
                settled[project] = 1 + (Int(settled[project]) ?? 0);
            if (!Settled(Lead(r).Meta)) continue;
            view.Outside.Add(r.Id);
            if (project != null) outside[project] = Math.Max(Int(outside[project]) ?? 0, Int(r.Meta["updated_at"]) ?? 0);
        }
        view.Summary["archived_counts"] = archived;
        view.Summary["settled_counts"] = settled;
        view.Summary["title_generating"] = peer.SpaceId == null ? Strings(titles.Keys.Order(StringComparer.Ordinal)) : new JsonArray();
        view.Summary["outside_updated_at"] = outside;
        view.Summary["archived_revision"] = Revision(peer);
        view.Summary["worktree_shared"] = Shared(view.Sessions.Keys.Where(id => !view.Outside.Contains(id)).Select(id => sessions[id]), peer);
        return view;
    }

    private JsonObject? Index(HostCall call)
    {
        var peer = call.Peer;
        if (call.Type == "space_index")
        {
            string spaceId = call.Args.Required("space_id");
            if (peer.SpaceId != null && peer.SpaceId != spaceId)
                throw new ProtocolException("out_of_scope", "This space is outside the connection's scope.");
            peer = host.Remote?.GetSpacePeer(spaceId) ?? throw new ProtocolException("unknown_space", "This space no longer exists.");
        }
        if (indexes.TryGetValue(call, out var previous))
        {
            void Send(JsonObject message) => host.Publish(call.Type, message, sub => ReferenceEquals(sub, call));
            if (changedRows != null && UpdateRows(previous, peer, changedRows, Send)) return null;
            var next = ReadIndex(peer);
            indexes[call] = next;
            Changes(previous, next, Send);
            return null;
        }
        var view = ReadIndex(peer);
        if (subscriptions.Contains(call)) indexes[call] = view;
        var result = view.Baseline();
        if (call.KnownIndex != null && IndexFingerprint.Compute(result) == call.KnownIndex)
            return Wire.Tag("index_unchanged", new JsonObject { ["fingerprint"] = call.KnownIndex, ["archived_revision"] = Revision(peer) });
        return Wire.Tag("index_snapshot", result);
    }

    private bool UpdateRows(IndexView previous, HostPeer peer, IReadOnlySet<string> ids, Action<JsonObject> send)
    {
        if (Int(previous.Summary["archived_revision"]) != Revision(peer)) return false;
        foreach (string id in ids)
        {
            if (!sessions.TryGetValue(id, out var r)) return false;
            bool listed = Listed(r, peer);
            if (previous.Sessions.TryGetValue(id, out var row) != listed) return false;
            if (!listed || JsonNode.DeepEquals(row, r.Meta)) continue;
            if (previous.Outside.Contains(id) || Settled(row!) != Settled(r.Meta)) return false;
            foreach (string name in new[] { "parent_session_id", "project_id", "cwd", "worktree", "other_worktrees" })
                if (!JsonNode.DeepEquals(row![name], r.Meta[name])) return false;
        }
        var upserts = new JsonObject();
        foreach (string id in ids)
        {
            if (!previous.Sessions.TryGetValue(id, out var row)) continue;
            var r = sessions[id];
            if (!JsonNode.DeepEquals(row, r.Meta))
            {
                previous.Sessions[id] = Copy(r.Meta);
                send(Wire.Tag("index_upsert_session", r.Meta));
            }
            var activity = Activity(r);
            if (JsonNode.DeepEquals(previous.Activity[id], activity)) continue;
            previous.Activity[id] = activity;
            upserts[id] = activity.DeepClone();
        }
        PublishActivity(upserts, [], send);
        return true;
    }

    private static void Changes(IndexView old, IndexView next, Action<JsonObject> send)
    {
        foreach (var (id, project) in next.Projects)
            if (!JsonNode.DeepEquals(project, old.Projects.GetValueOrDefault(id)))
                send(Wire.Tag("index_upsert_project", project));
        foreach (var (id, meta) in next.Sessions)
            if (!JsonNode.DeepEquals(meta, old.Sessions.GetValueOrDefault(id)))
                send(Wire.Tag("index_upsert_session", meta));
        foreach (string id in old.Projects.Keys.Except(next.Projects.Keys))
            send(Wire.Tag("index_remove_project", new JsonObject { ["project_id"] = id }));
        foreach (string id in old.Sessions.Keys.Except(next.Sessions.Keys))
            send(Wire.Tag("index_remove_session", new JsonObject { ["session_id"] = id }));
        var upserts = new JsonObject();
        foreach (var (id, item) in next.Activity)
            if (!JsonNode.DeepEquals(old.Activity.GetValueOrDefault(id), item))
                upserts[id] = item.DeepClone();
        PublishActivity(upserts, Strings(old.Activity.Keys.Except(next.Activity.Keys)), send);
        if (!JsonNode.DeepEquals(next.Summary, old.Summary))
            send(Wire.Tag("index_summary_replaced", next.Baseline(summaryOnly: true)));
    }

    private static void PublishActivity(JsonObject upserts, JsonArray removed, Action<JsonObject> send)
    {
        if (upserts.Count != 0 || removed.Count != 0)
            send(Wire.Tag("index_activities_changed", new JsonObject { ["upserts"] = upserts, ["removed"] = removed }));
    }
}
