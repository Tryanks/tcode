using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    private IEnumerable<SessionState> Descendants(SessionState target)
    {
        var children = host.Sessions.Values.Where(t => t.Meta["parent_session_id"] is not null)
            .ToLookup(t => Text(t.Meta["parent_session_id"]));
        HashSet<string> seen = [];
        Queue<SessionState> queue = new();
        queue.Enqueue(target);
        while (queue.TryDequeue(out var current))
        {
            if (!seen.Add(current.Id)) continue;
            yield return current;
            foreach (var child in children[current.Id]) queue.Enqueue(child);
        }
    }

    private static bool Matches(SessionState target, JsonObject expect)
    {
        if (Text(expect["state"]) is string state && !state.Equals(State(target), StringComparison.OrdinalIgnoreCase))
            return false;
        if (expect["last_activity_at"] is not null &&
            Number(target.Status["activity"]?["last_activity_at"], -1) != Number(expect["last_activity_at"])) return false;
        return expect["max_position"] is null || target.Records.Count - 1 == Number(expect["max_position"]);
    }

    private static JsonArray? SettlementEffects(SessionState target, bool settle)
    {
        if (!settle) return new JsonArray("The thread stays active until the override changes.");
        var effects = new JsonArray();
        if (Flag(target.Status["supports_steering"]) || Flag(target.Status["running"])) effects.Add("The provider detaches.");
        int watches = ThreadPullRequests.Visible(target).Count(link => link["watch"] is not null);
        if (watches > 0) effects.Add($"{watches} pull request watches end.");
        int shells = Objects(target.Status["terminals"]).Count();
        if (shells > 0) effects.Add($"{shells} terminals checked. Idle shells close.");
        if (target.Meta["pinned_at"] is not null) effects.Add("The pin is removed.");
        if (target.Status["pending_user_input"] is not null) effects.Add("Unanswered nonblocking input closes.");
        return effects.Count > 0 ? effects : null;
    }

    private (string Name, JsonObject Arguments) ThreadOperation(Origin origin, SessionState target, string op, JsonObject values)
    {
        var m = target.Meta;
        bool archived = m["archived_at"] is not null;
        if (archived && op is not ("unarchive" or "mark_read" or "mark_unread")) throw Refused("Unarchive this thread first.");
        var args = new JsonObject { ["session_id"] = target.Id };
        bool on = Flag(values["on"]);
        switch (op)
        {
            case "settle":
                if (IsSettled(m)) throw Refused("already settled");
                if (Flag(target.Status["activity"]?["settle_blocked"])) throw Refused("busy");
                return ("settle_session", args);
            case "unsettle":
                if (Text(m["settled_override"]) == "active") throw Refused("already held active");
                return ("unsettle_session", args);
            case "archive" or "unarchive":
                if (op == "unarchive" && !archived) throw Refused("not archived");
                foreach (var child in Descendants(target))
                {
                    if (!Open(origin, child)) throw Refused("One of this thread's descendants is outside your scope.");
                    if (op == "archive" && child.Id == origin.Id) throw Refused("would archive the calling thread itself");
                    if (op == "archive" && Flag(child.Status["activity"]?["working"])) throw Refused("busy");
                }
                return (op + "_session", args);
            case "pin":
                if (m["pinned_at"] is not null && !IsSettled(m)) throw Refused("already pinned");
                return ("pin_session", args);
            case "unpin":
                if (m["pinned_at"] is null) throw Refused("not pinned");
                return ("unpin_session", args);
            case "rename":
                args["title"] = values.Required("title").Trim();
                return ("rename_session", args);
            case "mark_read":
                args["through"] = Number(m["updated_at"]);
                return ("mark_session_read", args);
            case "mark_unread":
                return ("mark_session_unread", args);
            case "follow_up":
                if (!on && m["follow_up"] is null) throw Refused("not on Follow-up");
                args["on"] = on;
                Optional(args, "note", values["note"]);
                return ("set_follow_up", args);
            case "park":
                if (on == (m["parked_at"] is not null)) throw Refused(on ? "already parked" : "not parked");
                args["parked"] = on;
                return ("set_parked", args);
            case "keep":
                if (on == (m["auto_settle_disabled_at"] is not null)) throw Refused(on ? "already kept" : "not kept");
                args["enabled"] = !on;
                return ("set_auto_settle", args);
            default: throw Invalid("Unknown thread change.");
        }
    }

    private async Task<JsonObject> UpdateThreads(Origin origin, JsonObject args, CancellationToken cancel)
    {
        bool dry = Flag(args["dry_run"]);
        var results = new JsonArray();
        foreach (var change in Objects(args["changes"]))
        {
            cancel.ThrowIfCancellationRequested();
            var id = Text(change["thread_id"]) ?? "";
            try
            {
                var target = Target(origin, id);
                if (change["expect"] is JsonObject expect && !Matches(target, expect)) throw Refused("changed_since_preview");
                var (op, values) = Variant(change["op"]);
                var command = ThreadOperation(origin, target, op, values);
                var effects = op is "settle" or "unsettle" ? SettlementEffects(target, op == "settle") : null;
                if (!dry)
                {
                    await InvokeCommand(origin, command.Name, command.Arguments, cancel);
                    var detail = op == "rename" ? Text(command.Arguments["title"])
                        : Flag(values["on"]) ? Text(values["note"]) : null;
                    string action = values["on"] is not null && !Flag(values["on"]) ? op + "_off" : op;
                    Audit(origin, target, action, detail);
                }
                results.Add(Batch(id, dry ? "would_apply" : "applied", effects: effects));
            }
            catch (ProtocolException error) { results.Add(Skipped(id, error)); }
        }
        return Results(results);
    }

    private async Task<JsonObject> DeleteThreads(Origin origin, JsonObject args, CancellationToken cancel)
    {
        bool dry = Flag(args["dry_run"]), remove = Flag(args["remove_worktree"]);
        var results = new JsonArray();
        foreach (var id in Strings(args["thread_ids"]))
        {
            cancel.ThrowIfCancellationRequested();
            try
            {
                var target = Target(origin, id);
                var family = Descendants(target).ToArray();
                if (family.Any(t => t.Id == origin.Id)) throw Refused("would delete the calling thread itself");
                if (family.Any(t => !Open(origin, t))) throw Refused("A descendant is outside the current scope.");
                if (family.Any(t => Flag(t.Status["preparing_worktree"]))) throw Refused("busy");
                var effects = new JsonArray($"Permanently deletes “{Title(target)}” and {family.Length - 1} descendants.");
                if (target.Meta["worktree"] is not null)
                    effects.Add(remove ? $"Removes worktree {target.Cwd} unless shared." : $"Keeps worktree {target.Cwd}.");
                if (!dry)
                {
                    await InvokeCommand(origin, "delete_session", new() { ["session_id"] = id, ["remove_worktree"] = remove }, cancel);
                    Audit(origin, origin.Actor, "delete_threads", Title(target));
                }
                results.Add(Batch(id, dry ? "would_apply" : "applied", effects: effects));
            }
            catch (ProtocolException e) { results.Add(Skipped(id, e)); }
            catch (Exception e) when (e is IOException or UnauthorizedAccessException)
            {
                results.Add(Batch(id, "failed", e.Message));
            }
        }
        return Results(results);
    }

    private JsonObject SettleSelf(Origin origin, JsonObject args)
    {
        var quote = Text(args["consent_quote"])?.Trim();
        if (string.IsNullOrEmpty(quote))
            throw new ProtocolException("consent_required", "Quote the user's consent to settle this thread.");
        var (mode, fields) = Variant(args["when"]);
        string description = "end of turn";
        if (mode != "end_of_turn")
        {
            string url = fields.Required("url");
            if (!ThreadPullRequests.Visible(origin.Actor).Any(p => Text(p["url"]) == url))
                throw Refused($"Link {url} to this thread first.");
            description = mode == "pr_merged" ? $"when {url} merges" : $"when {url} closes";
        }
        var driver = Driver;
        origin.Actor.Meta["self_settle"] = new JsonObject
        {
            ["when"] = args["when"]!.DeepClone(), ["consent_quote"] = quote, ["granted_at"] = Wire.Now / 1000
        };
        Audit(origin, origin.Actor, "settle_self", quote);
        driver.Refresh(origin.Actor);
        return new()
        {
            ["status"] = "armed", ["when"] = description,
            ["note"] = "The host settles this thread after the current turn ends. A new user message or explicit revocation withdraws the grant."
        };
    }
}
