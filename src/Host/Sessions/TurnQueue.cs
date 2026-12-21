using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private JsonObject NewMessage(Resident r, string text, string origin, JsonArray attachments,
        string? space, long? due = null, string? deliveryKey = null, JsonObject? author = null)
    {
        long next = Int(r.Extras["next_queue_id"]) ?? Math.Max(1, (Rows(r.Queue).Select(q => Int(q["id"])).Max() ?? 0) + 1);
        r.Extras["next_queue_id"] = checked(next + 1);
        var q = new JsonObject
        {
            ["id"] = next, ["text"] = text, ["origin"] = origin, ["attachments"] = attachments.DeepClone()
        };
        Put(q, "space", space ?? (origin == "human" ? null : (string?)r.Extras["turn_space"]));
        Put(q, "due", due);
        Put(q, "delivery_key", deliveryKey);
        Put(q, "author", author);
        var selections = r.Meta["option_selections"];
        var effort = Flag(Caps(r.Provider)["per_turn_effort"]) ? Value(selections, "reasoningEffort") : null;
        q["options"] = new JsonObject { ["effort"] = effort?.DeepClone() };
        if (r.Binding is { } binding && Window(Value(selections, "contextWindow")) is { } selected &&
            Window(Value(binding.Options, "contextWindow")) != selected)
            q["context_window_changed"] = selected;
        return q;
    }

    private static bool WorktreeDraft(Resident r) => r.Draft && r.Meta["worktree"] == null &&
        (string?)r.Extras["workspace"]?["kind"] == "new_worktree";

    private void Enqueue(Resident r, JsonObject q)
    {
        if (!WorktreeDraft(r)) CommitDraft(r);
        Reactivate(r, q.Required("origin"));
        if ((string?)q["origin"] == "human") r.Meta.Remove("pull_request_watches_paused");
        if ((r.Held || q["relay_transcript"] != null) && q["due"] == null && (string?)q["origin"] == "human")
        {
            r.Queue.Insert(0, q);
            r.Held = false;
        }
        else r.Queue.Add(q);
        r.StartFailed = false;
        Signal(r);
        Wake(r);
    }

    private async Task Submit(Resident r, JsonObject q, bool steer)
    {
        if (!steer || !r.Turn || r.Process == null || r.PendingRewind != null ||
            !Allowed(r, (string?)q["space"]) || (string?)r.Extras["turn_space"] != (string?)q["space"])
        {
            Enqueue(r, q);
            return;
        }
        if (r.History.Retry != null || !Flag(Caps(r.Provider)["supports_steering"]))
        {
            Enqueue(r, q);
            host.Notify("error", Wire.Tag("steer_unsupported", new JsonObject { ["agent"] = ProviderLabel(r.Provider) }), r.Id);
            return;
        }
        Reactivate(r, q.Required("origin"));
        string request = "local-steer-" + ((string?)q["delivery_key"] ?? Id());
        r.Steers[request] = q;
        host.Append(r.State, new(AgentKind.SteerRequested, new()
        {
            ["request_id"] = request, ["text"] = q["text"]?.DeepClone(), ["attachments"] = AttachmentPaths(q)
        }), q["origin"], q["author"] as JsonObject);
        try
        {
            await r.Process.SendAsync(new(SessionVerb.Steer, new()
            {
                ["request_id"] = request, ["text"] = NativeSkill(r, (string?)q["text"] ?? ""),
                ["attachments"] = q["attachments"]?.DeepClone() ?? new JsonArray()
            }), host.Stopping);
        }
        catch (Exception e) when (Alive(r))
        {
            ResolveSteer(r, request, false);
            host.Notify("error", Wire.Tag("external", e.Message), r.Id);
            return;
        }
        if (Alive(r)) BackgroundAwaited(r);
    }

    private void ResolveSteer(Resident r, string id, bool accepted)
    {
        var decision = new AgentEvent(accepted ? AgentKind.SteerAccepted : AgentKind.SteerRejected,
            new() { ["request_id"] = id });
        if (!r.Steers.Remove(id, out var saved) || saved is not JsonObject item)
        {
            if (r.History.Last(id) is { Kind: "steer_requested", Accepted: false } pending)
                host.Append(r.State, decision, pending.Origin, pending.Author);
            return;
        }
        if (!accepted && !Flag(item["discard_if_rejected"])) r.Queue.Add(item);
        if (accepted)
        {
            AcknowledgeDelivery(r, item);
            if (!ControlWake((string?)item["text"] ?? "")) r.Extras.Remove("turn_woken_by_control");
        }
        host.Append(r.State, decision, item["origin"], item["author"] as JsonObject);
        if (!accepted && !r.Turn && r.Retiring == null && Alive(r)) Wake(r);
    }

    private void RequeueSteers(Resident r)
    {
        foreach (string id in r.Steers.Select(x => x.Key).ToArray()) ResolveSteer(r, id, false);
    }

    private async Task<JsonObject> EditQueue(HostCall call)
    {
        var r = Writable(call);
        long id = RequiredInt(call.Args, "id");
        JsonObject Find(long key) => Rows(r.Queue).FirstOrDefault(q => Int(q["id"]) == key)
            ?? throw Uneditable();
        static ProtocolException Uneditable() => new("unknown_queued_message", "This message is no longer editable in the queue.");
        var item = Find(id);
        if (item == r.Delivery || item["watch_key"] != null) throw Uneditable();
        if (call.Peer.SpaceId != null && call.Peer.SpaceId != (string?)item["space"])
            throw new ProtocolException("out_of_scope", "This message belongs to another space.");
        switch (call.Type)
        {
            case "move_queued":
                var before = Int(call.Args["before"]) is { } to ? Find(to) : null;
                if (item == before) break;
                r.Queue.Remove(item);
                if (before == null) r.Queue.Add(item);
                else r.Queue.Insert(r.Queue.IndexOf(before), item);
                break;
            case "steer_queued":
                ValidateTarget(r, false);
                ValidateSelection(r);
                if (!Allowed(r, (string?)item["space"]))
                    throw new ProtocolException("out_of_scope", "The shared space no longer allows this message.");
                r.Queue.Remove(item);
                item.Remove("due");
                await Submit(r, item, true);
                break;
            case "drop_queued":
                r.Queue.Remove(item);
                AcknowledgeReports(r, item);
                if (r.Queue.Count == 0) r.Held = false;
                CheckSettlement(r);
                break;
        }
        Signal(r);
        return Wire.Unit();
    }

    private void AcceptDelivery(Resident r, long id)
    {
        if (r.Delivery is not { } q || id != Int(q["id"]) || !r.Queue.Remove(q)) return;
        r.Delivery = null;
        r.Turn = true;
        r.IdleUntil = null;
        var text = (string?)q["text"] ?? "";
        Put(r.Extras, "turn_woken_by_control", (string?)q["origin"] == "agent" && ControlWake(text) ? true : null);
        string itemId = "local-user-" + ((string?)q["delivery_key"] ?? Id());
        host.Append(r.State, new(AgentKind.ItemCompleted, new()
        {
            ["id"] = itemId,
            ["content"] = new JsonObject
            {
                ["kind"] = "user_message", ["text"] = text, ["attachments"] = AttachmentPaths(q)
            }
        }), q["origin"], q["author"] as JsonObject);
        AcknowledgeDelivery(r, q);
        if (Flag(q["kept_settings"])) host.Append(r.State, new(AgentKind.SettingsKept, new()));
        else if (q["context_window_changed"] is { } window)
            host.Append(r.State, new(AgentKind.ContextWindowChanged, new() { ["window"] = window.DeepClone() }));
        RequestTitle(r, text, q["attachments"] as JsonArray);
    }

    private void AcknowledgeDelivery(Resident r, JsonObject q)
    {
        AcknowledgeReports(r, q);
        if (q["watch_key"] is JsonObject key && q["wake_id"] is { } wake)
            host.Git?.AcknowledgeWake(r.State, wake.ToString(), key, q.Required("text"));
    }

    public Task SendWakeAsync(SessionState session, string id, string text, JsonObject key, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        var r = Thread(session.Id);
        if (r.State != session || Settled(r.Meta) || Flag(r.Meta["pull_request_watches_paused"]) ||
            Rows(r.Queue).Concat(r.Steers.Select(p => p.Value).OfType<JsonObject>())
                .Any(q => (string?)q["wake_id"] == id && JsonNode.DeepEquals(key, q["watch_key"])))
            return Task.CompletedTask;
        ValidateTarget(r, false);
        var q = NewMessage(r, text, "server", [], null, deliveryKey: id);
        q["wake_id"] = id;
        q["watch_key"] = key.DeepClone();
        return Submit(r, q, r.Turn && r.History.Retry == null && Flag(Caps(r.Provider)["supports_steering"]));
    }

    public Task SendAgentAsync(SessionState session, string text, string? spaceId, CancellationToken cancel)
    {
        if (!ControlWake(text) && !text.StartsWith("[orchestrate] thread ", StringComparison.Ordinal))
            return SendAutomatedAsync(session, new HostPeer("agent", SpaceId: spaceId), text, "agent", "queue", [], cancel);
        cancel.ThrowIfCancellationRequested();
        var lead = Thread(session.Id);
        ValidateTarget(lead, false);
        Callback(lead, text, null, spaceId);
        return Task.CompletedTask;
    }

    public Task SendAutomatedAsync(SessionState target, HostPeer peer, string text, string origin,
        JsonNode mode, JsonArray attachments, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        var r = Thread(target.Id);
        ValidateTarget(r, false);
        ValidateSelection(r);
        if (origin is not ("human" or "agent" or "server"))
            throw new ProtocolException("decode_error", "Unknown message origin.");
        bool steer = mode is JsonValue value && (string?)value == "steer";
        long? due = mode is JsonObject { } obj && obj["schedule"] is JsonObject schedule
            ? At(RequiredInt(schedule, "at"), false) : null;
        if (due == null && !steer && mode.ToString() != "queue")
            throw new ProtocolException("decode_error", "Unknown delivery mode.");
        var q = NewMessage(r, text, origin, attachments, peer.SpaceId, due, author: Author(peer));
        return Submit(r, q, steer);
    }

    public void DiscardWakes(SessionState session, JsonObject? key)
    {
        var r = ResidentFor(session);
        static bool Matches(JsonObject q, JsonObject? key)
            => q["watch_key"] != null && (key == null || JsonNode.DeepEquals(key, q["watch_key"]));
        var pending = r.Steers.Select(p => p.Value).OfType<JsonObject>().Where(q => Matches(q, key)).ToArray();
        var queued = Rows(r.Queue).Where(q => Matches(q, key)).ToArray();
        if (queued.Length == 0 && pending.Length == 0) return;
        foreach (var wake in pending) wake["discard_if_rejected"] = true;
        foreach (var wake in queued)
        {
            if (wake == r.Delivery) wake["discard_if_rejected"] = true;
            else r.Queue.Remove(wake);
        }
        if (r.Queue.Count == 0) r.Held = false;
        Signal(r);
    }

    private static void ClearWithdrawnWakes(Resident r)
    {
        foreach (var wake in Rows(r.Queue).Where(q => q["watch_key"] != null && Flag(q["discard_if_rejected"])).ToArray())
            r.Queue.Remove(wake);
    }
}
