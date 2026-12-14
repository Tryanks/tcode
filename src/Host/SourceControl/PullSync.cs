using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Tcode.Host.Forges;

namespace Tcode.Host;

public sealed partial class SourceControlModule
{
    private static readonly Regex MergeCommand = new(@"\b(?:(?:gh|tea)\s+pr|glab\s+mr)\s+(?:merge|close)\b",
        RegexOptions.CultureInvariant | RegexOptions.NonBacktracking, TimeSpan.FromMilliseconds(200));
    private readonly HashSet<string> mergeCommands = [];
    private readonly Dictionary<PullKey, long> lastSync = [];
    private readonly Dictionary<PullKey, long> lastActivity = [];
    private readonly Dictionary<(string? Project, string Host), long> hold = [];
    private readonly Dictionary<(string Id, PullKey Key), int> readFailures = [];

    private void ObserveCommand(SessionState session, AgentEvent message)
    {
        if (message.Kind is AgentKind.ItemStarted or AgentKind.ItemCompleted &&
            message.Fields["content"].Field("kind") == "command_execution" &&
            message.Fields["content"].Field("command") is { } command && MergeCommand.IsMatch(command))
            mergeCommands.Add(session.Id);
        if (message.Kind is AgentKind.TurnCompleted or AgentKind.TurnCheckpoint && mergeCommands.Remove(session.Id))
            foreach (var link in PullRequestLinks.Visible(session).Where(link => link["snapshot"].Field("state") == "open"))
                RequestPull(PullKey.Parse(link["key"]));
    }

    private void StartPullSync()
    {
        ResumeStacks();
        Track(SyncLoopAsync(host.Stopping));
    }

    private async Task SyncLoopAsync(CancellationToken cancel)
    {
        long next = 0;
        while (!cancel.IsCancellationRequested)
        {
            var now = Wire.Now / 1000;
            bool periodic = now >= next;
            if (periodic) next = now + 60;
            try
            {
                if (periodic) ReconcileStacks();
                await SyncPullsAsync(periodic, cancel);
            }
            catch (OperationCanceledException) when (cancel.IsCancellationRequested) { return; }
            catch (Exception ex) { Console.Error.WriteLine($"Could not synchronize pull requests: {ex.Message}"); }
            await pullWake.WaitAsync(TimeSpan.FromSeconds(Math.Clamp(next - Wire.Now / 1000, 1, 60)), cancel);
        }
    }

    private sealed record PullTarget(SessionState Session, JsonObject Link, string? WatchStart);

    internal async Task SyncPullsAsync(bool periodic, CancellationToken cancel)
    {
        var now = Wire.Now / 1000;
        var requested = requestedPulls.ToHashSet();
        requestedPulls.Clear();
        var groups = host.Sessions.Values.Where(session => session.Meta["archived_at"] == null)
            .SelectMany(session => PullRequestLinks.Visible(session).Select(link =>
                new PullTarget(session, link, Paused(session) ? null : link["watch"].Field("started_at"))))
            .GroupBy(target => PullKey.Parse(target.Link["key"])).ToDictionary(group => group.Key, group => group.ToArray());
        if (periodic)
        {
            foreach (var key in lastSync.Keys.Where(key => !groups.ContainsKey(key)).ToArray()) lastSync.Remove(key);
            foreach (var key in lastActivity.Keys.Where(key => !groups.ContainsKey(key)).ToArray()) lastActivity.Remove(key);
            foreach (var id in readFailures.Keys.Where(id => !groups.ContainsKey(id.Key)).ToArray()) readFailures.Remove(id);
            foreach (var id in hold.Keys.Where(id => hold[id] <= now).ToArray()) hold.Remove(id);
        }
        foreach (var batch in groups.Chunk(4))
        {
            cancel.ThrowIfCancellationRequested();
            var tasks = new List<Task>();
            foreach (var (key, targets) in batch)
            {
                bool forced = requested.Contains(key);
                if (!forced && !periodic) continue;
                if (targets.All(target => hold.GetValueOrDefault((target.Session.ProjectId, key.Host)) > now))
                {
                    if (forced) requestedPulls.Add(key);
                    continue;
                }
                bool due = targets.Any(target =>
                {
                    if (target.WatchStart != null || target.Link["snapshot"] == null) return true;
                    if (PullRequestLinks.Settled(target.Session)) return false;
                    return target.Link["snapshot"].Field("state") switch
                    {
                        "open" => true, "closed" => now - lastSync.GetValueOrDefault(key) >= 900, _ => false
                    };
                });
                if (forced || due) tasks.Add(SyncOneAsync(key, targets, forced, cancel));
            }
            await Task.WhenAll(tasks);
        }
    }

    private bool Live(PullTarget target, PullKey key) => host.Sessions.GetValueOrDefault(target.Session.Id) == target.Session &&
        target.Session.Meta["archived_at"] == null && PullRequestLinks.Find(target.Session, key) == target.Link;

    private static bool Watching(PullTarget target) => target.WatchStart != null && !Paused(target.Session) &&
        target.Link["watch"].Field("started_at") == target.WatchStart;

    private async Task SyncOneAsync(PullKey key, PullTarget[] targets, bool forced, CancellationToken cancel)
    {
        try
        {
            var forge = await OpenPullAsync(key, cancel);
            var current = await Task.Run(forge.ObserveAsync, cancel);
            var now = Wire.Now / 1000;
            lastSync[key] = now;
            var state = current.Snapshot.Required("state");
            ReconcileStacks(key, state);
            JsonObject? conversation = null;
            string? viewer = null;
            ForgeFailure? watchError = null;
            var detail = current;
            var watched = targets.Where(Watching).Where(target => target.Link["watch"]?["pending_wake"].Yes("last") != true).ToArray();
            if (state == "open" && watched.Length > 0)
            {
                try
                {
                    detail = await Task.Run(forge.WatchAsync, cancel);
                    if (forced || now - lastActivity.GetValueOrDefault(key) >= 120 ||
                        watched.Any(target => target.Link["snapshot"].Field("updated_at") != current.Snapshot.Field("updated_at")))
                    {
                        var raw = await forge.ViewerAsync();
                        viewer = raw.Field("login") ?? raw.Field("username") ?? raw.Field("nickname") ?? raw.Field("providerDisplayName")
                            ?? raw.Field("displayName") ?? raw.Field("display_name");
                        conversation = await Task.Run(forge.ActivityAsync, cancel);
                        lastActivity[key] = now;
                    }
                }
                catch (ForgeFailure error)
                {
                    watchError = error;
                    lastActivity.Remove(key);
                }
            }
            foreach (var target in targets)
            {
                if (!Live(target, key)) continue;
                var (session, link, _) = target;
                var old = link["snapshot"]?.DeepClone();
                if (old != null) old["synced_at"] = current.Snapshot["synced_at"]?.DeepClone();
                bool changed = !JsonNode.DeepEquals(old, current.Snapshot) || !JsonNode.DeepEquals(link["stack"], current.Stack)
                    || link["sync_error"] != null;
                if (changed)
                {
                    link["snapshot"] = current.Snapshot.DeepClone();
                    link["stack"] = current.Stack.DeepClone();
                    link.Remove("sync_error");
                }
                if (!PullRequestLinks.Settled(session) && session.Meta["native_subagent"] == null &&
                    current.Stack["stack"] is JsonObject native)
                {
                    foreach (var sibling in PullRequestLinks.LayerKeys(native, key))
                    {
                        if (!PullRequestLinks.Add(session, sibling, sibling.Page("github"), "stack", false)) continue;
                        PullRequestLinks.Find(session, sibling)!["stack"] = current.Stack.DeepClone();
                        changed = true;
                        RequestPull(sibling);
                    }
                }
                if (watchError == null) readFailures.Remove((session.Id, key));
                if (Watching(target))
                {
                    if (link["watch"]?["pending_wake"] is JsonObject pending && pending.Yes("last"))
                        Track(DeliverWakeAsync(session, key, pending));
                    else if (watchError != null)
                    {
                        if (watchError.RetryAt is { } retry) hold[(session.ProjectId, key.Host)] = retry;
                        changed |= FailedWatch(target, key, watchError.Reason);
                    }
                    else changed |= RecordWatch(session, key, link, WatchReport.Evaluate(link, detail, viewer, conversation));
                }
                if (changed) PullChanged(session);
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { throw; }
        catch (Exception ex)
        {
            var failure = ex as ForgeFailure;
            var reason = failure?.Reason switch
            {
                "rate_limited" or "no_credential" or "not_found" or "host_disabled" => failure.Reason,
                _ => "failed"
            };
            var syncError = new JsonObject { ["reason"] = reason };
            if (failure?.RetryAt != null) syncError["retry_at"] = failure.RetryAt;
            foreach (var target in targets)
            {
                if (!Live(target, key)) continue;
                var (session, link, _) = target;
                if (failure?.RetryAt is { } retry) hold[(session.ProjectId, key.Host)] = retry;
                bool changed = link["snapshot"] == null && !JsonNode.DeepEquals(link["sync_error"], syncError);
                if (changed) link["sync_error"] = syncError.DeepClone();
                if (Watching(target)) changed |= FailedWatch(target, key, reason);
                if (changed) PullChanged(session);
            }
            if (failure == null) Console.Error.WriteLine($"Cannot update {key}: {ex.Message}");
        }
    }

    private bool FailedWatch(PullTarget target, PullKey key, string reason)
    {
        var (session, link, _) = target;
        if (link["watch"]?["pending_wake"] is JsonObject pending) Track(DeliverWakeAsync(session, key, pending));
        if (reason == "rate_limited" || link["watch"]?["pending_wake"].Yes("last") == true) return false;
        var identity = (session.Id, key);
        var failures = readFailures.GetValueOrDefault(identity) + 1;
        readFailures[identity] = failures;
        if (failures < WatchReport.FailureLimit) return false;
        readFailures.Remove(identity);
        return RecordWatch(session, key, link, WatchReport.End(link, "unreadable"));
    }

    private bool RecordWatch(SessionState session, PullKey key, JsonObject link, WatchReport report)
    {
        var pending = report.Record();
        bool changed = !JsonNode.DeepEquals(link["watch"], report.Watch);
        if (changed) link["watch"] = report.Watch;
        if (report.Notice != null)
        {
            host.Tools?.PullRequestChanged(session);
            host.Notify("toast", Wire.Tag("pull_request_watch", new JsonObject
            {
                ["session_id"] = session.Id, ["number"] = key.Number, ["notice"] = report.Notice
            }), session.Id);
        }
        if (pending != null) Track(DeliverWakeAsync(session, key, pending));
        return changed;
    }
}
