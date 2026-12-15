using System.Text;
using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host;

public sealed partial class ProviderModule(bool startChecks = false) : IHostModule, IProviderRuntime, IProviderCatalog, IAsyncDisposable
{
    private HostRuntime host = null!;
    private HarnessProfiles profiles = null!;
    private CatalogStore catalog = null!;
    private ClaudeModels claude = ClaudeModels.Bundled;
    private readonly HashSet<ProviderSession> sessions = [];
    private readonly HashSet<Task> jobs = [];
    private readonly JsonObject snapshots = new();
    private readonly JsonObject modelErrors = new();
    private readonly JsonObject modelProblems = new();
    private readonly JsonObject modelLoading = new();
    private readonly JsonObject usage = new();
    private readonly JsonObject versions = new();
    private readonly HttpClient http = new() { Timeout = TimeSpan.FromSeconds(30) };
    private bool stopping;
    CatalogStore IProviderCatalog.Catalog => catalog;

    public void Register(HostRuntime host)
    {
        this.host = host;
        host.Providers = this;
        profiles = new(host);
        catalog = new(host, profiles);
        profiles.Register();
        RegisterCatalogs();
        RegisterMarketplace();
        RegisterProfileChecks();
        RegisterLogin();
        RegisterUsage();
        RegisterUpdates();
        RegisterPlugins();
        profiles.Published += Publish;
        profiles.NamesChanged += () => Run(profiles.ReadNamesAsync());
        profiles.Changed += Changed;
        host.Started += () => Run(LoadAsync());
        host.Topic("providers", call => Wire.Tag("providers_replaced", Snapshot(call.Peer)));
        host.Query("native_mcp_servers", async call =>
        {
            if (!call.Peer.Full) throw new ProtocolException("forbidden", "The account's native configuration is private.");
            var id = call.Args.Required("profile_id");
            HarnessCommand? command = null;
            try
            {
                var profile = profiles.Resolve(id);
                command = await profiles.CommandAsync(profile, host.DataDirectory);
                return Wire.Tag("native_mcp_servers", await NativeMcp.ListAsync(profile, command, call.Cancel));
            }
            catch (Exception error) when (error is ProtocolException or IOException or UnauthorizedAccessException or InvalidDataException
                or System.Text.Json.JsonException or InvalidOperationException or TimeoutException or System.ComponentModel.Win32Exception)
            {
                throw new ProtocolException("native_mcp_unreadable", command?.Redact(error.Message) ?? error.Message);
            }
        });
    }

    private async Task LoadAsync()
    {
        var active = profiles.All().ToList();
        await Task.WhenAll(active.Select(catalog.ReadAsync).Append(profiles.ReadNamesAsync()));
        claude = await ClaudeModels.LoadAsync(host.DataDirectory, http, false, Console.Error.WriteLine, host.Stopping);
        catalog.Models["claude_code"] ??= claude.List(null);
        StartCatalogs();
        if (startChecks)
        {
            CheckProfiles();
            CheckUsage();
            if (CheckForUpdates) CheckVersions();
        }
        foreach (var session in host.Sessions.Values.ToList()) host.SessionsDriver?.Refresh(session);
        Publish();
    }

    private void Changed(string slot)
    {
        CancelListing(slot);
        DropPlugins(slot);
        InvalidateVersion(slot);
        CancelLogin(slot);
        if (slot.StartsWith("acp:", StringComparison.Ordinal) && !profiles.Agents.ContainsKey(slot[4..])) CancelInstall(slot[4..]);
        if (statusChecks.Remove(slot, out var check)) check.Cancel();
        snapshots.Remove(slot);
        CancelUsage(slot);
        catalog.Invalidate(slot);
        if (profiles.All().FirstOrDefault(p => p.Slot == slot) is { } profile)
        {
            if (startChecks && profile.Kind != "acp") CheckProfile(profile);
            Run(ReloadAsync(profile));
        }
        else
        {
            requestedListings.Remove(slot);
            enabledListings.Remove(slot);
        }
    }

    private async Task ReloadAsync(HarnessProfile profile)
    {
        await catalog.ReadAsync(profile);
        if (profiles.Current(profile) && TrackListing(profile))
            BeginListing(profile);
        Publish();
    }

    private void Publish()
    {
        if (!stopping && !host.Stopping.IsCancellationRequested) host.Invalidate("providers");
    }

    private void Run(Task task)
    {
        var settled = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        jobs.Add(settled.Task);
        _ = ObserveAsync();
        async Task ObserveAsync()
        {
            try { await task; }
            catch (OperationCanceledException) when (host.Stopping.IsCancellationRequested) { }
            catch (Exception error) { Console.Error.WriteLine($"Provider operation failed. {error.Message}"); }
            finally { jobs.Remove(settled.Task); settled.SetResult(); }
        }
    }

    public JsonObject Snapshot(HostPeer peer)
    {
        var harnesses = profiles.All().Where(p => p.Builtin || p.Kind == "acp")
            .Select(profile =>
            {
                var description = profile.Harness.Description(profile.Kind == "acp" ? profile.Settings : null, NewerVersion(profile));
                if (!peer.Full) description["launch_summary"] = null;
                return description;
            }).Copies();
        return new JsonObject
        {
            ["model_catalogs"] = catalog.Models.Copy(), ["models_loading"] = modelLoading.Copy(),
            ["profile_model_catalogs"] = peer.Full ? catalog.AccountModels.Copy() : new JsonObject(),
            ["catalog_status"] = peer.Full ? catalogStatus.Copy() : new JsonObject(),
            ["model_errors"] = peer.Full ? modelErrors.Copy() : new JsonObject(),
            ["model_problems"] = peer.Full ? modelProblems.Copy() : new JsonObject(), ["acp_models"] = catalog.AcpModels.Copy(),
            ["provider_versions"] = peer.Full ? versions.Copy() : new JsonObject(), ["update_run"] = peer.Full ? updateRun?.State.Copy() : null,
            ["tcode_update"] = host.Extras.Object("tcode_update")?.Copy() ?? new JsonObject
            {
                ["current"] = typeof(ProviderModule).Assembly.GetName().Version?.ToString(3) ?? "",
                ["latest"] = null, ["release_url"] = null, ["update_available"] = false, ["checking"] = false
            },
            ["provider_snapshots"] = peer.Full ? PrivateSnapshots() : new JsonObject(),
            ["provider_usage"] = peer.Full ? usage.Copy() : new JsonObject(),
            ["usage_checking"] = peer.Full ? StringArray(readingUsage.Keys) : new JsonArray(),
            ["acp_marketplace_items"] = MarketplaceItems(), ["acp_registry_error"] = peer.Full ? registryError : null, ["acp_registry_loaded"] = registry is not null,
            ["acp_installing"] = StringArray(installs.Keys), ["providers_checked_at"] = peer.Full ? snapshots.Select(pair => pair.Value.Number("checked_at")).Max() : null,
            ["providers_checking"] = peer.Full && Checking,
            ["login_shell_unread"] = peer.Full ? host.Extras.Text("login_shell_unread") : null,
            ["secret_names"] = peer.Full ? profiles.SecretNames.Copy() : new JsonObject(),
            ["secrets_unreadable"] = peer.Full ? profiles.SecretsUnreadable : null,
            ["plugins"] = peer.Full ? PluginCatalogs(peer) : new JsonArray(), ["harnesses"] = harnesses
        };
    }

    public Task<IProviderSession> StartAsync(ProviderLaunch launch, Action<AgentEvent> emit, CancellationToken cancel)
        => host.OnHostAsync<IProviderSession>(async () => await StartCoreAsync(launch, emit, cancel));

    private async Task<ProviderSession> StartCoreAsync(ProviderLaunch launch, Action<AgentEvent> emit, CancellationToken cancel)
    {
        using var start = CancellationTokenSource.CreateLinkedTokenSource(cancel, host.Stopping);
        start.Token.ThrowIfCancellationRequested();
        var profile = profiles.Select(launch);
        if (!Path.IsPathFullyQualified(launch.Cwd) || !Directory.Exists(launch.Cwd))
            throw new ProtocolException("workspace_unavailable", $"The project directory is unavailable. {launch.Cwd}");
        var command = await profiles.CommandAsync(profile, launch.Cwd, true);
        if (command.Resolve() is null)
            throw new ProtocolException("missing_cli", $"Cannot find an executable for {profile.Harness.Name}. Check the command path in Harnesses.");
        if (launch.Provider == "claude_code" && launch.Extras.Text("transfer_from_profile_id") is { } previous &&
            (launch.Extras.Object("resume_cursor").Text("session_id") ?? launch.ResumeId) is { } sessionId)
        {
            try
            {
                var source = profiles.Resolve(previous);
                if (source.Kind != "claude_code") throw new ProtocolException("invalid_profile", "Choose a Claude Code account.");
                var old = source.ConfigDirectory(await profiles.CommandAsync(source, launch.Cwd));
                var next = profile.ConfigDirectory(command);
                await Task.Run(() => AccountFiles.TransferClaude(old, next, sessionId), start.Token);
            }
            catch (Exception error) when (error is IOException or InvalidDataException or UnauthorizedAccessException or ProtocolException)
            {
                throw new ProtocolException("profile_transfer_failed", $"Could not transfer the Claude session. {error.Message}");
            }
        }

        void Validate()
        {
            profiles.Select(launch);
            if (!profiles.Current(profile)) throw new ProtocolException("provider_configuration_changed", "The profile changed. Restart this session before sending.");
        }

        void Receive(AgentEvent message)
        {
            emit(message);
            if (!profiles.Current(profile)) return;
            if (message.Kind == AgentKind.TurnCompleted && startChecks)
                BeginUsage(profile, true, launch.SessionId);
            else if (message.Kind == AgentKind.ProviderCommands && message.Fields["commands"] is JsonArray commands)
                Run(catalog.SetCommandsAsync(profile, commands));
            else if (message.Kind == AgentKind.ProviderModels && message.Fields["models"] is JsonArray { Count: > 0 } models)
            {
                if (profile.Builtin && !modelLoading.Flag(profile.Kind)) modelErrors.Remove(profile.Kind);
                if (!profile.Builtin && !listings.ContainsKey(profile.Slot)) catalogStatus.Remove(profile.Slot);
                Run(catalog.SetModelsAsync(profile, models, live: true));
                RefreshDrafts(profile);
            }
            else return;
            Publish();
        }

        Validate();
        var binding = new SessionBinding(launch, profile, command, host.DataDirectory, host.Stopping, Receive, Validate, () => !profiles.Current(profile));
        ProviderSession session = launch.Provider switch
        {
            "claude_code" => new ClaudeSession(binding, claude),
            "codex" => new CodexSession(binding),
            "pi" => new PiSession(binding),
            "cursor" => new CursorSession(binding),
            "open_code" => new OpenCodeSession(binding),
            "grok" => new GrokSession(binding),
            "antigravity" => new AntigravitySession(binding),
            "acp" => new AcpSession(binding),
            _ => throw new ProtocolException("unknown_provider", $"Unknown harness {launch.Provider}.")
        };
        sessions.Add(session);
        session.Released += Release;
        try
        {
            await session.StartAsync(start.Token);
            start.Token.ThrowIfCancellationRequested();
            if (session.Closed) throw new EndOfStreamException($"{profile.Harness.Name} closed during initialization.");
            Validate();
            return session;
        }
        catch
        {
            session.ForceStop();
            await session.DisposeAsync();
            throw;
        }
    }

    private void Release(ProviderSession session)
    {
        sessions.Remove(session);
        if (session.Closed) host.Post(() => Run(session.DisposeAsync().AsTask()));
    }

    public Task<string> GenerateAsync(ProviderLaunch launch, string prompt, CancellationToken cancel)
        => host.OnHostAsync(async () =>
        {
            using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel, host.Stopping);
            timeout.CancelAfter(TimeSpan.FromMinutes(2));
            var completed = new StringBuilder();
            var streamed = new StringBuilder();
            var answer = new TaskCompletionSource<string>(TaskCreationOptions.RunContinuationsAsynchronously);
            string? error = null;
            var request = launch with { Servers = [], ResumeId = null, Extras = null, Instructions = null };
            await using var session = await StartCoreAsync(request, Receive, timeout.Token);
            try
            {
                var send = session.SendAsync(new(SessionVerb.SendTurn, new JsonObject
                {
                    ["delivery_id"] = 0, ["text"] = prompt, ["attachments"] = launch.Extras?["attachments"]?.DeepClone() ?? new JsonArray(),
                    ["options"] = new JsonObject { ["effort"] = launch.Extras.Text("effort") ?? "low" }
                }), timeout.Token);
                var first = await Task.WhenAny(send, answer.Task);
                if (first == send) await send;
                else Run(send);
                return await answer.Task.WaitAsync(timeout.Token);
            }
            finally { session.ForceStop(); }

            void Receive(AgentEvent message)
            {
                var fields = message.Fields;
                switch (message.Kind)
                {
                    case AgentKind.ItemCompleted when fields.Object("content").Text("kind") == "assistant_message" && fields["parent_item_id"] is null:
                        completed.Append(fields.Object("content").Text("text"));
                        break;
                    case AgentKind.Delta when fields.Text("kind") == "assistant_text": streamed.Append(fields.Text("text")); break;
                    case AgentKind.Error:
                        error = fields.Text("message");
                        if (fields.Flag("fatal")) Fail();
                        break;
                    case AgentKind.UserInputRequested:
                    case AgentKind.ApprovalRequested:
                    case AgentKind.WorktreeRequested:
                        error = "Automatic generation cannot accept interactive requests.";
                        Fail();
                        break;
                    case AgentKind.SessionClosed: Fail(); break;
                    case AgentKind.TurnCompleted:
                        var result = completed.ToString().Trim();
                        if (result.Length == 0) result = streamed.ToString().Trim();
                        if (fields.Text("status") != "completed" || fields.Object("usage").Number("output_tokens") == 0 || result.Length == 0) Fail();
                        else answer.TrySetResult(result);
                        break;
                }
            }
            void Fail() => answer.TrySetException(new ProtocolException("generation_failed", error ?? "The provider returned no text."));
        });

    public async ValueTask DisposeAsync()
    {
        stopping = true;
        var running = sessions.ToArray();
        foreach (var session in running) session.ForceStop();
        foreach (var session in running) await session.DisposeAsync();
        while (jobs.Count > 0) await Task.WhenAll(jobs.ToArray());
        await catalog.FlushAsync();
        http.Dispose();
    }
}
