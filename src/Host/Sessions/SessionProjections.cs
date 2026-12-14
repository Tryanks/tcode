using System.Buffers;
using System.Security.Cryptography;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private void RegisterProjections()
    {
        host.Topic("index", Index);
        host.Topic("space_index", Index);
        host.Topic("session_status", call =>
        {
            var r = Thread(call.SessionId);
            RequireVisible(r, call.Peer);
            host.Tools?.RefreshDisclosure(r.State);
            ProjectStatus(r);
            return Wire.Tag("session_status_replaced", r.Status);
        });
        host.Topic("session_plan", call =>
        {
            var r = Thread(call.SessionId);
            RequireVisible(r, call.Peer);
            return Wire.Tag("session_plan_replaced", r.State.Plan);
        });
        host.Query("archived_sessions", call =>
        {
            var archived = All().Where(r => Visible(r, call.Peer) && Archived(r))
                .OrderByDescending(r => Int(r.Meta["archived_at"])).ThenBy(r => r.Id, StringComparer.Ordinal).ToArray();
            return Wire.Tag("archived_sessions", new JsonObject
            {
                ["sessions"] = CloneRows(archived.Select(r => r.Meta)),
                ["worktree_shared"] = Shared(archived), ["revision"] = Revision(call.Peer)
            });
        });
        host.Query("settled_sessions", SettledPage);
        host.Query("find_settled_sessions", SettledPage);
        host.Query("thread_family", call =>
        {
            var root = Lead(Thread(call.SessionId));
            RequireVisible(root, call.Peer);
            if (Archived(root)) throw new ProtocolException("unknown_session", "The thread is archived.");
            return Wire.Tag("thread_family", Page(Family(root).Where(r => !Archived(r) && Visible(r, call.Peer))));
        });
    }

    private static bool Visible(Resident r, HostPeer peer)
        => peer.AllowsProject(r.State.ProjectId) && (!r.Draft || peer.SpaceId == null ||
            (string?)r.Extras["draft_device_id"] == peer.DeviceId);
    private static void RequireVisible(Resident r, HostPeer peer)
    {
        if (!Visible(r, peer)) throw new ProtocolException("out_of_scope", "This thread is outside the shared space.");
    }

    private Resident Lead(Resident r)
    {
        HashSet<string> path = [];
        while (path.Add(r.Id) && Parent(r) is { } parent) r = parent;
        return r;
    }

    private static bool Roster(Resident r)
        => !Archived(r) && r.Meta["parent_session_id"] == null && !r.Mirror && (string?)r.Meta["draft_text"] != "";
    private static long SettledAt(Resident r)
        => Int(r.Meta["settled_at"]) ?? Int(r.Meta["updated_at"]) ?? 0;

    private JsonObject SettledPage(HostCall call)
    {
        string? project = (string?)call.Args["scope"]?["project_id"];
        string? beforeId = (string?)call.Args["before"]?["id"];
        long? before = Int(call.Args["before"]?["at"]);
        string query = (string?)call.Args["query"] ?? "";
        var limit = Math.Clamp(RequiredInt(call.Args, "limit"), 0, int.MaxValue);
        var rows = All().Where(r => Roster(r) && Settled(r.Meta) && Visible(r, call.Peer))
            .Where(r => (project == null || r.State.ProjectId == project)
                && (r.State.ProjectId == null || !Has(call.Args["scope"]?["except_projects"], r.State.ProjectId)))
            .Where(r => before == null || SettledAt(r) < before || SettledAt(r) == before && string.CompareOrdinal(r.Id, beforeId) > 0)
            .Select(r => (Session: r, Rank: Score((string?)r.Meta["title"] ?? "", query)))
            .Where(match => match.Rank != null)
            .OrderByDescending(match => match.Rank).ThenByDescending(match => SettledAt(match.Session))
            .ThenBy(match => match.Session.Id, StringComparer.Ordinal).Take((int)limit).Select(match => match.Session);
        return Wire.Tag("settled_sessions", Page(rows));
    }

    private static int? Score(string text, string query)
    {
        if (query.Length == 0) return 0;
        int score = 0, q = 0, previous = -1;
        for (int i = 0; i < text.Length && q < query.Length; ++i)
        {
            if (char.ToLowerInvariant(text[i]) != char.ToLowerInvariant(query[q])) continue;
            score += previous < 0 ? Math.Max(0, 5 - i) : previous + 1 == i ? 10 : 1;
            previous = i;
            ++q;
        }
        return q == query.Length ? score : null;
    }

    private JsonObject Page(IEnumerable<Resident> source)
    {
        var rows = source.ToArray();
        var activity = new JsonObject();
        foreach (var r in rows) activity[r.Id] = Activity(r);
        return new()
        {
            ["sessions"] = CloneRows(rows.Select(r => r.Meta)),
            ["activity"] = activity,
            ["worktree_shared"] = Shared(rows)
        };
    }

    private bool UsedElsewhere(Resident owner, string path, string? branch)
        => All().Any(r => r != owner && (WorkspaceAccess.Within(path, r.State.Cwd)
            || branch != null && (string?)r.Meta["worktree"]?["branch"] == branch
            || Rows(r.Meta["other_worktrees"]).Any(w => (string?)w["path"] == path ||
                branch != null && (string?)w["branch"] == branch)));

    private JsonArray Shared(IEnumerable<Resident> rows)
        => Strings(rows.Where(r => r.Meta["worktree"] is JsonObject w && UsedElsewhere(r, r.State.Cwd, (string?)w["branch"]))
            .Select(r => r.Id).Order(StringComparer.Ordinal));

    private long Revision(HostPeer peer) => peer.SpaceId == null ? archivedRevision
        : Int(host.Extras["space_archives"]?[peer.SpaceId]) ?? 0;

    private void ArchiveChanged(IEnumerable<Resident> changed)
    {
        host.Extras["archived_revision"] = ++archivedRevision;
        var scopes = host.Subscribers("index").Concat(host.Subscribers("space_index"))
            .Select(c => c.Peer.SpaceId ?? (string?)c.Args["space_id"]).OfType<string>().Distinct();
        foreach (var scope in scopes)
        {
            if (host.Remote?.GetSpacePeer(scope) is not { } peer || !changed.Any(r => Visible(r, peer))) continue;
            ObjectAt(host.Extras, "space_archives")[scope] = Revision(peer) + 1;
        }
    }

    private JsonObject Index(HostCall call)
    {
        var peer = call.Peer;
        if (call.Type == "space_index")
        {
            string spaceId = call.Args.Required("space_id");
            if (peer.SpaceId != null && peer.SpaceId != spaceId)
                throw new ProtocolException("out_of_scope", "This space is outside the connection's scope.");
            peer = host.Remote?.GetSpacePeer(spaceId) ?? throw new ProtocolException("unknown_space", "This space no longer exists.");
        }
        var archived = new JsonObject();
        var settled = new JsonObject();
        var outside = new JsonObject();
        var carried = new List<Resident>();
        foreach (var r in sessions.Values.Where(r => host.Sessions.GetValueOrDefault(r.Id) == r.State && Visible(r, peer)))
        {
            string? project = r.State.ProjectId;
            if (Archived(r))
            {
                if (project != null) archived[project] = 1 + (Int(archived[project]) ?? 0);
                continue;
            }
            if (project != null && Settled(r.Meta) && Roster(r))
                settled[project] = 1 + (Int(settled[project]) ?? 0);
            if (Settled(Lead(r).Meta))
            {
                if (project != null) outside[project] = Math.Max(Int(outside[project]) ?? 0, Int(r.Meta["updated_at"]) ?? 0);
            }
            else if (!r.Draft || !string.IsNullOrWhiteSpace((string?)r.Meta["draft_text"]) || Watched(r) || r.Queue.Count != 0)
                carried.Add(r);
        }
        var result = Page(carried.OrderByDescending(r => Int(r.Meta["updated_at"])));
        result["projects"] = CloneRows(host.Projects.Where(p => peer.AllowsProject(p.Key)).Select(p => p.Value));
        result["archived_counts"] = archived;
        result["settled_counts"] = settled;
        result["title_generating"] = peer.SpaceId == null ? Strings(titles.Keys.Order(StringComparer.Ordinal)) : new JsonArray();
        result["outside_updated_at"] = outside;
        result["archived_revision"] = Revision(peer);
        if (call.KnownIndex != null && Fingerprint(result) == call.KnownIndex)
            return Wire.Tag("index_unchanged", new JsonObject { ["fingerprint"] = call.KnownIndex, ["archived_revision"] = Revision(peer) });
        return Wire.Tag("index_snapshot", result);
    }

    private static string Fingerprint(JsonObject snapshot)
    {
        var buffer = new ArrayBufferWriter<byte>();
        using (var writer = new Utf8JsonWriter(buffer, new() { Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping }))
        {
            writer.WriteStartArray();
            writer.WriteStartObject();
            foreach (var pair in snapshot.OrderBy(p => p.Key, StringComparer.Ordinal))
            {
                if (pair.Key is "archived_revision" or "sessions" or "projects") continue;
                writer.WritePropertyName(pair.Key);
                Write(pair.Value);
            }
            writer.WriteEndObject();
            writer.WriteStartArray();
            foreach (var item in Rows(snapshot["sessions"]).OrderBy(r => (string?)r["id"], StringComparer.Ordinal)) Write(item);
            writer.WriteEndArray();
            Write(snapshot["projects"]);
            writer.WriteEndArray();

            void Write(JsonNode? value)
            {
                if (value is JsonObject obj)
                {
                    writer.WriteStartObject();
                    foreach (var pair in obj.OrderBy(p => p.Key, StringComparer.Ordinal))
                    {
                        writer.WritePropertyName(pair.Key);
                        Write(pair.Value);
                    }
                    writer.WriteEndObject();
                }
                else if (value is JsonArray array)
                {
                    writer.WriteStartArray();
                    foreach (var child in array) Write(child);
                    writer.WriteEndArray();
                }
                else if (value == null) writer.WriteNullValue();
                else value.WriteTo(writer);
            }
        }
        return Convert.ToBase64String(SHA256.HashData(buffer.WrittenSpan)).TrimEnd('=').Replace('+', '-').Replace('/', '_');
    }

    private void Initialise(Resident r)
    {
        var s = r.Status;
        s["session_id"] = r.Id;
        s["terminals"] ??= new JsonArray();
        s["terminal_splits"] ??= new JsonArray();
        s["terminal_contexts"] ??= new JsonArray();
        s["active_terminal_id"] ??= null;
        s["terminal_height"] ??= 260;
        s["terminal_open"] ??= false;
        s["terminal_limit_reached"] ??= false;
        s["terminal_split_available"] ??= false;
        s["branches"] ??= new JsonArray();
        s["git_branch"] ??= null;
        s["provider_commands"] = r.Extras["provider_commands"]?.DeepClone() ?? new JsonArray();
        s["review_comment_drafts"] = r.Extras["review_comments"]?.DeepClone() ?? new JsonArray();
        s["draft_workspace"] = r.Extras["workspace"]?.DeepClone() ?? new JsonObject { ["kind"] = "local_checkout" };
        ProjectPlan(r);
    }

    private static void ProjectPlan(Resident r)
    {
        r.State.Plan["session_id"] = r.Id;
        r.State.Plan["steps"] = r.History.Steps.DeepClone();
        Put(r.State.Plan, "explanation", r.History.Explanation);
    }

    private void ProjectStatus(Resident r)
    {
        var s = r.Status;
        var m = r.Meta;
        var history = r.History;
        var caps = Caps(r.Provider);
        foreach (string field in new[] { "title", "cwd", "provider", "project_id", "worktree", "acp_agent_id" })
            s[field] = m[field]?.DeepClone();
        Put(s, "collaboration_id", m["collaboration_id"]);
        s["attachments_dir"] = Path.Combine(host.DataDirectory, "attachments", r.Id);
        s["requested_model"] = m["model"]?.DeepClone();
        s["requested_profile_id"] = m["profile_id"]?.DeepClone();
        s["queued_messages"] = QueueStatus(r);
        s["background_tasks"] = BackgroundTasks(r);
        s["native_subagents"] = NativeSubagents(r);
        s["delivery_in_flight"] = r.Delivery?["id"]?.DeepClone();
        s["activity"] = Activity(r);
        s["preparing_turn"] = r.Preparing || r.Launch != null || r.Delivery != null;
        s["stopping"] = r.StoppingSince != null;
        Put(s, "stopping_since", r.StoppingSince);
        Put(s, "turn_retry", r.Process == null ? null : history.Retry);
        Put(s, "goal", history.Goal);
        Put(s, "goal_control", caps["goals"]);
        Put(s, "background_control", caps["background"]);
        s["manual_compaction"] = Flag(caps["manual_compaction"]);
        s["harness_option_labels"] = (string?)caps["option_descriptors"] == "wire";
        Put(s, "rewind", RewindStatus(r));
        Put(s, "fork_at", ForkStatus(r));
        s["queue_held"] = r.Held && r.Queue.Count != 0;
        s["checkout_blocked"] = r.Turn;
        s["conversation_read_only"] = r.Mirror;
        s["usage"] = history.Usage?.DeepClone();
        s["context_window"] = history.Usage?["context_window"]?.DeepClone();
        s["running_turn"] = history.Running
            ? new JsonObject { ["turn"] = history.Turns.Count - 1, ["started_at"] = history.Current?.StartedAt } : null;
        s["pending_approvals"] = r.Process == null ? new JsonArray() :
            CloneRows(history.PendingApprovals.Where(a => !r.Resolving.Contains(a.Required("id"))));
        s["pending_user_input"] = r.Process == null ? null : history.PendingInput?.DeepClone();
        var children = new JsonArray();
        foreach (var child in Children(r).OrderBy(c => c.Id, StringComparer.Ordinal))
        {
            if (child.Process == null || child.History.PendingApprovals.Count == 0 && child.History.PendingInput == null) continue;
            children.Add(new JsonObject
            {
                ["child_id"] = child.Id, ["approvals"] = child.Status["pending_approvals"]?.DeepClone() ?? new JsonArray(),
                ["user_input"] = child.History.PendingInput?.DeepClone()
            });
        }
        s["child_requests"] = children;
        s["supports_steering"] = r.Process != null && Flag(caps["supports_steering"]);
        ProjectSelection(r);
        s["draft"] = r.Draft;
        s["preparing_worktree"] = r.Preparing;
        s["relay_confirmation"] = m["pending_relay"] is JsonObject source
            ? new JsonArray(ProfileLabel(source.Required("from_provider"), (string?)source["from_profile"]),
                ProfileLabel(r.Provider, (string?)m["profile_id"])) : null;
        s["control"] = new JsonObject
        {
            ["self_settle"] = m["self_settle"]?.DeepClone(),
            ["tools_offered"] = Rows(s["injected_tools"]?["servers"]).Any(server => (string?)server["name"] == "tcode_control")
        };
    }

    private JsonArray QueueStatus(Resident r)
    {
        var result = new JsonArray();
        foreach (var q in r.Queue.OfType<JsonObject>())
        {
            var item = new JsonObject
            {
                ["id"] = q["id"]?.DeepClone(), ["text"] = q["text"]?.DeepClone(),
                ["editable"] = q != r.Delivery && q["watch_key"] == null,
                ["fire_at_unix_secs"] = Int(q["due"]) / 1000, ["space_held"] = !Allowed(r, (string?)q["space"])
            };
            Put(item, "delivery_key", q["delivery_key"]);
            result.Add(item);
        }
        return result;
    }

    private static JsonArray BackgroundTasks(Resident r)
    {
        var result = new JsonArray();
        var claimed = new HashSet<string>();
        foreach (var task in r.TaskList.OfType<JsonObject>())
        {
            var row = new JsonObject { ["task"] = task.DeepClone(), ["listed"] = true };
            if (r.TaskStops.TryGetValue(task.Required("id"), out var at)) row["stopping_since"] = at;
            if (task["item_id"] is { } item) claimed.Add(item.GetValue<string>());
            result.Add(row);
        }
        foreach (var item in r.History.Entries.Where(x => x.Background && (string?)x.Content["status"] == "in_progress" && !claimed.Contains(x.Id)))
        {
            var task = new JsonObject
            {
                ["id"] = item.Id, ["item_id"] = item.Id, ["started_at"] = item.StartedAt ?? 0,
                ["name"] = (item.Content["command"] ?? item.Content["description"] ?? item.Content["name"])?.ToString() ?? item.Id,
                ["kind"] = item.Kind switch { "command_execution" => "command", "subagent" => "agent", _ => "other" }
            };
            result.Add(new JsonObject { ["task"] = task, ["listed"] = false, ["ended"] = r.ListedTasks.Contains(item.Id) });
        }
        return result;
    }

    private static JsonArray NativeSubagents(Resident r)
    {
        var result = new JsonArray();
        foreach (var item in r.History.Entries.Where(e => e.Kind == "subagent"))
        {
            var agent = new JsonObject { ["item_id"] = item.Id, ["background"] = item.Background, ["started_at"] = item.StartedAt };
            foreach (var field in new[] { "agent_type", "description", "status", "model", "effort" })
                Put(agent, field, item.Content[field]);
            Put(agent, "preview", item.Content["summary"]);
            result.Add(agent);
        }
        return result;
    }

    private static string Execution(Resident r, bool children)
    {
        if (r.History.PendingApprovals.Count != 0 || r.History.PendingInput != null) return "waiting";
        if (r.HasWork || r.Queue.Count != 0 && !r.StartFailed) return "working";
        if (r.TaskCount != 0 || children) return "background";
        if (r.Meta["cancelled_at"] != null) return "cancelled";
        return r.Outcome is "failed" or "interrupted" ? r.Outcome : "finished";
    }

    private static string Delivery(Resident r, string execution)
    {
        if (Settled(r.Meta)) return "settled";
        if (Archived(r) || r.Meta["cancelled_at"] != null) return "not_delivered";
        return (string?)r.Meta["expectation"]?["state"] switch
        {
            "expected" => "running", "reported" or "unreported" or "failed" => "awaiting_settle",
            _ => execution is "waiting" or "working" or "background" ? "running" : "awaiting_settle"
        };
    }

    private static IEnumerable<JsonObject> RemoteChildren(Resident r) => Rows(r.Meta["remote_children"])
        .Where(c => Flag(c["subagent"]) && (string?)c["state"] is "running" or "reported" or "failed");

    private bool HoldsParent(Resident root)
    {
        foreach (var child in Family(root))
        {
            if (child == root || Archived(child) || Settled(child.Meta) || child.Meta["cancelled_at"] != null) continue;
            if (child.Child || child.HasWork || child.TaskCount != 0 || child.Queue.Count > 0) return true;
        }
        return RemoteChildren(root).Any();
    }

    private JsonObject Agent(Resident r)
    {
        var execution = Execution(r, HoldsParent(r));
        var agent = new JsonObject
        {
            ["execution"] = execution, ["delivery"] = Delivery(r, execution),
            ["report"] = (string?)r.Meta["expectation"]?["state"] ?? "none"
        };
        Put(agent, "run_started_at", r.LastStart);
        Put(agent, "run_completed_at", r.LastEnd);
        return agent;
    }

    private JsonObject Activity(Resident r)
    {
        bool working = r.HasWork || !r.StartFailed && r.Queue.OfType<JsonObject>().Any(q => (string?)q["origin"] == "human");
        var caps = Caps(r.Provider);
        var activity = new JsonObject
        {
            ["working"] = working, ["turn_running"] = r.Turn && r.History.Retry == null,
            ["waiting_for_approval"] = r.Process != null && r.History.PendingApprovals.Count != 0,
            ["waiting_for_input"] = r.Process != null && r.History.PendingInput != null,
            ["settle_blocked"] = r.SettleBlocked, ["failed"] = r.Outcome == "failed",
            ["unread"] = !Settled(r.Meta) && !Watched(r) && Int(host.Settings["last_visited"]?[r.Id]) is { } visited
                && Int(r.Meta["updated_at"]) > visited,
            ["fork"] = !Flag(caps["supports_fork"]) ? "unsupported" :
                r.Meta["resume_cursor"] == null && !Flag(r.Meta["handoff_due"]) ? "empty" : r.Turn ? "running" : "available"
        };
        Put(activity, "last_activity_at", r.ActivityTime);
        if (r.Child) activity["agent"] = Agent(r);
        if (working) Put(activity, "latest_activity", Latest(r));
        int agents = 0, unsettled = 0;
        foreach (var child in RemoteChildren(r))
        {
            if ((string?)child["state"] == "running") agents++;
            else unsettled++;
        }
        var asking = new JsonArray();
        foreach (var child in Children(r).Where(c => !Archived(c)))
        {
            if (child.Child)
            {
                switch (Delivery(child, Execution(child, HoldsParent(child))))
                {
                    case "running": agents++; break;
                    case "awaiting_settle": unsettled++; break;
                }
            }
            else if (child.History.Running || HoldsParent(child)) agents++;
        }
        foreach (var req in r.History.PendingApprovals.Append(r.History.PendingInput).OfType<JsonObject>())
        {
            if (req["parent_item_id"] is not { } parent || r.History.Last(parent.ToString()) is not { } item) continue;
            asking.Add(new JsonObject
            {
                ["item_id"] = item.Id, ["agent_type"] = item.Content["agent_type"]?.DeepClone() ?? "",
                ["description"] = item.Content["description"]?.DeepClone() ?? "",
                ["kind"] = req == r.History.PendingInput ? "question" : "approval"
            });
        }
        int tasks = Math.Max(r.TaskCount, (r.Status["background_tasks"] as JsonArray)?.Count ?? 0);
        if (tasks + agents != 0) activity["background"] = new JsonObject { ["tasks"] = tasks, ["agents"] = agents };
        if (unsettled > 0) activity["unsettled"] = unsettled;
        if (asking.Count > 0) activity["asking"] = asking;
        var wakes = new JsonObject();
        if (!Flag(r.Meta["pull_request_watches_paused"]))
        {
            var prs = Rows(r.Meta["pull_requests"]).Where(p => p["watch"] != null).Select(p => p["key"]?.DeepClone()).ToArray();
            if (prs.Length > 0) wakes["pull_requests"] = new JsonArray(prs);
        }
        var due = r.Queue.OfType<JsonObject>().Select(q => Int(q["due"])).Min();
        if (due != null) wakes["scheduled_at"] = due / 1000;
        var watches = Rows(r.Meta["control_watches"]).SelectMany(w => (w["thread_ids"] as JsonArray ?? []))
            .Select(t => t?.ToString()).Distinct().Count();
        if (watches > 0) wakes["notify"] = watches;
        if (wakes.Count != 0) activity["wakes"] = wakes;
        return activity;
    }

    private static JsonObject? Latest(Resident r)
    {
        if (!r.History.Running) return null;
        JsonObject? latest = null;
        foreach (var e in r.History.Entries.Reverse().TakeWhile(e => e.Turn == r.History.Turns.Count - 1))
        {
            var d = e.Content;
            static string Clip(JsonNode? node)
            {
                var text = string.Join(' ', (node?.ToString() ?? "").Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));
                return text.Length <= 160 ? text : text[..(char.IsHighSurrogate(text[159]) ? 159 : 160)] + "…";
            }
            JsonObject? value = e.Kind switch
            {
                "reasoning" or "plan_mode_entered" => Wire.Tag("thinking"),
                "assistant_message" or "plan" => Wire.Tag("writing"),
                "command_execution" => Wire.Tag("command", new JsonObject { ["text"] = Clip(d["command"]) }),
                "file_change" => Wire.Tag("edit", new JsonObject { ["path"] = Rows(d["changes"]).FirstOrDefault()?["path"]?.DeepClone() }),
                "subagent" => Wire.Tag("subagent", new JsonObject { ["description"] = Clip(d["description"]) }),
                "image_read" => Wire.Tag("read", new JsonObject { ["path"] = Clip(d["path"]) }),
                "web_search" => Wire.Tag("web_search", new JsonObject { ["query"] = Clip(d["query"]) }),
                "tool_call" => Wire.Tag("tool", new JsonObject { ["name"] = Clip(d["name"]),
                    ["target"] = d["input"] is JsonObject fields ? Clip(fields["path"] ?? fields["query"] ?? fields["command"]) : null }),
                "other" => Wire.Tag("other", new JsonObject { ["kind"] = Clip(d["provider_kind"]), ["summary"] = Clip(d["summary"]) }),
                _ => null
            };
            if (value == null) continue;
            latest ??= value;
            if ((string?)latest["type"] == "thinking" || !e.Background && (string?)d["status"] == "in_progress") return value;
        }
        return latest;
    }
}
