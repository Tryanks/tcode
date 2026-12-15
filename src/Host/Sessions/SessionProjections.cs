using System.Text;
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
            return Projection(call, r.Status, "session_status_replaced");
        });
        host.Topic("session_plan", call =>
        {
            var r = Thread(call.SessionId);
            RequireVisible(r, call.Peer);
            return Projection(call, r.State.Plan, "session_plan_replaced");
        });
        host.Query("archived_sessions", call =>
        {
            var archived = All().Where(r => Visible(r, call.Peer) && Archived(r))
                .OrderByDescending(r => Int(r.Meta["archived_at"])).ThenBy(r => r.Id, StringComparer.Ordinal).ToArray();
            return Wire.Tag("archived_sessions", new JsonObject
            {
                ["sessions"] = CloneRows(archived.Select(r => r.Meta)),
                ["worktree_shared"] = Shared(archived, call.Peer), ["revision"] = Revision(call.Peer)
            });
        });
        host.Query("settled_sessions", SettledPage);
        host.Query("find_settled_sessions", SettledPage);
        host.Query("thread_family", call =>
        {
            var root = Lead(Thread(call.SessionId));
            RequireVisible(root, call.Peer);
            if (Archived(root)) throw new ProtocolException("unknown_session", "The thread is archived.");
            return Wire.Tag("thread_family", Page(Family(root).Where(r => !Archived(r) && Visible(r, call.Peer)), call.Peer));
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
        Rune[] query = ((string?)call.Args["query"] ?? "").ToLowerInvariant().EnumerateRunes().ToArray();
        var limit = Math.Clamp(RequiredInt(call.Args, "limit"), 0, int.MaxValue);
        var rows = All().Where(r => Roster(r) && Settled(r.Meta) && Visible(r, call.Peer))
            .Where(r => (project == null || r.State.ProjectId == project)
                && (r.State.ProjectId == null || !Has(call.Args["scope"]?["except_projects"], r.State.ProjectId)))
            .Where(r => before == null || SettledAt(r) < before || SettledAt(r) == before && string.CompareOrdinal(r.Id, beforeId) > 0)
            .Select(r => (Session: r, Rank: Score((string?)r.Meta["title"] ?? "", query)))
            .Where(match => match.Rank != null)
            .OrderByDescending(match => match.Rank).ThenByDescending(match => SettledAt(match.Session))
            .ThenBy(match => match.Session.Id, StringComparer.Ordinal).Take((int)limit).Select(match => match.Session);
        return Wire.Tag("settled_sessions", Page(rows, call.Peer));
    }

    private static int? Score(string text, Rune[] query)
    {
        if (query.Length == 0) return 0;
        int score = 0, q = 0, previous = -1, i = -1;
        foreach (var rune in text.EnumerateRunes())
        {
            ++i;
            if (Rune.ToLowerInvariant(rune) != query[q]) continue;
            score += previous < 0 ? Math.Max(0, 5 - i) : previous + 1 == i ? 10 : 1;
            previous = i;
            if (++q == query.Length) return score;
        }
        return null;
    }

    private JsonObject Page(IEnumerable<Resident> source, HostPeer peer)
    {
        var rows = source.ToArray();
        var activity = new JsonObject();
        foreach (var r in rows) activity[r.Id] = Activity(r);
        return new()
        {
            ["sessions"] = CloneRows(rows.Select(r => r.Meta)),
            ["activity"] = activity,
            ["worktree_shared"] = Shared(rows, peer)
        };
    }

    private JsonArray Shared(IEnumerable<Resident> rows, HostPeer peer)
    {
        var owners = rows.Where(r => r.Meta["worktree"] != null).ToArray();
        if (owners.Length == 0) return [];
        Dictionary<string, string?> paths = new(WorkspaceAccess.PathComparer);
        Dictionary<string, string?> branches = new(StringComparer.Ordinal);
        foreach (var r in All().Where(row => Visible(row, peer)))
        {
            for (string? dir = Path.TrimEndingDirectorySeparator(r.State.Cwd); !string.IsNullOrEmpty(dir); dir = Path.GetDirectoryName(dir))
                Claim(paths, dir, r.Id);
            Claim(branches, (string?)r.Meta["worktree"]?["branch"], r.Id);
            foreach (var tree in Rows(r.Meta["other_worktrees"]))
            {
                Claim(paths, (string?)tree["path"], r.Id);
                Claim(branches, (string?)tree["branch"], r.Id);
            }
        }
        return Strings(owners.Where(r => paths[Path.TrimEndingDirectorySeparator(r.State.Cwd)] != r.Id ||
            (string?)r.Meta["worktree"]?["branch"] is { } branch && branches[branch] != r.Id)
            .Select(r => r.Id).Order(StringComparer.Ordinal));

        static void Claim(Dictionary<string, string?> map, string? key, string owner)
        {
            if (key != null && !map.TryAdd(key, owner) && map[key] != owner) map[key] = null;
        }
    }

    private bool AffectsArchive(Resident r)
    {
        foreach (var item in All())
        {
            if (item == r || !Archived(item) || item.Meta["worktree"] is not JsonObject worktree) continue;
            var branch = (string?)worktree["branch"];
            if (Used(r.State.Cwd, (string?)r.Meta["worktree"]?["branch"], r.Meta["other_worktrees"]) ||
                Used(r.PreviousCwd, r.PreviousBranch, r.PreviousCheckouts)) return true;

            bool Used(string? path, string? name, JsonNode? other)
                => path != null && (WorkspaceAccess.Within(item.State.Cwd, path) || branch != null && name == branch ||
                    Rows(other).Any(w => WorkspaceAccess.PathComparer.Equals((string?)w["path"], item.State.Cwd) ||
                        branch != null && (string?)w["branch"] == branch));
        }
        return false;
    }

    private void ObserveWorkspace(Resident r)
    {
        string cwd = r.State.Cwd;
        string? branch = (string?)r.Meta["worktree"]?["branch"];
        var others = r.Meta["other_worktrees"] as JsonArray;
        if (cwd == r.PreviousCwd && branch == r.PreviousBranch && JsonNode.DeepEquals(others, r.PreviousCheckouts)) return;
        if (started && (Archived(r) || AffectsArchive(r))) ArchiveChanged([r]);
        r.PreviousCwd = cwd;
        r.PreviousBranch = branch;
        r.PreviousCheckouts = others?.DeepClone().AsArray();
    }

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
        s["branches"] ??= new JsonArray();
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
        s["side_questions"] = Flag(caps["side_questions"]) && r.History.Turns.Count != 0;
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
            var name = (item.Content["command"] ?? item.Content["description"] ?? item.Content["name"])?.ToString();
            if (string.IsNullOrWhiteSpace(name)) name = (string?)item.Content["agent_type"] ?? item.Id;
            var task = new JsonObject
            {
                ["id"] = item.Id, ["item_id"] = item.Id, ["started_at"] = item.StartedAt ?? 0,
                ["name"] = name,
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
            if ((string?)item.Content["summary"] is { } text && SingleLine(text) is { Length: > 0 } summary)
            {
                var prefix = PrefixRunes(summary, 240);
                agent["preview"] = prefix == summary ? summary : prefix + "…";
            }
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
        bool working = r.HasWork || !r.StartFailed &&
            Rows(r.Queue).Any(q => (string?)q["origin"] == "human" && q["due"] == null);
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
            else if ((child.History.Running || HoldsParent(child)) &&
                !Rows(r.Status["background_tasks"]).Any(t => (string?)t["task"]?["item_id"] == (string?)child.Meta["native_subagent"]))
                agents++;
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

    private static string ActivityText(JsonNode? node) => PrefixRunes(SingleLine(node?.ToString() ?? ""), 160);

    private static string? Argument(JsonNode? input)
    {
        if (input is JsonValue value && value.TryGetValue<string>(out _))
            return ActivityText(input) is { Length: > 0 } text ? text : null;
        if (input is not JsonObject fields) return null;
        string? number = null;
        foreach (var (_, field) in fields)
        {
            if (field is not JsonValue scalar) continue;
            if (scalar.TryGetValue<string>(out _) && ActivityText(scalar) is { Length: > 0 } target) return target;
            if (scalar.GetValueKind() == JsonValueKind.Number) number ??= scalar.ToString();
        }
        return number;
    }

    private static string? OtherArgument(JsonNode? summary)
    {
        if (summary == null) return null;
        string text = summary.ToString().Trim();
        if (text.StartsWith('{'))
        {
            try
            {
                if (JsonNode.Parse(text) is JsonObject values)
                {
                    values.Remove("type");
                    values.Remove("id");
                    return Argument(values);
                }
            }
            catch (Exception error) when (error is JsonException or ArgumentException)
            {
                return ActivityText(summary);
            }
        }
        return text.Length == 0 ? null : ActivityText(summary);
    }

    private static JsonObject ToolActivity(JsonObject data)
    {
        var family = data["family"] as JsonObject;
        var type = family?["type"]?.ToString();
        if (type == "read") return Wire.Tag("read", new JsonObject { ["path"] = ActivityText(family?["path"]) });
        if (type == "web_search") return Wire.Tag("web_search", new JsonObject { ["query"] = ActivityText(family?["query"]) });
        JsonNode? subject = type switch
        {
            "search" => family?["pattern"] ?? family?["path"],
            "question" => Rows(family?["questions"]).FirstOrDefault()?["question"],
            "fetch" => family?["url"],
            "load_tools" => family?["query"],
            "skill" => family?["name"],
            "image_generation" => family?["prompt"],
            "review" => family?["action"],
            _ => null
        };
        return Wire.Tag("tool", new JsonObject
        {
            ["name"] = ActivityText(data["name"]),
            ["target"] = subject == null ? Argument(data["input"]) : ActivityText(subject)
        });
    }

    private static JsonObject? Latest(Resident r)
    {
        if (!r.History.Running) return null;
        JsonObject? latest = null;
        for (int i = r.History.Entries.Count - 1; i >= 0; --i)
        {
            var e = r.History.Entries[i];
            if (e.Turn != r.History.Turns.Count - 1) break;
            var d = e.Content;
            JsonObject? value = e.Kind switch
            {
                "reasoning" or "plan_mode_entered" => Wire.Tag("thinking"),
                "assistant_message" or "plan" => Wire.Tag("writing"),
                "command_execution" => Wire.Tag("command", new JsonObject { ["text"] = ActivityText(d["command"]) }),
                "file_change" => Wire.Tag("edit", new JsonObject { ["path"] = Rows(d["changes"]).FirstOrDefault()?["path"] is { } p ? ActivityText(p) : null }),
                "subagent" => Wire.Tag("subagent", new JsonObject { ["description"] = ActivityText(d["description"]) }),
                "image_read" => Wire.Tag("read", new JsonObject { ["path"] = ActivityText(d["path"]) }),
                "web_search" => Wire.Tag("web_search", new JsonObject { ["query"] = ActivityText(d["query"]) }),
                "tool_call" => ToolActivity(d),
                "other" => Wire.Tag("other", new JsonObject { ["kind"] = ActivityText(d["provider_kind"]), ["summary"] = OtherArgument(d["summary"]) }),
                _ => null
            };
            if (value == null) continue;
            latest ??= value;
            if ((string?)latest["type"] == "thinking" || !e.Background && (string?)d["status"] == "in_progress") return value;
        }
        return latest;
    }
}
