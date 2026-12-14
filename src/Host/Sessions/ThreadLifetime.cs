using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private static ProtocolException Busy() => new("thread_busy", "Wait for this thread to finish first.");

    private void RegisterManagement()
    {
        host.Command("open_latest_session", call =>
            Wire.Tag("session_id", All().Where(r => Visible(r, call.Peer) && !Archived(r))
                .OrderByDescending(r => Int(r.Meta["updated_at"])).FirstOrDefault()?.Id));
        host.Command("delete_session", async call =>
        {
            var root = Thread(call.SessionId);
            RequireVisible(root, call.Peer);
            await Delete(Family(root).ToArray(), Flag(call.Args["remove_worktree"]), call.Cancel);
            return Wire.Unit();
        });
        host.Command("delete_project", async call =>
        {
            var id = call.Args.Required("project_id");
            var project = Project(id);
            if (!movingProjects.Add(id)) throw new ProtocolException("project_busy", "This project is already changing.");
            try
            {
                await Delete(All().Where(r => r.State.ProjectId == id).SelectMany(Family).Distinct().ToArray(), false, call.Cancel);
                host.Projects.Remove(id);
                ForgetProjectPreferences(id);
                if (project["icon_path"] is { } icon) await DeleteIcon(icon.ToString());
                return Wire.Unit();
            }
            finally { movingProjects.Remove(id); }
        });
        host.Command("mark_session_read", call => Visit(call, true));
        host.Command("mark_session_unread", call => Visit(call, false));
        host.Command("archive_session", Archive);
        host.Command("unarchive_session", Unarchive);
        host.Command("settle_children", call => SettleChildren(Writable(call)));
        host.Command("settle_session", call =>
        {
            var r = Writable(call, true);
            if (r.SettleBlocked) throw Busy();
            Settle(r, Seconds);
            return Wire.Unit();
        });
        host.Command("cancel_agent", async call =>
        {
            var r = Writable(call);
            if (!r.Child) throw new ProtocolException("not_agent", "This is not a dispatched child thread.");
            r.Meta["cancelled_at"] = Seconds;
            r.Meta.Remove("expectation");
            r.Queue.Clear();
            r.Steers.Clear();
            r.Delivery = null;
            await StopAsync(r.State, call.Cancel);
            r.Meta["updated_at"] = Seconds;
            Signal(r);
            if (Parent(r) is { } lead) CheckSettlement(lead);
            return Wire.Unit();
        });
        foreach (string command in new[]
        {
            "pin_session", "unpin_session", "reorder_pinned", "unsettle_session", "rename_session",
            "set_follow_up", "set_parked", "set_auto_settle", "dismiss_settle_suggestion", "revoke_self_settle"
        }) host.Command(command, ChangeThread);
        host.Command("regenerate_session_title", call =>
        {
            var r = Writable(call);
            RequestTitle(r, space: call.Peer.SpaceId);
            return Wire.Unit();
        });
        host.Command("cancel_title_generation", call =>
        {
            CancelTitle(call.SessionId);
            return Wire.Unit();
        });
    }

    private JsonObject Visit(HostCall call, bool read)
    {
        var r = Thread(call.SessionId);
        RequireVisible(r, call.Peer);
        var visited = ObjectAt(host.Settings, "last_visited");
        long through = read ? RequiredInt(call.Args, "through") : Math.Max(0, (Int(r.Meta["updated_at"]) ?? 0) - 1);
        if (read && Int(visited[r.Id]) >= through) return Wire.Unit();
        visited[r.Id] = through;
        host.Publish("settings", Wire.Tag("last_visited_changed", new JsonObject { [r.Id] = through }),
            sub => Visible(r, sub.Peer));
        Signal(r);
        return Wire.Unit();
    }

    private JsonObject ChangeThread(HostCall call)
    {
        var r = Writable(call, true);
        var m = r.Meta;
        var args = call.Args;
        long now = Seconds;
        switch (call.Type)
        {
            case "pin_session":
            case "reorder_pinned":
                var key = (string?)args["order_key"];
                if (key == "" || call.Type == "reorder_pinned" && key == null)
                    throw new ProtocolException("invalid_order_key", "An order key cannot be empty.");
                if (call.Type == "reorder_pinned" && (m["pinned_at"] == null || Settled(m)))
                    throw new ProtocolException("not_pinned", "This thread is not pinned.");
                if (m["pinned_at"] == null || call.Type == "reorder_pinned") Put(m, "pin_order", key);
                m["pinned_at"] ??= now;
                if (Settled(m)) Activate(m, now);
                break;
            case "unpin_session":
                m.Remove("pinned_at");
                m.Remove("pin_order");
                break;
            case "unsettle_session":
                Activate(m, now);
                break;
            case "rename_session":
                m["title"] = args.Required("title").Trim();
                CancelTitle(r.Id);
                break;
            case "set_auto_settle":
                Put(m, "auto_settle_disabled_at", Flag(args["enabled"]) ? null : now);
                break;
            case "set_follow_up":
                if (!Flag(args["on"])) m.Remove("follow_up");
                else
                {
                    var follow = ObjectAt(m, "follow_up");
                    follow["since"] ??= now;
                    var note = (string?)args["note"];
                    Put(follow, "note", string.IsNullOrWhiteSpace(note) ? null : note.Trim());
                }
                break;
            case "set_parked":
                if (Flag(args["parked"])) m["parked_at"] ??= now;
                else m.Remove("parked_at");
                break;
            case "dismiss_settle_suggestion":
                m["settle_suggestion_dismissed_at"] = now;
                break;
            case "revoke_self_settle":
                m.Remove("self_settle");
                break;
        }
        Refresh(r.State);
        return Wire.Unit();
    }

    private static void Activate(JsonObject m, long now)
    {
        if ((string?)m["settled_override"] == "active") return;
        m["settled_override"] = "active";
        m.Remove("settled_at");
        m["unsettled_at"] = now;
    }

    private static void Reactivate(Resident r, string origin)
    {
        if (origin == "human") r.Meta.Remove("self_settle");
        if (Settled(r.Meta)) r.Meta["unsettled_at"] = Seconds;
        foreach (var field in new[] { "settled_at", "settled_override", "cancelled_at" }) r.Meta.Remove(field);
    }

    private void EndWatches(Resident r)
    {
        foreach (var link in Rows(r.Meta["pull_requests"])) link.Remove("watch");
        r.Meta.Remove("pull_request_watches_paused");
        DiscardWakes(r.State, null);
    }

    private void Settle(Resident r, long at)
    {
        if (Archived(r) || r.SettleBlocked) return;
        var m = r.Meta;
        r.SettleDue = null;
        if (!Settled(m)) m["settled_at"] = at;
        m["settled_override"] = "settled";
        m.Remove("unsettled_at");
        EndWatches(r);
        m.Remove("pinned_at");
        m.Remove("pin_order");
        if (r.Process != null) Track(r, StopAsync(r.State, host.Stopping));
        host.Tools?.CloseSessionTerminals(r.State, false);
        Signal(r);
        if (Parent(r) is { } parent) CheckSettlement(parent);
    }

    private JsonObject SettleChildren(Resident parent)
    {
        JsonArray settled = [], skipped = [];
        foreach (var child in Children(parent).Where(c => c.Child).ToArray())
        {
            string state = Delivery(child, Execution(child, HoldsParent(child)));
            bool can = state == "awaiting_settle" && !child.SettleBlocked;
            if (can) Settle(child, Seconds);
            (can ? settled : skipped).Add(new JsonObject { ["thread_id"] = child.Id, ["delivery"] = can ? "settled" : state });
        }
        host.Remote?.SettleRemoteChildren(parent.State);
        return Wire.Tag("children_settled", new JsonObject { ["settled"] = settled, ["skipped"] = skipped });
    }

    private async Task<JsonObject> Archive(HostCall call)
    {
        var root = Thread(call.SessionId);
        RequireVisible(root, call.Peer);
        if (Archived(root)) return Wire.Unit();
        var family = Family(root).Where(r => !Archived(r)).ToArray();
        if (family.Any(r => r.HasWork)) throw Busy();
        var at = Seconds;
        var cascade = Id();
        foreach (var r in family)
        {
            r.Meta["archived_at"] = at;
            r.Extras["archive_cascade"] = cascade;
            if (r.Child && !Settled(r.Meta)) r.Meta["cancelled_at"] ??= at;
            EndWatches(r);
            r.Meta.Remove("control_watches");
            CancelTitle(r.Id);
            r.SettleDue = null;
        }
        RemoveWatches(family);
        ArchiveChanged(family);
        foreach (var r in family)
        {
            host.Tools?.CloseSessionTerminals(r.State, true);
            await StopAsync(r.State, host.Stopping);
            Signal(r);
        }
        return Wire.Unit();
    }

    private JsonObject Unarchive(HostCall call)
    {
        var root = Thread(call.SessionId);
        RequireVisible(root, call.Peer);
        if (Int(root.Meta["archived_at"]) is not { } at) return Wire.Unit();
        var cascade = (string?)root.Extras["archive_cascade"];
        var family = Family(root).Where(r => Int(r.Meta["archived_at"]) == at &&
            (cascade == null || (string?)r.Extras["archive_cascade"] == cascade)).ToArray();
        long now = Seconds;
        var visited = ObjectAt(host.Settings, "last_visited");
        foreach (var r in family)
        {
            if (Int(visited[r.Id]) >= Int(r.Meta["updated_at"])) visited[r.Id] = now;
            r.Meta.Remove("archived_at");
            r.Extras.Remove("archive_cascade");
            r.Meta["updated_at"] = now;
            if (r.Queue.Count > 0) Wake(r);
        }
        ArchiveChanged(family);
        host.NotifySettingsChanged();
        return Wire.Unit();
    }

    private void RemoveWatches(IEnumerable<Resident> removed)
    {
        var ids = removed.Select(r => r.Id).ToHashSet();
        foreach (var other in All())
        {
            if (other.Meta["control_watches"] is not JsonArray watches) continue;
            foreach (var watch in watches.OfType<JsonObject>().ToArray())
            {
                if (watch["thread_ids"] is not JsonArray list) continue;
                foreach (var item in list.Where(id => id != null && ids.Contains(id.ToString())).ToArray()) list.Remove(item);
                if (list.Count == 0) watches.Remove(watch);
            }
        }
    }

    private async Task Delete(Resident[] removing, bool removeWorktrees, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (removing.Any(r => r.Preparing || deleting.Contains(r.Id))) throw Busy();
        foreach (var r in removing) deleting.Add(r.Id);
        try
        {
            foreach (var r in removing)
            {
                CancelTitle(r.Id);
                host.Tools?.CloseSessionTerminals(r.State, true);
                await StopAsync(r.State, host.Stopping);
                if (r.Draft && !string.IsNullOrWhiteSpace((string?)r.Meta["draft_text"]))
                {
                    r.Queue.Clear();
                    r.Steers.Clear();
                    deletedDrafts.AddLast(new SessionState(r.Id) { Meta = Copy(r.Meta), Extras = Copy(r.Extras) });
                    while (deletedDrafts.Count > 8) deletedDrafts.RemoveFirst();
                }
            }
            RemoveWatches(removing);
            foreach (var r in removing)
            {
                var paths = Rows(r.Meta["other_worktrees"]).Select(w => w.Required("path")).ToList();
                if (r.Meta["worktree"] != null) paths.Add(r.State.Cwd);
                if (paths.Count != 0)
                {
                    if (removeWorktrees && host.Git != null) await host.Git.RemoveWorktreeAsync(r.State, host.Stopping);
                    else
                    {
                        var kept = ArrayAt(host.Extras, "kept_worktrees");
                        foreach (var path in paths.Where(path => !Has(kept, path))) kept.Add(path);
                    }
                }
                host.Sessions.Remove(r.Id);
                Detach(r);
                (host.Settings["last_visited"] as JsonObject)?.Remove(r.Id);
            }
            if (removing.Any(r => Archived(r) || AffectsArchive(r))) ArchiveChanged(removing);
            host.NotifySettingsChanged();
            await host.FlushAsync(host.Stopping);
            foreach (var r in removing)
            {
                try
                {
                    if (host.Git != null) await host.Git.CleanupUploadsAsync(r.Id, host.Stopping);
                    foreach (var kind in new[] { "attachments", "write-journals" })
                    {
                        string root = Path.Combine(host.DataDirectory, kind);
                        string path = Path.Combine(root, r.Id);
                        await Task.Run(() =>
                        {
                            if (!Directory.Exists(path)) return;
                            WorkspaceAccess.RequireUnder(root, path);
                            Directory.Delete(path, true);
                        }, host.Stopping);
                    }
                }
                catch (Exception error) when (error is IOException or UnauthorizedAccessException)
                {
                    host.Notify("error", Wire.Tag("delete_session", new JsonObject { ["error"] = error.Message }));
                }
            }
        }
        finally
        {
            foreach (var r in removing) deleting.Remove(r.Id);
            InvalidateIndex();
        }
    }

    private void CheckSettlement(Resident r, bool turnEnded = false)
    {
        EvaluateSettlement(r, turnEnded);
        Reschedule(r);
    }

    private void EvaluateSettlement(Resident r, bool turnEnded)
    {
        r.SettleDue = null;
        if (!Alive(r) || r.Draft || Archived(r) || Settled(r.Meta) || InTransit(r)) return;
        var m = r.Meta;
        var prs = Rows(m["pull_requests"]).Where(p => (string?)p["source"] != "dismissed").ToArray();
        if (m["self_settle"] is JsonObject grant)
        {
            if ((string?)grant["consent_quote"] is not { Length: > 0 } quote || string.IsNullOrWhiteSpace(quote) ||
                Rows(r.Extras["queue"]).Any(q => (string?)q["origin"] == "human"))
                m.Remove("self_settle");
            else if (!r.SettleBlocked)
            {
                var when = grant["when"];
                bool Match(string key, string state) => when is JsonObject condition &&
                    (string?)condition[key]?["url"] is { } url && prs.Any(link =>
                        ((string?)link["url"] == url || (string?)link["snapshot"]?["url"] == url)
                        && (string?)link["snapshot"]?["state"] == state);
                if (turnEnded && when?.ToString() == "end_of_turn" || Match("pr_merged", "merged") || Match("pr_closed", "closed"))
                {
                    m.Remove("self_settle");
                    Settle(r, Seconds);
                    host.Tools?.RecordSelfSettlement(r.State, quote);
                    return;
                }
            }
        }
        if ((string?)host.Settings["settlement_automation"] is "off" or "suggest" || r.SettleBlocked ||
            r.History.PendingInput != null || HoldsParent(r) || m["parent_session_id"] != null || m["settled_override"] != null ||
            m["pinned_at"] != null || m["auto_settle_disabled_at"] != null || m["follow_up"] != null || m["parked_at"] != null ||
            !Flag(m["pull_request_watches_paused"]) && prs.Any(p => p["watch"] != null))
            return;
        long? activity = r.ActivityTime;
        if (Int(m["settle_suggestion_dismissed_at"]) * 1000 >= (activity ?? 0)) return;
        var project = r.State.ProjectId is { } projectId
            ? host.Settings["project_settlement_overrides"]?[projectId] as JsonObject : null;
        var merged = Flag(project?["auto_settle_on_merge"] ?? host.Settings["auto_settle_on_merge"]);
        var latestState = "";
        long? latest = null;
        foreach (var link in prs)
        {
            if (link["snapshot"] is not JsonObject snapshot || (string?)snapshot["state"] is not ("merged" or "closed")) return;
            string? state = (string?)snapshot["state"];
            if (DateTimeOffset.TryParse((string?)snapshot[$"{state}_at"], CultureInfo.InvariantCulture,
                DateTimeStyles.RoundtripKind, out var at) && (latest == null || at.ToUnixTimeMilliseconds() > latest))
            {
                latest = at.ToUnixTimeMilliseconds();
                latestState = state;
            }
        }
        var created = (Int(m["created_at"]) ?? 0) * 1000;
        long now = Wire.Now;
        long due;
        if (latest >= Math.Max(r.LastHuman ?? 0, created) && (latestState == "closed" || merged))
            due = now;
        else
        {
            var selected = project?.ContainsKey("auto_settle_after_days") == true ? project : host.Settings;
            if (activity == null || selected.ContainsKey("auto_settle_after_days") && selected["auto_settle_after_days"] == null)
                return;
            double days = selected["auto_settle_after_days"] == null ? 3
                : double.Parse(selected["auto_settle_after_days"]!.ToString(), CultureInfo.InvariantCulture);
            if (days is < 1 or > 90) return;
            due = activity.Value + (long)TimeSpan.FromDays(days).TotalMilliseconds + 1;
        }
        if (r.LastMessage is { } sent && r.Outcome != "failed" && Math.Abs(now - sent) <= 120000 &&
            (r.LastStart ?? 0) < sent && (r.LastEnd ?? 0) < sent)
            due = Math.Max(due, sent + 120001);
        if (due <= now) Settle(r, (activity ?? created) / 1000);
        else r.SettleDue = due;
    }

    private void SetIdleDeadline(Resident r)
    {
        bool idle = r.Process != null && !r.HasWork && r.TaskCount == 0 && (r.Queue.Count == 0 || r.Held)
            && !r.History.PendingApprovals.Any() && r.History.PendingInput == null
            && !Children(r).Any(c => c.Mirror && c.History.Running);
        if (idle) r.IdleUntil ??= Wire.Now + 3600000;
        else r.IdleUntil = null;
        Reschedule(r);
    }

    private long? NextDue(Resident r)
    {
        if (Archived(r) || InTransit(r)) return null;
        long? scheduled = r.Held || r.StartFailed || r.Meta["pending_relay"] != null ? null :
            Rows(r.Extras["queue"]).Where(q => q != r.Delivery && q["due"] != null &&
                Allowed(r, (string?)q["space"])).Select(q => Int(q["due"])).Min();
        return new[] { scheduled, r.IdleUntil, r.SettleDue }.Min();
    }

    private readonly SortedSet<(long Time, string Id)> deadlines = new(Comparer<(long Time, string Id)>.Create((a, b) =>
        a.Time != b.Time ? a.Time.CompareTo(b.Time) : StringComparer.Ordinal.Compare(a.Id, b.Id)));

    private void Reschedule(Resident r)
    {
        long? next = Alive(r) ? NextDue(r) : null;
        if (r.Deadline == next) return;
        if (r.Deadline is { } old) deadlines.Remove((old, r.Id));
        if (next is { } time) deadlines.Add((time, r.Id));
        r.Deadline = next;
        ArmTimer();
    }

    private void ArmTimer()
    {
        if (!started || stopping || host.Stopping.IsCancellationRequested) return;
        long? deadline = deadlines.Count == 0 ? null : deadlines.Min.Time;
        if (timer != null && deadline == timerDue) return;
        timer?.Cancel();
        timer = null;
        if (deadline == null) return;
        timerDue = deadline.Value;
        timer = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
        var timerTask = WaitForDeadline(timer, timerDue);
        operations.Add(timerTask);
        _ = ForgetTimer(timerTask);
    }

    private async Task ForgetTimer(Task operation)
    {
        try { await operation; }
        finally { operations.Remove(operation); }
    }

    private async Task WaitForDeadline(CancellationTokenSource armed, long at)
    {
        try
        {
            await Task.Delay((int)Math.Clamp(at - Wire.Now, 1, 300000), armed.Token);
            if (armed != timer || stopping) return;
            timer = null;
            long now = Wire.Now;
            foreach (var entry in deadlines.TakeWhile(item => item.Time <= now).ToArray())
            {
                if (!sessions.TryGetValue(entry.Id, out var r) || !Alive(r))
                {
                    deadlines.Remove(entry);
                    continue;
                }
                if (NextDue(r) is not { } due || due > now) { Reschedule(r); continue; }
                foreach (var item in Rows(r.Extras["queue"]).Where(q => Int(q["due"]) <= now &&
                    Allowed(r, (string?)q["space"])))
                    item.Remove("due");
                if (!r.Held && r.Queue.Count > 0) Wake(r);
                if (r.SettleDue <= now) CheckSettlement(r);
                if (r.IdleUntil <= now && !r.HasWork)
                {
                    r.IdleUntil = null;
                    Track(r, StopAsync(r.State, host.Stopping));
                }
                Signal(r);
            }
            ArmTimer();
        }
        catch (OperationCanceledException) when (armed.IsCancellationRequested) { }
        catch (Exception error) { host.Notify("error", Wire.Tag("external", error.Message)); }
        finally
        {
            if (timer == armed) timer = null;
            armed.Dispose();
        }
    }
}
