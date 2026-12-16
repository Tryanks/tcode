using System.Runtime.CompilerServices;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    private sealed class WatchState
    {
        public bool Settled;
    }

    private static readonly string[] WatchEvents = ["idle", "turn_completed", "needs_input", "needs_approval", "settled", "pr_changed"];
    private readonly ConditionalWeakTable<SessionState, WatchState> observed = new();

    private static JsonObject Watch(string id, IEnumerable<string> targets, IEnumerable<string> events)
        => new() { ["id"] = id, ["thread_ids"] = TextList(targets), ["events"] = TextList(events) };

    private JsonObject NotifyWhen(Origin origin, JsonObject args)
    {
        var ids = Strings(args["thread_ids"]).Order(StringComparer.Ordinal).Distinct().ToArray();
        var events = WatchEvents.Intersect(Strings(args["events"])).ToArray();
        if (ids.Length == 0 || events.Length == 0) throw Invalid("Choose at least one thread and one event.");
        string id = Text(args["request_id"]) ?? Guid.NewGuid().ToString();
        var watches = ArrayAt(origin.Actor.Meta, "control_watches");
        if (!origin.Remote && Objects(watches).FirstOrDefault(w => Text(w["id"]) == id) is { } existing)
        {
            if (Text(existing["space"]) != origin.Source.SpaceId || existing["machine"] is not null)
                throw Refused("The watch id belongs to another scope.");
            return Watch(id, Strings(existing["thread_ids"]), Strings(existing["events"]));
        }
        var ready = new List<string>();
        var skipped = new JsonArray();
        foreach (string targetId in ids)
        {
            try
            {
                var target = Target(origin, targetId);
                RequireStationary(target);
                ready.Add(targetId);
                if (origin.Remote)
                {
                    var remote = ArrayAt(target.Meta, "remote_watches");
                    if (Objects(remote).Any(w => Text(w["machine"]) == origin.Machine &&
                        Text(w["thread_id"]) == origin.Id && Text(w["id"]) == id)) continue;
                    remote.Add(new JsonObject
                    {
                        ["id"] = id, ["machine"] = origin.Machine, ["thread_id"] = origin.Id, ["events"] = TextList(events)
                    });
                }
                RefreshWatches(target);
                Audit(origin, target, "notify_when", id);
            }
            catch (ProtocolException error) { skipped.Add(Skipped(targetId, error)); }
        }
        if (ready.Count == 0) return new() { ["skipped"] = skipped };
        var answer = Watch(id, ready, events);
        if (!origin.Remote)
        {
            var watch = Copy(answer);
            Optional(watch, "space", origin.Source.SpaceId);
            watches.Add(watch);
            Driver.Refresh(origin.Actor);
        }
        if (skipped.Count != 0) answer["skipped"] = skipped;
        return answer;
    }

    private async Task<JsonObject> CancelNotify(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var ids = Strings(args["ids"]).ToArray();
        var removed = new HashSet<string>();
        if (origin.Remote)
        {
            foreach (var target in host.Sessions.Values.Where(t => Open(origin, t)).ToArray())
            {
                if (host.Remote?.MovingThread(target.Id) == true) continue;
                if (target.Meta["remote_watches"] is not JsonArray remote) continue;
                var gone = Objects(remote).Where(w => Text(w["machine"]) == origin.Machine &&
                    Text(w["thread_id"]) == origin.Id && ids.Contains(Text(w["id"]))).ToArray();
                if (gone.Length == 0) continue;
                foreach (var watch in gone)
                {
                    removed.Add(watch.Required("id"));
                    remote.Remove(watch);
                }
                Audit(origin, target, "cancel_notify", string.Join(", ", gone.Select(w => w.Required("id"))));
            }
        }
        else
        {
            var watches = ArrayAt(origin.Actor.Meta, "control_watches");
            var gone = Objects(watches).Where(w => Text(w["space"]) == origin.Source.SpaceId &&
                ids.Contains(Text(w["id"]))).ToArray();
            foreach (var group in gone.Where(w => w["machine"] != null).GroupBy(w => w.Required("machine")))
            {
                if (host.Remote == null) continue;
                var input = new JsonObject
                {
                    ["machine"] = group.Key, ["ids"] = TextList(group.Select(w => w.Required("id")))
                };
                try { await host.Remote.InvokeControlAsync(origin.Actor, "cancel_notify", input, cancel); }
                catch (ProtocolException error) { Console.Error.WriteLine($"Could not cancel the remote watch. {error.Message}"); }
            }
            Peer(origin);
            foreach (var watch in gone)
                if (watches.Remove(watch)) removed.Add(watch.Required("id"));
            if (removed.Count != 0)
            {
                Audit(origin, origin.Actor, "cancel_notify", string.Join(", ", removed));
                Driver.Refresh(origin.Actor);
            }
        }
        return new() { ["removed"] = TextList(ids.Where(removed.Contains)), ["unknown"] = TextList(ids.Except(removed)) };
    }

    private static void Prune(JsonObject watch, IReadOnlySet<string> targets)
    {
        var remaining = Strings(watch["thread_ids"]).Where(t => !targets.Contains(t)).ToArray();
        if (remaining.Length == 0) watch.Parent?.AsArray().Remove(watch);
        else watch["thread_ids"] = TextList(remaining);
    }

    private JsonObject StopWatching(HostCall call)
    {
        var session = host.Session(call.SessionId);
        var ids = Strings(call.Args["thread_ids"]).ToHashSet();
        foreach (var watch in Objects(session.Meta["control_watches"]).ToArray())
            if (call.Peer.Full || Text(watch["space"]) == call.Peer.SpaceId) Prune(watch, ids);
        Driver.Refresh(session);
        return Wire.Unit();
    }

    public void RefreshWatches(SessionState target)
    {
        bool settled = IsSettled(target.Meta);
        if (!observed.TryGetValue(target, out var previous))
            observed.Add(target, new() { Settled = settled });
        else if (previous.Settled != settled)
        {
            previous.Settled = settled;
            if (settled) Schedule(target, "settled");
        }
    }

    public void PullRequestChanged(SessionState target) => Schedule(target, "pr_changed");

    private void Observe(SessionState target, AgentEvent message)
    {
        switch (message.Kind)
        {
            case AgentKind.ApprovalRequested:
                Schedule(target, "needs_approval");
                break;
            case AgentKind.UserInputRequested:
                Schedule(target, "needs_input");
                break;
            case AgentKind.TurnCompleted:
                bool callback = Flag(target.Extras["turn_woken_by_control"]);
                target.Extras.Remove("turn_woken_by_control");
                if (!callback)
                {
                    Schedule(target, "turn_completed");
                    Schedule(target, "idle");
                }
                break;
        }
    }

    private readonly HashSet<Task> deliveries = [];

    private void Schedule(SessionState target, string name)
    {
        if (!Flag(host.Settings["control"]?["enabled"], true)) return;
        bool Matches(JsonObject w) => Strings(w["events"]).Contains(name);
        var subscribers = host.Sessions.Values
            .SelectMany(watcher => Objects(watcher.Meta["control_watches"]).Where(w => w["machine"] is null &&
                Strings(w["thread_ids"]).Contains(target.Id) && Matches(w)).Select(w => (Watcher: watcher, Watch: w)))
            .ToArray();
        var pending = Objects(target.Meta["remote_watches"]).Where(w => w["fired"] is null && Matches(w)).ToArray();
        if (subscribers.Length == 0 && pending.Length == 0) return;
        host.Post(() =>
        {
            if (host.Stopping.IsCancellationRequested || host.Remote?.MovingThread(target.Id) == true ||
                host.Sessions.GetValueOrDefault(target.Id) != target || !Flag(host.Settings["control"]?["enabled"], true) ||
                name == "idle" && Flag(target.Status["activity"]?["turn_running"])) return;
            var text = Notice(target, name);
            bool fired = false;
            foreach (var watch in pending.Where(w => w["fired"] is null && w.Parent is not null && w.Parent == target.Meta["remote_watches"]))
            {
                watch["fired"] = text;
                fired = true;
            }
            if (fired)
            {
                host.Changed();
                host.Remote?.RemoteChildChanged(target);
            }
            foreach (var group in subscribers.GroupBy(item => item.Watcher))
            {
                var watcher = group.Key;
                if (host.Remote?.MovingThread(watcher.Id) == true || host.Sessions.GetValueOrDefault(watcher.Id) != watcher || watcher.Meta["archived_at"] != null) continue;
                var selected = group.Select(g => g.Watch).Where(w => w.Parent is not null && w.Parent == watcher.Meta["control_watches"] &&
                    Strings(w["thread_ids"]).Contains(target.Id)).ToArray();
                if (selected.Length == 0) continue;
                string? space = selected.Select(w => Text(w["space"])).FirstOrDefault(id => id != null);
                if (space != null)
                {
                    var peer = host.Remote?.GetSpacePeer(space);
                    if (peer == null || peer.ViewOnly || !peer.AllowsProject(target.ProjectId) ||
                        !peer.AllowsProject(watcher.ProjectId)) continue;
                }
                foreach (var watch in selected) Prune(watch, new HashSet<string> { target.Id });
                Driver.Refresh(watcher);
                deliveries.RemoveWhere(t => t.IsCompletedSuccessfully);
                deliveries.Add(Deliver(watcher, text, space));
            }
        });
    }

    private async Task Deliver(SessionState watcher, string text, string? space)
    {
        try { await Driver.SendAgentAsync(watcher, text, space, host.Stopping); }
        catch (OperationCanceledException) when (host.Stopping.IsCancellationRequested) { }
        catch (Exception error) { Console.Error.WriteLine($"Cannot deliver a Control notice. {error.Message}"); }
    }

    private string Notice(SessionState target, string name)
    {
        static string Quote(string value) => JsonValue.Create(value).ToJsonString();
        static string SingleLine(string value) => string.Join(' ', value.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
        string? detail = null;
        switch (name)
        {
            case "idle" or "turn_completed":
                var log = Driver.Timeline(target);
                int turn = log.Turns.Count - 1;
                if (turn < 0) break;
                var first = log.Entries.FirstOrDefault(row => row.Kind == "user_message" && row.Turn == turn);
                string? status = name == "turn_completed" ? log.Turns[turn].Status : null;
                detail = (status is null ? "" : status + ", ") + $"turn {turn}";
                if (Text(first?.Content["text"]) is string text) detail += " from " + Quote(SingleLine(text));
                break;
            case "needs_input" when target.Status["pending_user_input"] is JsonObject input:
                string prompt = Text(Objects(input["questions"]).FirstOrDefault()?["question"]) ?? "";
                detail = $"{Quote(SingleLine(prompt))} (request_id: {input["request_id"]})";
                break;
            case "needs_approval" when Objects(target.Status["pending_approvals"]).LastOrDefault() is { } request:
                detail = $"{SingleLine(Text(request["title"]) ?? "Approval")} (approval_id: {request["id"]})";
                break;
            case "settled" when target.Meta["settled_at"] is { } at:
                detail = $"at {at}";
                break;
            case "pr_changed":
                detail = string.Join(", ", ThreadPullRequests.Visible(target).Where(link => link["watch"] != null)
                    .Select(link => $"#{link["key"]?["number"]} {Text(link["snapshot"]?["state"]) ?? "unread"}"));
                break;
        }
        var notice = $"[control] thread {target.Id} ({Quote(Title(target))}) {name}";
        int count = 0;
        return ControlText.Redact(string.IsNullOrEmpty(detail) ? notice : $"{notice}: {detail}", ref count);
    }

    public async ValueTask DisposeAsync()
    {
        host.Appended -= Observe;
        await Task.WhenAll(deliveries);
    }
}
