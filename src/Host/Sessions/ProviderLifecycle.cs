using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private void Wake(Resident r)
    {
        if (!Alive(r) || r.Mirror || Archived(r) || InTransit(r) || r.Queue.Count == 0 || r.StartFailed || r.Held ||
            r.Meta["pending_relay"] != null || r.PendingRewind != null || r.DispatchBlocked) return;
        if (r.Pumping) { r.ResumePump = true; return; }
        r.Pumping = true;
        Track(r, Pump(r));
    }

    private bool Ready(Resident r) => Alive(r) && !Archived(r) && !InTransit(r) && !r.Turn && !r.History.Running && !r.StartFailed &&
        !r.DispatchBlocked && r.PendingRewind == null && r.Applying == null && r.Meta["pending_relay"] == null &&
        r.Delivery == null && !r.Held && !r.Preparing && (r.State.ProjectId == null || !movingProjects.Contains(r.State.ProjectId));

    private JsonObject? NextMessage(Resident r)
        => Rows(r.Queue).FirstOrDefault(q => (q["due"] == null || Int(q["due"]) <= Wire.Now) && Allowed(r, (string?)q["space"]));

    private async Task Pump(Resident r)
    {
        await Task.Yield();
        try
        {
            while (Ready(r) && NextMessage(r) is { } item)
            {
                if (r.Retiring is { } retiring)
                {
                    await retiring;
                    continue;
                }
                ValidateSelection(r);
                string? space = (string?)item["space"];
                if (r.Process != null && r.BoundSpace != space && RestartBlocked(r)) break;
                Put(r.Extras, "turn_space", space);
                if (r.Process == null)
                {
                    await EnsureStarted(r);
                    continue;
                }
                bool restart = NeedsRestart(r, out var apply);
                if (restart && !RestartBlocked(r))
                {
                    await StopAsync(r.State, host.Stopping);
                    continue;
                }
                if (apply != null)
                {
                    r.Applying = apply;
                    Signal(r);
                    await Live(r).SendAsync(new(SessionVerb.ApplySettings, Copy(apply)), host.Stopping);
                    break;
                }
                if (r.Binding != null && r.Binding.Cwd != r.State.Cwd && Flag(Caps(r.Provider)["session_move"]) &&
                    r.Meta["moved_from"] == null)
                {
                    var binding = r.Binding;
                    var cwd = r.State.Cwd;
                    await Live(r).SendAsync(new(SessionVerb.MoveTo, new() { ["cwd"] = cwd }), host.Stopping);
                    if (r.Binding == binding) r.Binding = binding with { Cwd = cwd };
                    continue;
                }
                if (restart && r.Binding?.Provider != r.Provider) break;
                r.Process.RequireInputAllowed();
                var text = NativeSkill(r, OutgoingText(r, item));
                item.Remove("due");
                Put(item, "kept_settings", restart ? true : null);
                r.Delivery = item;
                r.StoppingSince = null;
                Signal(r);
                await Live(r).SendAsync(new(SessionVerb.SendTurn, new()
                {
                    ["delivery_id"] = item["id"]?.DeepClone(), ["text"] = text,
                    ["options"] = item["options"]?.DeepClone() ?? new JsonObject(),
                    ["attachments"] = item["attachments"]?.DeepClone() ?? new JsonArray()
                }), host.Stopping);
                break;
            }
        }
        catch (OperationCanceledException) when (!Alive(r) || r.Retiring != null || host.Stopping.IsCancellationRequested) { }
        catch (Exception error)
        {
            if (!Alive(r)) return;
            r.StartFailed = true;
            r.Delivery = null;
            r.Applying = null;
            if (r.Process == null)
            {
                host.Append(r.State, new(AgentKind.ProviderStartFailed, new() { ["error"] = error.Message }));
                if (r.Child) FailReport(r, error.Message);
            }
            else await StopAsync(r.State, host.Stopping);
            host.Notify("error", Wire.Tag("external", error.Message), r.Id);
        }
        finally
        {
            r.Pumping = false;
            if (Alive(r))
            {
                Signal(r);
                if (r.ResumePump)
                {
                    r.ResumePump = false;
                    Wake(r);
                }
            }
        }
    }

    private bool RestartBlocked(Resident r)
        => r.TaskCount != 0 || r.Turn || r.Delivery != null || Children(r).Any(c => c.Mirror && c.History.Running);

    private bool NeedsRestart(Resident r, out JsonObject? apply)
    {
        apply = null;
        if (r.Binding is not { } live || r.Process == null) return false;
        var m = r.Meta;
        var caps = Caps(r.Provider);
        if (r.Process.ConfigurationChanged || live.Provider != r.Provider || live.ProfileId != (string?)m["profile_id"] ||
            live.AcpAgentId != (string?)m["acp_agent_id"] || r.BoundSpace != (string?)r.Extras["turn_space"] ||
            live.Cwd != r.State.Cwd && (!Flag(caps["session_move"]) || m["moved_from"] != null) ||
            r.LaunchedBrief != CollaborationBrief(r)) return true;
        if (live.Model == (string?)m["model"] && !ChangedOptions(r, Flag(caps["per_turn_effort"]))) return false;
        if (!Flag(caps["live_settings"])) return true;
        foreach (var descriptor in Rows(Descriptors(r)))
        {
            string key = descriptor.Required("id");
            var actual = Value(live.Options, key);
            var requested = Value(m["option_selections"], key);
            if (!JsonNode.DeepEquals(actual, requested) && (RestartRequired(descriptor, actual) ||
                RestartRequired(descriptor, requested))) return true;
        }
        var settings = new JsonObject
        {
            ["model"] = m["model"]?.DeepClone(), ["option_selections"] = m["option_selections"]?.DeepClone() ?? new JsonArray()
        };
        if (JsonNode.DeepEquals(settings, r.Refused)) return true;
        apply = settings;
        return false;
    }

    private void SettingsApplied(Resident r, bool success)
    {
        if (r.Applying is not { } settings || r.Binding == null) return;
        r.Applying = null;
        if (success)
        {
            r.Binding = r.Binding with
            {
                Model = (string?)settings["model"], Options = (JsonArray?)settings["option_selections"]?.DeepClone()
            };
            r.Refused = null;
        }
        else r.Refused = settings;
        Signal(r);
        Wake(r);
    }

    private async Task EnsureStarted(Resident r)
    {
        if (r.Retiring is { } retiring) await retiring;
        if (!Alive(r)) throw new OperationCanceledException();
        if (r.Process != null) return;
        if (r.Launch != null)
        {
            await r.Launch;
            return;
        }
        long generation = ++r.Generation;
        var lifetime = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
        r.Lifetime = lifetime;
        var launch = Launch(r, generation, lifetime.Token);
        r.Launch = launch;
        Signal(r);
        try { await launch; }
        finally
        {
            if (r.Launch == launch)
            {
                r.Launch = null;
                if (r.Process == null && r.Lifetime == lifetime)
                {
                    r.Lifetime = null;
                    lifetime.Dispose();
                }
                Signal(r);
            }
        }
    }

    private async Task Launch(Resident r, long generation, CancellationToken cancel)
    {
        await Task.Yield();
        cancel.ThrowIfCancellationRequested();
        var providers = host.Providers ?? throw Unavailable("No provider runtime is registered.");
        if (WorktreeDraft(r))
        {
            var git = host.Git ?? throw Unavailable("Worktree support is unavailable.");
            r.Preparing = true;
            Signal(r);
            try { await git.CreateWorktreeAsync(r.State, (string?)r.Extras["workspace"]?["base"], cancel); }
            finally { r.Preparing = false; }
        }
        cancel.ThrowIfCancellationRequested();
        CommitDraft(r);
        ValidateSelection(r);
        if (!Allowed(r, (string?)r.Extras["turn_space"])) throw Unavailable("This space no longer permits the selected provider.");
        if (!await Task.Run(() => Directory.Exists(r.State.Cwd), cancel))
            throw new ProtocolException("invalid_cwd", $"{r.State.Cwd} is not a directory on this host.");
        var tools = host.Tools;
        try
        {
            var servers = tools == null ? null : await tools.AttachAsync(r.State, cancel);
            cancel.ThrowIfCancellationRequested();
            var m = r.Meta;
            var brief = CollaborationBrief(r);
            var extras = new JsonObject();
            foreach (var key in new[] { "resume_cursor", "pending_fork" }) Put(extras, key, m[key]);
            Put(extras, "transfer_from_profile_id", m["session_transfer_from"]);
            var worktrees = Rows(m["other_worktrees"]).Select(w => w.Required("path"));
            if (m["worktree"] != null) worktrees = worktrees.Prepend(r.State.Cwd);
            extras["worktrees"] = Strings(worktrees);
            string? resume = m["resume_cursor"] switch
            {
                JsonObject cursor => (string?)(cursor["session_id"] ?? cursor["thread_id"] ?? cursor["id"]),
                JsonValue value when value.TryGetValue<string>(out var id) => id,
                _ => null
            };
            var launch = new ProviderLaunch(r.Id, r.Provider, r.State.Cwd, (string?)m["model"],
                (string?)m["profile_id"], (string?)m["acp_agent_id"], resume,
                (JsonArray?)m["option_selections"]?.DeepClone() ?? [], servers,
                tools?.LaunchInstructions(r.State, brief) ?? brief, extras);
            r.Extras["mcp_servers_attached"] = servers is { Count: > 0 };
            r.Binding = launch;
            r.LaunchedBrief = brief;
            r.BoundSpace = (string?)r.Extras["turn_space"];
            r.StartupEvents.Clear();
            var process = await providers.StartAsync(launch, message => host.Post(() =>
            {
                if (!Alive(r) || r.Generation != generation || cancel.IsCancellationRequested) return;
                if (r.Process == null) r.StartupEvents.Enqueue(message);
                else Receive(r.State, message);
            }), cancel);
            if (!Alive(r) || generation != r.Generation || cancel.IsCancellationRequested)
            {
                process.ForceStop();
                await process.DisposeAsync();
                throw new OperationCanceledException(cancel);
            }
            r.Process = process;
            r.StartFailed = false;
            while (r.Process == process && r.StartupEvents.TryDequeue(out var message)) Receive(r.State, message);
        }
        catch
        {
            r.StartupEvents.Clear();
            if (generation == r.Generation && r.Process == null)
            {
                r.Binding = null;
                if (tools != null) await tools.DetachAsync(r.Id);
            }
            throw;
        }
    }

    public Task StopAsync(SessionState session, CancellationToken cancel)
    {
        if (!sessions.TryGetValue(session.Id, out var r) || r.State != session) return Task.CompletedTask;
        if (r.Retiring != null) return r.Retiring;
        cancel.ThrowIfCancellationRequested();
        r.Generation++;
        r.Retiring = Retire(r);
        return r.Retiring;
    }

    private async Task Retire(Resident r)
    {
        var process = r.Process;
        var lifetime = r.Lifetime;
        var launching = r.Launch;
        r.Lifetime = null;
        r.Process = null;
        lifetime?.Cancel();
        await Task.Yield();
        try
        {
            if (launching != null) await launching.ConfigureAwait(ConfigureAwaitOptions.SuppressThrowing);
            if (process != null) await process.DisposeAsync();
        }
        finally
        {
            lifetime?.Dispose();
            r.Binding = null;
            r.BoundSpace = null;
            r.ConfirmedModel = null;
            r.ModelKnown = false;
            r.Confirmed = null;
            r.Refused = null;
            r.Delivery = null;
            r.Applying = null;
            r.TaskCount = 0;
            r.TaskList.Clear();
            r.TaskStops.Clear();
            r.ListedTasks.Clear();
            r.DecisionAuthors.Clear();
            r.Resolving.Clear();
            r.StoppingSince = null;
            r.IdleUntil = null;
            r.StartupEvents.Clear();
            try
            {
                if (host.Tools != null && (process != null || launching != null)) await host.Tools.DetachAsync(r.Id);
            }
            finally
            {
                if (Alive(r))
                {
                    if (!r.SwitchingForRewind) AbandonRewind(r);
                    CloseMirrors(r);
                    RequeueSteers(r);
                    if (r.History.Running) host.Append(r.State, new(AgentKind.TurnCompleted, new()
                    {
                        ["turn_id"] = r.History.Current?.ProviderId, ["status"] = "interrupted", ["usage"] = null
                    }));
                    r.History.MarkIdle();
                    r.Turn = false;
                    Signal(r);
                }
                r.Retiring = null;
            }
        }
    }
}
