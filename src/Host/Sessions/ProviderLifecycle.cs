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
                if (restart && (r.Process.ConfigurationChanged || r.Binding is not { } bound ||
                    bound.Provider != r.Provider || bound.ProfileId != (string?)r.Meta["profile_id"] ||
                    bound.AcpAgentId != (string?)r.Meta["acp_agent_id"] || bound.Cwd != r.State.Cwd ||
                    r.LaunchedBrief != CollaborationBrief(r))) break;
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
        catch (OperationCanceledException error) when (!Alive(r) || r.Retiring != null ||
            error.CancellationToken.IsCancellationRequested || host.Stopping.IsCancellationRequested) { }
        catch (Exception error)
        {
            if (!Alive(r)) return;
            r.StartFailed = true;
            r.Delivery = null;
            r.Applying = null;
            if (error is ProtocolException { Code: "worktree_add" })
            {
                r.Held = r.Queue.Count != 0;
                host.Notify("error", Wire.Tag("worktree_add", new JsonObject { ["error"] = error.Message }), r.Id);
                return;
            }
            if (r.Process == null)
            {
                host.Append(r.State, new(AgentKind.ProviderStartFailed, new() { ["error"] = error.Message }));
                if (r.Child) FailReport(r, error.Message);
                var notice = error is ProtocolException { Code: "invalid_cwd" or "workspace_unavailable" }
                    ? Wire.Tag("working_directory_missing", new JsonObject
                    {
                        ["session_id"] = r.Id, ["project_id"] = r.State.ProjectId, ["cwd"] = r.State.Cwd
                    })
                    : Wire.Tag("provider_start", new JsonObject
                    {
                        ["harness"] = ProviderLabel(r.Provider), ["error"] = error.Message
                    });
                host.Notify("error", notice, r.Id);
            }
            else
            {
                await StopAsync(r.State, host.Stopping);
                host.Notify("error", Wire.Tag("external", error.Message), r.Id);
            }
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
        if (live.Model == (string?)m["model"] && !ChangedOptions(r)) return false;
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
        if (InTransit(r)) throw Moving();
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
            r.Preparing = true;
            Signal(r);
            try
            {
                var git = host.Git ?? throw Unavailable("Worktree support is unavailable.");
                await git.CreateWorktreeAsync(r.State, (string?)r.Extras["workspace"]?["base"], cancel);
            }
            catch (Exception error) when (!cancel.IsCancellationRequested &&
                error is ProtocolException or IOException or UnauthorizedAccessException)
            {
                r.Extras.Remove("workspace");
                r.Status["draft_workspace"] = new JsonObject { ["kind"] = "local_checkout" };
                throw new ProtocolException("worktree_add", error.Message);
            }
            finally { r.Preparing = false; }
        }
        cancel.ThrowIfCancellationRequested();
        CommitDraft(r);
        ValidateSelection(r);
        if (!Allowed(r, (string?)r.Extras["turn_space"])) throw Unavailable("This space no longer permits the selected provider.");
        string cwd = r.State.Cwd;
        if (!await Task.Run(() => Directory.Exists(cwd), cancel))
            throw new ProtocolException("invalid_cwd", $"{cwd} is not a directory on this host.");
        var tools = host.Tools;
        try
        {
            var servers = tools == null ? null : await tools.AttachAsync(r.State, cancel);
            cancel.ThrowIfCancellationRequested();
            ValidateSelection(r);
            if (InTransit(r) || cwd != r.State.Cwd) throw Moving();
            if (!Allowed(r, (string?)r.Extras["turn_space"])) throw Unavailable("This space no longer permits the selected provider.");
            var m = r.Meta;
            var brief = CollaborationBrief(r);
            var extras = new JsonObject();
            foreach (var key in new[] { "resume_cursor", "pending_fork" }) Put(extras, key, m[key]);
            if (m["resume_cursor"] != null) Put(extras, "transfer_from_profile_id", m["session_transfer_from"]);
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
            void ReceiveCurrent(AgentEvent message) => host.Post(() =>
            {
                if (!Alive(r) || r.Generation != generation || r.Lifetime == null || cancel.IsCancellationRequested) return;
                if (r.Process == null) r.StartupEvents.Enqueue(message);
                else Receive(r.State, message);
            });
            IProviderSession process;
            try { process = await providers.StartAsync(launch, ReceiveCurrent, cancel); }
            catch (ProtocolException error) when (error.Code == "profile_transfer_failed" &&
                extras["transfer_from_profile_id"] != null && r.Generation == generation &&
                r.Provider == launch.Provider && (string?)m["profile_id"] == launch.ProfileId)
            {
                cancel.ThrowIfCancellationRequested();
                m["resume_cursor"] = null;
                m.Remove("pending_fork");
                m["handoff_due"] = true;
                extras.Remove("resume_cursor");
                extras.Remove("pending_fork");
                extras.Remove("transfer_from_profile_id");
                r.Binding = launch with { ResumeId = null };
                r.StartupEvents.Clear();
                Signal(r);
                process = await providers.StartAsync(r.Binding, ReceiveCurrent, cancel);
            }
            if (!Alive(r) || generation != r.Generation || cancel.IsCancellationRequested)
            {
                process.ForceStop();
                await process.DisposeAsync();
                throw new OperationCanceledException(cancel);
            }
            r.Process = process;
            r.StartFailed = false;
            while (r.Process == process && r.StartupEvents.TryDequeue(out var message)) Receive(r.State, message);
            if (r.Process == process && Permission(r) is { } permission)
            {
                string key = permission.Required("id");
                var selected = Value(r.Meta["option_selections"], key);
                var current = Value(r.Binding?.Options, key) ?? permission["default_value"];
                if (selected != null && !JsonNode.DeepEquals(selected, current) &&
                    !RestartRequired(permission, current) && !RestartRequired(permission, selected))
                    await process.SendAsync(new(SessionVerb.SetOption, new()
                    {
                        ["id"] = key, ["value"] = selected.DeepClone()
                    }), cancel);
            }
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
            if (launching != null)
                await launching.ConfigureAwait(ConfigureAwaitOptions.SuppressThrowing | ConfigureAwaitOptions.ContinueOnCapturedContext);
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
            ClearWithdrawnWakes(r);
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
                try
                {
                    ClosePreviews(r);
                    if (Alive(r))
                    {
                        if (!r.SwitchingForRewind && r.PendingRewind is { } pending)
                            FailRewind(r, pending, Failure("process_gone"));
                        CloseMirrors(r);
                        RequeueSteers(r);
                        if (r.History.Current is { Status: null } turn && (turn.Running || turn.ProviderId != null || r.Turn))
                            host.Append(r.State, new(AgentKind.TurnCompleted, new()
                            {
                                ["turn_id"] = turn.ProviderId ?? "", ["status"] = "interrupted", ["usage"] = null
                            }));
                        r.History.MarkIdle();
                        r.Turn = false;
                        r.Extras.Remove("callback_questions");
                        if (!r.SwitchingForRewind) r.Extras.Remove("turn_space");
                        Signal(r);
                    }
                }
                finally { r.Retiring = null; }
            }
        }
    }
}
