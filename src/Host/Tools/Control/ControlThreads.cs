using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    private static string State(SessionState thread) => thread.Meta["archived_at"] is not null
        ? "archived" : IsSettled(thread.Meta) ? "settled" : "active";

    private JsonObject ListProjects(Origin origin)
    {
        var counts = host.Sessions.Values.Where(s => Open(origin, s) && s.ProjectId is not null)
            .ToLookup(s => s.ProjectId);
        return new() { ["projects"] = List(host.Projects.Where(p => origin.Source.AllowsProject(p.Key)).Select(p =>
        {
            var threads = new JsonObject { ["active"] = 0, ["settled"] = 0, ["archived"] = 0 };
            foreach (var group in counts[p.Key].GroupBy(State)) threads[group.Key] = group.Count();
            return new JsonObject
            {
                ["id"] = p.Key, ["name"] = Text(p.Value["name"]), ["root"] = Text(p.Value["root"]),
                ["quick_chat"] = Flag(p.Value["quick_chat"]), ["threads"] = threads
            };
        })) };
    }

    private static long? LastHuman(SessionState thread)
    {
        foreach (var row in thread.Records.AsEnumerable().Reverse())
        {
            var evt = row["event"];
            if ((Text(row["origin"]) ?? (HasLead(thread.Meta) ? "agent" : "human")) == "human" &&
                (Text(evt?["type"]) == "steer_requested" || Text(evt?["type"]) == "item_completed" &&
                    Text(evt?["content"]?["kind"]) == "user_message")) return Number(row["ts"]);
        }
        return null;
    }

    private string? Related(Origin origin, JsonNode? node)
    {
        string? id = Text(node);
        return origin.Source.Full || InScope(origin, id) ? id : null;
    }

    private JsonObject Row(Origin origin, SessionState thread, bool worktree)
    {
        var m = thread.Meta;
        var row = new JsonObject
        {
            ["id"] = thread.Id, ["title"] = Title(thread), ["project_id"] = thread.ProjectId,
            ["provider"] = ProviderCapabilities.Key(m.Required("provider")),
            ["model"] = Text(m["model"]), ["state"] = State(thread), ["pinned"] = m["pinned_at"] is not null,
            ["settled_at"] = m["settled_at"]?.DeepClone(), ["archived_at"] = m["archived_at"]?.DeepClone(),
            ["follow_up"] = m["follow_up"]?.DeepClone(), ["parked"] = m["parked_at"] is not null,
            ["last_activity_at"] = thread.Status["activity"]?["last_activity_at"]?.DeepClone(),
            ["last_human_message_at"] = LastHuman(thread), ["parent_session_id"] = Related(origin, m["parent_session_id"]),
            ["started_by"] = origin.Source.Full || InScope(origin, Text(m["started_by"]?["thread_id"])) ||
                origin.Remote && Text(m["started_by"]?["machine"]) == origin.Machine ? m["started_by"]?.DeepClone() : null,
            ["pull_requests"] = List(ThreadPullRequests.Visible(thread).Select(link => new JsonObject
            {
                ["key"] = ThreadPullRequests.Key(link["key"]), ["url"] = Text(link["url"]),
                ["state"] = link["snapshot"]?["state"]?.DeepClone()
            }))
        };
        Optional(row, "profile_id", m["profile_id"]);
        Optional(row, "acp_agent_id", m["acp_agent_id"]);
        if (worktree)
        {
            var facts = new JsonObject
            {
                ["cwd"] = thread.Cwd, ["kind"] = m["worktree"] is null ? "checkout" : "dedicated", ["dirty"] = null
            };
            Optional(facts, "branch", m["worktree"]?["branch"]);
            Optional(facts, "base", m["worktree"]?["base"]);
            row["worktree"] = facts;
        }
        return row;
    }

    private static async Task<Dictionary<string, (bool? Dirty, string? Error)>> Checkouts(
        IEnumerable<string> directories, CancellationToken cancel)
    {
        var results = new Dictionary<string, (bool?, string?)>();
        foreach (var path in directories.Distinct())
        {
            cancel.ThrowIfCancellationRequested();
            try
            {
                var git = new GitProcess(path, cancel);
                var root = await git.RootAsync();
                bool? dirty = root is null ? null : (await git.ReadAsync("status", "--porcelain")).Length > 0;
                results[path] = (dirty, null);
            }
            catch (Exception error) when (error is IOException or ProtocolException or UnauthorizedAccessException)
            {
                results[path] = (null, error.Message);
            }
        }
        return results;
    }

    private static void Dirty(JsonObject row, Dictionary<string, (bool? Dirty, string? Error)> states)
    {
        var facts = row["worktree"]!.AsObject();
        var state = states[facts.Required("cwd")];
        facts["dirty"] = state.Dirty;
        Optional(facts, "git_error", state.Error);
    }

    private async Task<JsonObject> ListThreads(Origin origin, JsonObject args, CancellationToken cancel)
    {
        var states = args["states"] is JsonArray ? Strings(args["states"]).ToArray() : ["active", "settled"];
        var title = Text(args["title_query"]) ?? "";
        var includeWorktree = Flag(args["include_worktree"]);
        var items = Threads(origin, args["scope"]).Where(s => states.Contains(State(s)) &&
            (Flag(args["include_children"]) || s.Meta["parent_session_id"] is null) &&
            (args["follow_up"] is null || Flag(args["follow_up"]) == (s.Meta["follow_up"] is not null)) &&
            Title(s).Contains(title, StringComparison.OrdinalIgnoreCase)).Select(s => (Thread: s, Time: ActivityAt(s)))
            .Where(item => item.Time >= Number(args["active_since"]) && item.Time < Number(args["active_before"], long.MaxValue))
            .OrderByDescending(item => item.Time).ThenBy(item => item.Thread.Id, StringComparer.Ordinal).ToArray();
        int start = 0;
        if (Text(args["cursor"]) is string cursor)
        {
            var parts = cursor.Split(':', 2);
            if (parts.Length != 2 || !long.TryParse(parts[0], NumberStyles.None, CultureInfo.InvariantCulture, out var at))
                throw Invalid("Invalid list_threads cursor.");
            while (start < items.Length && (items[start].Time > at ||
                items[start].Time == at && string.CompareOrdinal(items[start].Thread.Id, parts[1]) <= 0)) start++;
        }
        int limit = (int)Math.Clamp(Number(args["limit"], 50), 1, 100);
        var shown = items.Skip(start).Take(limit).ToArray();
        string? next = start + shown.Length < items.Length ? $"{shown[^1].Time}:{shown[^1].Thread.Id}" : null;
        var rows = shown.Select(i => Row(origin, i.Thread, includeWorktree)).ToArray();
        var notes = new JsonArray();
        if (next is not null) notes.Add($"Pass next_cursor to see {items.Length - start - shown.Length} more threads.");
        if (includeWorktree)
        {
            var paths = shown.Select(i => i.Thread.Cwd).ToArray();
            var dirty = await Task.Run(() => Checkouts(paths, cancel), cancel);
            for (int i = 0; i < shown.Length; ++i)
            {
                if (Target(origin, shown[i].Thread.Id).Cwd != paths[i]) throw Refused("The checkout changed during the read.");
                Dirty(rows[i], dirty);
            }
        }
        return new() { ["threads"] = List(rows), ["total"] = items.Length, ["next_cursor"] = next, ["omitted"] = notes };
    }

    private static JsonObject Queue(SessionState session)
    {
        var messages = Objects(session.Extras["queue"]).ToArray();
        return new()
        {
            ["human"] = messages.Count(m => (Text(m["origin"]) ?? "human") == "human"),
            ["agent"] = messages.Count(m => Text(m["origin"]) == "agent"),
            ["server"] = messages.Count(m => Text(m["origin"]) == "server"),
            ["scheduled"] = messages.Count(m => m["due"] is not null || m["not_before"] is not null)
        };
    }

    private JsonObject Detail(Origin origin, string id)
    {
        var session = Target(origin, id);
        var row = Row(origin, session, true);
        var s = session.Status;
        var m = session.Meta;
        row["activity"] = s["activity"]?.DeepClone() ?? new JsonObject();
        row["queue"] = Queue(session);
        row["settlement"] = Settlement(session);
        row["pending_approvals"] = List(Objects(s["pending_approvals"]).Select(request => new JsonObject
        {
            ["id"] = Text(request["id"]), ["kind"] = Text(request["kind"]?["kind"]),
            ["options"] = List(Objects(request["options"]).Select(option => new JsonObject
            {
                ["id"] = Text(option["id"]), ["label"] = Text(option["label"]), ["kind"] = Text(option["kind"])
            }))
        }));
        row["pending_input"] = s["pending_user_input"] is JsonObject input ? new JsonObject
        {
            ["request_id"] = Text(input["request_id"]), ["questions"] = Objects(input["questions"]).Count()
        } : null;
        row["control"] = Flag(ProviderCapabilities.For(m.Required("provider"))["mcp_servers"])
            ? new JsonObject
            {
                ["self_settle"] = m["self_settle"]?.DeepClone(),
                ["tools_offered"] = Flag(host.Settings["control"]?["enabled"], true) &&
                    Flag(session.Extras["mcp_servers_attached"], true)
            } : null;
        var lineage = new JsonObject
        {
            ["parent_session_id"] = Related(origin, m["parent_session_id"]),
            ["children"] = TextList(host.Sessions.Values.Where(child => Text(child.Meta["parent_session_id"]) == id &&
                Open(origin, child)).Select(child => child.Id)),
            ["pending_fork"] = m["pending_fork"] is not null, ["forked_from"] = Related(origin, m["fork_origin"]?["thread_id"]),
            ["imported_from"] = origin.Source.Full ? m["imported_from"]?.DeepClone() : null, ["native_subagent"] = m["native_subagent"] is not null
        };
        if (origin.Source.Full || origin.Remote && Text(m["remote_parent"]?["machine"]) == origin.Machine)
            Optional(lineage, "remote_parent", m["remote_parent"]);
        if (origin.Source.Full) Optional(lineage, "remote_children", m["remote_children"]);
        row["lineage"] = lineage;
        if (HasLead(m)) row["report"] = Text(m["expectation"]?["state"]) ?? "none";
        if (origin.Source.Full) Optional(row, "watches", m["control_watches"]);
        else if (!origin.Remote)
            row["watches"] = List(Objects(m["control_watches"])
                .Where(w => Text(w["space"]) == origin.Source.SpaceId && w["machine"] == null)
                .Select(w => Watch(w.Required("id"), Strings(w["thread_ids"]).Where(t => InScope(origin, t)), Strings(w["events"])))
                .Where(w => Strings(w["thread_ids"]).Any()));
        row["terminals"] = List(Objects(s["terminals"]).Select(tab => new JsonObject
            { ["id"] = Number(tab["id"]), ["label"] = Text(tab["title"]) }));
        row["omitted"] = new JsonArray("Read live dirty state with get_git or list_threads include_worktree.");
        return row;
    }

    private static bool LiveRun(SessionState session) =>
        Flag(session.Status["activity"]?["turn_running"]) || Flag(session.Status["preparing_turn"]) ||
        Flag(session.Status["checkout_blocked"]) || session.Status["turn_retry"] != null ||
        session.Status["rewind"]?["pending"] != null;

    private JsonObject Settlement(SessionState session)
    {
        var m = session.Meta;
        var a = session.Status["activity"];
        var q = Queue(session);
        var rule = session.ProjectId is string id ? host.Settings["project_settlement_overrides"]?[id] as JsonObject : null;
        bool byProject = rule?.ContainsKey("auto_settle_after_days") == true;
        var source = byProject ? rule! : host.Settings;
        double? days = source.ContainsKey("auto_settle_after_days")
            ? double.TryParse(source["auto_settle_after_days"]?.ToString(), CultureInfo.InvariantCulture, out var d) ? d : null
            : 3;
        bool merge = Flag(rule?["auto_settle_on_merge"] ?? host.Settings["auto_settle_on_merge"]);
        var reasons = new JsonArray();
        void Block(bool value, string reason) { if (value) reasons.Add(reason); }
        Block(State(session) == "archived", "archived");
        Block(State(session) == "settled", "settled");
        Block(Text(m["settled_override"]) == "active", "override_active");
        Block(m["auto_settle_disabled_at"] is not null, "keep");
        Block(m["pinned_at"] is not null, "pinned");
        Block(m["parent_session_id"] is not null, "orchestrate_child");
        Block(Text(host.Settings["settlement_automation"]) == "off", "automation_off");
        Block(Text(host.Settings["settlement_automation"]) == "suggest", "automation_suggest_only");
        Block(m["follow_up"] is not null, "follow_up");
        Block(m["parked_at"] is not null, "parked");
        long at = Number(a?["last_activity_at"]);
        Block(m["settle_suggestion_dismissed_at"] is not null && Number(m["settle_suggestion_dismissed_at"]) * 1000 >= at,
            "suggestion_dismissed");
        Block(Number(q["agent"]) + Number(q["server"]) > 0, "pending_agent_message");
        Block(Flag(a?["waiting_for_approval"]), "pending_approval");
        Block(Flag(a?["waiting_for_input"]), "pending_input");
        Block(LiveRun(session), "live_run");
        Block(Number(a?["background"]?["tasks"]) > 0, "background_work");
        Block(Number(a?["unsettled"]) > 0 || Number(a?["background"]?["agents"]) > 0, "unsettled_children");
        Block(!Flag(m["pull_request_watches_paused"]) && ThreadPullRequests.Visible(session).Any(l => l["watch"] is not null),
            "pull_request_watches");
        Block(Number(q["human"]) > 0, "pending_human_message");
        Block(Number(q["scheduled"]) > 0, "scheduled_wake");
        long? due = null;
        if (reasons.Count == 0)
        {
            var pulls = ThreadPullRequests.Visible(session).ToArray();
            bool finished = pulls.All(p => Text(p["snapshot"]?["state"]) is "closed" or "merged");
            if (finished)
            {
                long latest = 0;
                string? state = null;
                foreach (var link in pulls)
                {
                    var snapshot = link["snapshot"];
                    string? kind = Text(snapshot?["state"]);
                    if (DateTimeOffset.TryParse(Text(snapshot?[$"{kind}_at"]), CultureInfo.InvariantCulture,
                        DateTimeStyles.RoundtripKind, out var t) && t.ToUnixTimeMilliseconds() > latest)
                        (latest, state) = (t.ToUnixTimeMilliseconds(), kind);
                }
                if (latest > 0 && latest >= Math.Max(Number(m["created_at"]) * 1000, LastHuman(session) ?? 0) &&
                    (state == "closed" || merge)) due = Wire.Now;
                else if (days is >= 1 and <= 90 && at > 0)
                    due = at + (long)TimeSpan.FromDays(days.Value).TotalMilliseconds + 1;
            }
            if (due is null) reasons.Add(at == 0 ? "activity_unknown" : byProject ? "project_time_rule_off" : "time_rule_off");
        }
        var result = new JsonObject
        {
            ["would_auto_settle"] = reasons.Count == 0, ["due_at"] = due, ["reasons"] = reasons,
            ["rule"] = new JsonObject
            {
                ["after_days"] = days, ["after_days_source"] = byProject ? "project" : "settings",
                ["on_merge"] = merge, ["on_merge_source"] = rule?["auto_settle_on_merge"] is not null ? "project" : "settings"
            }
        };
        PutTexts(result, "running_on_machines", Objects(m["remote_children"])
            .Where(c => Text(c["state"]) == "running").Select(c => $"{c["thread_id"]}@{c["machine"]}"));
        return result;
    }
}
