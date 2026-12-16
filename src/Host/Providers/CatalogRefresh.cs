using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host;

public sealed partial class ProviderModule
{
    private readonly Dictionary<string, CancellationTokenSource> listings = [];
    private readonly HashSet<string> requestedListings = [];
    private readonly JsonObject catalogStatus = new();
    private readonly Dictionary<string, bool> enabledListings = [];
    private bool checksEnabled;
    private bool catalogStarted;
    private bool CheckForUpdates => !host.Settings.Flag("provider_update_checks_disabled");

    private void RegisterCatalogs()
    {
        host.Command("refresh_models", call =>
        {
            var provider = call.Args.Required("provider");
            if (provider != "acp")
            {
                var profile = profiles.Resolve(call.Args.Text("profile_id") ?? Harness.Get(provider).Id);
                if (profile.Kind != provider)
                    throw new ProtocolException("invalid_profile", "The selected account belongs to another provider.");
                requestedListings.Add(profile.Slot);
                BeginListing(profile);
            }
            return Wire.Unit();
        });
        host.Command("refresh_acp_catalog", call =>
        {
            var agent = profiles.Acp(call.Args.Required("id"));
            requestedListings.Add(agent.Slot);
            BeginListing(agent);
            return Wire.Unit();
        });
        host.SettingsChanged += RelistEnabled;
    }

    private void StartCatalogs()
    {
        if (stopping || host.Stopping.IsCancellationRequested) return;
        catalogStarted = true;
        checksEnabled = CheckForUpdates;
        foreach (var profile in profiles.All().Where(p => p.Builtin || p.Kind == "acp").ToArray())
        {
            enabledListings[profile.Slot] = CanList(profile);
            if (startChecks && !listings.ContainsKey(profile.Slot) && (profile.Builtin || !catalog.AcpModels.ContainsKey(profile.Id)))
                BeginListing(profile);
        }
    }

    private bool CanList(HarnessProfile profile) => profile.Builtin
        ? profiles.All().Any(other => other.Kind == profile.Kind && other.Enabled)
        : profile.Enabled && (profile.Kind != "acp" || !ProviderNames.NativeDuplicate(profile.Id));

    private bool TrackListing(HarnessProfile profile) =>
        requestedListings.Contains(profile.Slot) || startChecks && (profile.Builtin || profile.Kind == "acp");

    private void RelistEnabled()
    {
        if (!catalogStarted) return;
        foreach (var profile in profiles.All().Where(TrackListing).ToArray())
        {
            var enabled = CanList(profile);
            var changed = enabledListings.TryGetValue(profile.Slot, out bool previous) && previous != enabled;
            enabledListings[profile.Slot] = enabled;
            if (changed || profile.Kind == "claude_code" && checksEnabled != CheckForUpdates) BeginListing(profile);
        }
        checksEnabled = CheckForUpdates;
    }

    private void CancelListing(string slot)
    {
        if (listings.Remove(slot, out var current)) current.Cancel();
        if (ProviderCapabilities.Native.FirstOrDefault(provider => ProviderCapabilities.Builtin(provider) == slot) is { } kind)
            modelLoading[kind] = false;
        else catalogStatus.Remove(slot);
    }

    private void BeginListing(HarnessProfile profile)
    {
        CancelListing(profile.Slot);
        bool enabled = enabledListings[profile.Slot] = CanList(profile);
        if (!enabled || stopping || host.Stopping.IsCancellationRequested) { Publish(); return; }
        var job = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
        listings.Add(profile.Slot, job);
        if (profile.Builtin) modelLoading[profile.Kind] = true;
        else catalogStatus[profile.Slot] = new JsonObject { ["loading"] = true };
        Publish();
        Run(ListAsync(profile, job));
    }

    private async Task ListAsync(HarnessProfile profile, CancellationTokenSource job)
    {
        bool Current() => listings.GetValueOrDefault(profile.Slot) == job && profiles.Current(profile) &&
            !stopping && !host.Stopping.IsCancellationRequested;
        var problems = new List<string>();
        HarnessCommand? command = null;
        try
        {
            await Task.Yield();
            using var folder = new ProbeFolder();
            using var deadline = CancellationTokenSource.CreateLinkedTokenSource(job.Token);
            deadline.CancelAfter(TimeSpan.FromSeconds(profile.Kind == "open_code" ? 75 : 45));
            command = await profiles.CommandAsync(profile, folder.Path, profile.Kind == "acp");
            deadline.Token.ThrowIfCancellationRequested();
            var (models, options) = await ProbeModelsAsync(profile, command, problems, deadline.Token);
            if (!Current()) return;
            if (profile.Builtin)
            {
                modelErrors.Remove(profile.Kind);
                if (problems.Count == 0) modelProblems.Remove(profile.Kind);
                else modelProblems[profile.Kind] = StringArray(problems.Select(command.Redact));
            }
            try { await catalog.SetModelsAsync(profile, models, options); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            { Console.Error.WriteLine($"Could not save the {profile.Harness.Name} catalog. {error.Message}"); }
            if (Current()) RefreshDrafts(profile);
        }
        catch (Exception error) when (!job.IsCancellationRequested)
        {
            if (!Current()) return;
            string message = error is OperationCanceledException ? $"Timed out while reading {profile.Harness.Name} models."
                : command?.Redact(error.Message) ?? error.Message;
            if (profile.Builtin) modelErrors[profile.Kind] = message;
            else catalogStatus[profile.Slot] = new JsonObject { ["error"] = message };
        }
        catch (Exception) when (job.IsCancellationRequested) { }
        finally
        {
            if (listings.GetValueOrDefault(profile.Slot) == job)
            {
                listings.Remove(profile.Slot);
                if (profile.Builtin) modelLoading[profile.Kind] = false;
                else if (catalogStatus[profile.Slot].Flag("loading")) catalogStatus.Remove(profile.Slot);
                var failed = profile.Builtin ? modelErrors[profile.Kind] : catalogStatus[profile.Slot]?["error"];
                if (profile.Kind == "codex" && failed is not null && command?.Resolve() is not null)
                    BeginUsage(profile);
                Publish();
            }
            job.Dispose();
        }
    }

    private void RefreshDrafts(HarnessProfile profile)
    {
        if (host.SessionsDriver is not { } driver) return;
        foreach (var session in host.Sessions.Values.ToList())
            if (profile.Kind == "acp" ? session.Meta.Text("acp_agent_id") == profile.Id : session.Meta.Text("provider") == profile.Kind)
                driver.Refresh(session);
    }

    private SessionBinding ProbeBinding(HarnessProfile profile, HarnessCommand command, CancellationToken cancel)
    {
        var launch = new ProviderLaunch("catalog", profile.Kind, command.Cwd,
            ProfileId: profile.Kind == "acp" ? null : profile.Id,
            AcpAgentId: profile.Kind == "acp" ? profile.Id : null,
            Extras: new JsonObject { ["catalog_probe"] = true });
        return new(launch, profile, command, host.DataDirectory, cancel, _ => { }, () => cancel.ThrowIfCancellationRequested());
    }

    private async Task<(JsonArray Models, JsonArray? Options)> ProbeModelsAsync(HarnessProfile profile, HarnessCommand command,
        List<string> problems, CancellationToken cancel)
    {
        if (profile.Kind == "claude_code")
        {
            var manifest = await ClaudeModels.LoadAsync(host.DataDirectory, http, CheckForUpdates, problems.Add, cancel);
            Version? installed = null;
            if (command.Resolve() is not null)
                try { installed = HarnessVersion.Parse((await command.Append("--version").RunAsync(cancel, 8)).RequireSuccess()); }
                catch (Exception error) when (!cancel.IsCancellationRequested) { problems.Add(error.Message); }
            cancel.ThrowIfCancellationRequested();
            claude = manifest;
            return (manifest.List(installed), null);
        }
        if (command.Resolve() is null)
            throw new ProtocolException("missing_cli", $"Cannot find an executable for {profile.Harness.Name}. Check the command path in Harnesses.");
        switch (profile.Kind)
        {
            case "codex":
            {
                await using var pipe = await CodexApi.ConnectAsync(command, cancel);
                var models = (await CodexModels.ReadAsync(pipe, profile.ConfigDirectory(command), cancel)).Visible;
                if (profile.Enabled && profile.AccountAvailable && !readingUsage.ContainsKey(profile.Id))
                    await ListingUsageAsync(pipe, profile, command, cancel);
                return (models, null);
            }
            case "pi":
                return (await PiSession.ModelsAsync(command, cancel), null);
            case "open_code":
            {
                await using var opencode = new OpenCodeSession(ProbeBinding(profile, command, cancel));
                return (await opencode.ProbeAsync(cancel), null);
            }
            default:
            {
                var binding = ProbeBinding(profile, command, cancel);
                await using AcpSession session = profile.Kind switch
                {
                    "cursor" => new CursorSession(binding),
                    "grok" => new GrokSession(binding),
                    "antigravity" => new AntigravitySession(binding),
                    "acp" => new AcpSession(binding),
                    _ => throw new ProtocolException("unknown_provider", profile.Kind)
                };
                return await session.ProbeAsync(cancel);
            }
        }
    }

    private sealed class ProbeFolder : IDisposable
    {
        internal string Path { get; } = Directory.CreateTempSubdirectory("tcode-provider-").FullName;
        public void Dispose()
        {
            try { Directory.Delete(Path, true); }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException)
            { Console.Error.WriteLine(error.Message); }
        }
    }
}
