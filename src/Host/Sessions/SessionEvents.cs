using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    public void Receive(SessionState session, AgentEvent message)
    {
        if (host.Sessions.GetValueOrDefault(session.Id) != session) return;
        var r = ResidentFor(session);
        if (!Alive(r) || RouteMirror(r, message)) return;
        var data = message.Fields;
        JsonObject? author = null;
        switch (message.Kind)
        {
            case AgentKind.TurnAccepted:
                AcceptDelivery(r, RequiredInt(data, "delivery_id"));
                return;
            case AgentKind.RewindPreviewed or AgentKind.RewindCompleted or AgentKind.RewindFailed
                or AgentKind.RewindUndone or AgentKind.RewindUndoFailed:
                RewindOutcome(r, message);
                return;
            case AgentKind.WorktreeRequested:
                Track(r, WorktreeRequest(r, data));
                return;
            case AgentKind.McpServersNotAttached:
                r.Extras["mcp_servers_attached"] = false;
                host.Tools?.RefreshDisclosure(session);
                Signal(r);
                return;
            case AgentKind.BackgroundTaskList:
                r.TaskList = (JsonArray?)data["tasks"]?.DeepClone() ?? [];
                var keys = new HashSet<string>();
                foreach (var task in Rows(r.TaskList))
                {
                    keys.Add(task.Required("id"));
                    if ((string?)task["item_id"] is { } item) r.ListedTasks.Add(item);
                }
                foreach (var stopped in r.TaskStops.Keys.Where(id => !keys.Contains(id)).ToArray())
                    r.TaskStops.Remove(stopped);
                Signal(r);
                return;
            case AgentKind.SettingsApplied:
                SettingsApplied(r, Flag(data["applied"]));
                return;
            case AgentKind.BackgroundTasksChanged:
                r.TaskCount = checked((int)RequiredInt(data, "count"));
                if (r.TaskCount == 0)
                {
                    Wake(r);
                    if (r.Child) SettleReport(r, "completed");
                }
                Signal(r);
                CheckSettlement(r);
                return;
            case AgentKind.SessionClosed:
                if (r.Meta["session_transfer_from"] != null && r.Binding?.ProfileId == (string?)r.Meta["profile_id"])
                {
                    r.Meta["resume_cursor"] = null;
                    r.Meta.Remove("pending_fork");
                }
                r.StartFailed = true;
                host.Append(session, message);
                if (r.Child) FailReport(r, (string?)data["reason"] ?? "The provider closed.");
                Track(r, StopAsync(session, host.Stopping));
                host.Notify("error", Wire.Tag("provider_closed", new JsonObject
                {
                    ["harness"] = ProviderLabel(r.Provider), ["reason"] = data["reason"]?.DeepClone()
                }), r.Id);
                return;
            case AgentKind.ProviderCommands:
                if (r.Binding == null || r.Binding.Provider == r.Provider)
                {
                    r.Extras["provider_commands"] = data["commands"]?.DeepClone() ?? new JsonArray();
                    r.Status["provider_commands"] = r.Extras["provider_commands"]!.DeepClone();
                    Signal(r);
                }
                return;
            case AgentKind.ProviderModels:
                ProjectSelection(r);
                Signal(r);
                return;
            case AgentKind.ProviderOptions:
                if (r.Binding == null || r.Binding.Provider == r.Provider)
                {
                    AdoptOptions(r, data);
                    Signal(r);
                }
                return;
            case AgentKind.SessionModel:
                r.ModelKnown = true;
                r.ConfirmedModel = (string?)data["model"];
                Signal(r);
                return;
            case AgentKind.SessionMoved:
                if (!FollowMove(r, data.Required("to"))) return;
                break;
            case AgentKind.SessionStarted:
                r.Meta["resume_cursor"] = data["resume"]?.DeepClone();
                if (r.Binding?.ProfileId == (string?)r.Meta["profile_id"]) r.Meta.Remove("session_transfer_from");
                r.Meta.Remove("pending_fork");
                r.ModelKnown = true;
                r.ConfirmedModel = (string?)data["model"];
                if (r.Meta["model"] == null && (r.Binding == null || r.Binding.Provider == r.Provider))
                {
                    r.Meta["model"] = r.ConfirmedModel;
                    if (r.Binding != null) r.Binding = r.Binding with { Model = r.ConfirmedModel };
                }
                break;
            case AgentKind.TurnStarted:
                r.Turn = true;
                r.IdleUntil = null;
                break;
            case AgentKind.TurnRetry:
                if (data["retry"] == null)
                {
                    r.Turn = false;
                    r.StoppingSince = null;
                }
                break;
            case AgentKind.TurnCompleted:
                if (r.History.Retry?["retry_at"] == null)
                {
                    r.Turn = false;
                    r.StoppingSince = null;
                    host.Tools?.CancelOperations(r.Id);
                }
                host.Git?.Refresh(session);
                break;
            case AgentKind.UsageLimitReached:
                LimitReached(r, RequiredInt(data, "resets_at"));
                break;
            case AgentKind.SteerAccepted or AgentKind.SteerRejected:
                ResolveSteer(r, data.Required("request_id"), message.Kind == AgentKind.SteerAccepted);
                return;
            case AgentKind.ApprovalResolved or AgentKind.UserInputResolved:
                string id = data.Required("request_id");
                r.Resolving.Remove(id);
                r.DecisionAuthors.Remove(id, out author);
                RecordChildDecision(r, message, author);
                break;
        }

        host.Append(session, message, author: author);
        switch (message.Kind)
        {
            case AgentKind.ItemStarted when r.Steers.Count > 0:
                BackgroundAwaited(r, data.Required("id"));
                break;
            case AgentKind.ApprovalRequested:
                if (!DeclineReviewed(r, data)) ChildQuestion(r, message);
                break;
            case AgentKind.UserInputRequested:
                r.Resolving.Remove(data.Required("request_id"));
                r.DecisionAuthors.Remove(data.Required("request_id"));
                ChildQuestion(r, message);
                break;
            case AgentKind.TurnCompleted when !r.Turn:
            case AgentKind.TurnRetry when data["retry"] == null:
                if (r.PendingRewind != null) ResumeRewind(r);
                else Wake(r);
                if (r.Child) SettleReport(r, r.Outcome ?? "completed");
                CheckSettlement(r, true);
                break;
            case AgentKind.ApprovalResolved or AgentKind.UserInputResolved or AgentKind.ProviderStartFailed:
                CheckSettlement(r);
                break;
        }
    }

    private bool DeclineReviewed(Resident r, JsonObject request)
    {
        if (r.Process == null || (string?)request["kind"]?["kind"] == "plan" ||
            r.Extras["turn_space"] is not { } space ||
            (string?)host.Remote?.Policy(space.ToString())?["approval"] != "reviewed_only") return false;
        string id = request.Required("id");
        if (r.Resolving.Contains(id)) return true;
        var reject = Rows(request["options"]).FirstOrDefault(o => (string?)o["kind"] == "reject_once");
        var args = new JsonObject
        {
            ["session_id"] = r.Id, ["request_id"] = id,
            ["decision"] = reject == null ? (JsonNode)"cancel" : new JsonObject { ["option"] = reject["id"]?.DeepClone() }
        };
        Track(r, Respond(r, new HostCall(HostPeer.Local, "respond_approval", args, host.Stopping), true));
        return true;
    }

    private bool FollowMove(Resident r, string cwd)
    {
        if (WorkspaceAccess.PathComparer.Equals(r.State.Cwd, cwd)) return false;
        var others = ArrayAt(r.Meta, "other_worktrees");
        if (r.Meta.Remove("worktree", out var old) && old is JsonObject info)
        {
            info["path"] = r.State.Cwd;
            others.Add(info);
        }
        var current = Rows(others).FirstOrDefault(w => WorkspaceAccess.PathComparer.Equals((string?)w["path"], cwd));
        if (current != null)
        {
            others.Remove(current);
            current.Remove("path");
            r.Meta["worktree"] = current;
        }
        r.Meta["cwd"] = cwd;
        r.Meta["updated_at"] = Seconds;
        r.Status["git_branch"] = null;
        r.Status["branches"] = new JsonArray();
        if (r.Binding != null) r.Binding = r.Binding with { Cwd = cwd };
        host.Git?.Refresh(r.State);
        return true;
    }

    private void LimitReached(Resident r, long at)
    {
        var profile = (string?)r.Meta["profile_id"] ?? ProviderCapabilities.Builtin(r.Provider);
        if (!limits.TryGetValue(profile, out var previous) || previous != at)
        {
            limits[profile] = at;
            host.Notify("notice", Wire.Tag("usage_limit_reached", new JsonObject { ["harness"] = ProviderLabel(r.Provider) }), r.Id);
        }
        if (!Flag(host.Settings["resume_on_limit_reset"])) return;
        long due = At(at, false);
        if (Rows(r.Queue).Any(q => Int(q["due"]) == due)) return;
        Enqueue(r, NewMessage(r, "Continue from where you left off.", "server", [], null, due));
    }

    private async Task WorktreeRequest(Resident r, JsonObject data)
    {
        long generation = r.Generation;
        var cancel = r.Lifetime?.Token ?? host.Stopping;
        JsonObject answer;
        try
        {
            var git = host.Git ?? throw Unavailable("Worktree support is unavailable.");
            answer = await git.HandleWorktreeAsync(r.State, data["request"]!.AsObject(), cancel);
        }
        catch (Exception error) when (!cancel.IsCancellationRequested)
        {
            answer = new JsonObject { ["kind"] = "refused", ["error"] = error.Message };
        }
        if (!Alive(r) || generation != r.Generation || r.Process == null || cancel.IsCancellationRequested) return;
        await r.Process.SendAsync(new(SessionVerb.RespondWorktree, new()
        {
            ["request_id"] = data["request_id"]?.DeepClone(), ["answer"] = answer.DeepClone()
        }), cancel);
    }
}
