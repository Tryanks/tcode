using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host;

public sealed partial class ProviderModule
{
    private readonly Dictionary<string, CancellationTokenSource> checkingVersions = [];
    private readonly Dictionary<string, string> announced = [];
    private UpdateRun? updateRun;

    private sealed class UpdateRun(long id, string[] requested, CancellationToken stopping)
    {
        internal long Id => id;
        internal string[] Requested => requested;
        internal CancellationTokenSource Stop { get; } = CancellationTokenSource.CreateLinkedTokenSource(stopping);
        internal bool Applying { get; set; }
        internal JsonObject State { get; } = new()
        {
            ["total"] = requested.Length, ["completed"] = 0, ["current"] = requested[0], ["failed"] = new JsonArray()
        };
    }

    private void RegisterUpdates()
    {
        host.Command("reload_provider", call =>
        {
            CheckProfiles();
            if (CheckForUpdates) CheckVersions();
            return Wire.Unit();
        });
        host.Command("check_provider_versions", call =>
        {
            CheckVersions();
            return Wire.Unit();
        });
        host.Command("update_providers", call =>
        {
            var providers = call.Args.Strings("providers").Distinct(StringComparer.Ordinal).ToArray();
            if (providers.Any(name => !ProviderCapabilities.Native.Contains(name)))
                throw new ProtocolException("unknown_provider", "Select a native provider to update.");
            if (providers.Length > 0 && updateRun is null)
            {
                updateRun = new(host.NextOperationId(), providers, host.Stopping);
                UpdateEvent("started", updateRun);
                Run(UpdateAsync(updateRun));
            }
            return Wire.Unit();
        });
        host.Command("cancel_provider_update", call =>
        {
            if (updateRun is { } run && !run.Stop.IsCancellationRequested)
            {
                run.Stop.Cancel();
                if (run.Applying)
                {
                    run.State["stopping"] = true;
                    UpdateEvent("progress", run);
                }
                else
                {
                    if (versions.Object(run.State.Text("current") ?? "") is { } row) row["updating"] = false;
                    CompleteUpdate(run, "cancelled");
                }
            }
            return Wire.Unit();
        });
    }

    private void InvalidateVersion(string slot)
    {
        if (ProviderCapabilities.Native.FirstOrDefault(kind => ProviderCapabilities.Builtin(kind) == slot) is not { } kind) return;
        if (checkingVersions.Remove(kind, out var active)) active.Cancel();
        versions.Remove(kind);
    }

    private void CheckVersions()
    {
        if (stopping || host.Stopping.IsCancellationRequested) return;
        host.CheckApplicationVersion();
        var checks = new List<Task<JsonObject?>>();
        foreach (var kind in ProviderCapabilities.Native)
        {
            if (checkingVersions.ContainsKey(kind) || versions.Object(kind).Flag("updating")) continue;
            var profile = profiles.Resolve(ProviderCapabilities.Builtin(kind));
            var stop = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
            checkingVersions.Add(kind, stop);
            var row = versions.Object(kind);
            if (row is null) versions[kind] = row = Installation.Assess(null, null, null, null);
            row["checking"] = true;
            checks.Add(VersionAsync(profile, stop));
        }
        if (checks.Count == 0) return;
        Publish();
        Run(AnnounceAsync(checks));
    }

    private async Task AnnounceAsync(IEnumerable<Task<JsonObject?>> checks)
    {
        var updates = (await Task.WhenAll(checks)).OfType<JsonObject>().Where(item =>
            versions.Object(item.Required("provider")).Text("latest") == item.Text("version")).Copies();
        if (updates.Count > 0 && !stopping && !host.Stopping.IsCancellationRequested)
            host.Notify("toast", Wire.Tag("provider_updates_available", new JsonObject { ["updates"] = updates }));
    }

    private async Task<JsonObject?> VersionAsync(HarnessProfile profile, CancellationTokenSource stop)
    {
        string? installed = null, latest = null, error = null;
        string kind = profile.Kind;
        Installation? plan = null;
        HarnessCommand? command = null;
        try
        {
            await Task.Yield();
            var token = stop.Token;
            stop.CancelAfter(TimeSpan.FromMinutes(2));
            command = await profiles.CommandAsync(profile, Environment.CurrentDirectory);
            if (command.Resolve() is not null)
            {
                var reported = await command.Append("--version").RunAsync(token, 15);
                if (reported.Code == 0) installed = command.Redact(reported.Output.Trim());
                plan = await InstallProbe.DetectAsync(command, profile.Harness, http, token);
                if (plan?.Latest is { } query && await query(token) is { } value) latest = command.Redact(value);
            }
        }
        catch (Exception e)
        {
            error = e is OperationCanceledException ? "The version check timed out." : command?.Redact(e.Message) ?? e.Message;
        }
        finally { stop.Dispose(); }
        if (checkingVersions.GetValueOrDefault(kind) != stop) return null;
        checkingVersions.Remove(kind);
        if (!profiles.Current(profile) || stopping || host.Stopping.IsCancellationRequested) return null;
        var row = Installation.Assess(installed, latest, error, plan);
        if (versions.Object(kind) is { } previous && previous.Text("installed") == row.Text("installed") &&
            previous.Text("update_error") is { } diagnostic)
            row["update_error"] = diagnostic;
        versions[kind] = row;
        Publish();
        if (!row.Flag("update_available") || row.Text("latest") is not { } release || announced.GetValueOrDefault(kind) == release)
            return null;
        announced[kind] = release;
        return new JsonObject { ["provider"] = kind, ["version"] = release, ["automatic"] = plan is { Update: not null, Terminal: false } };
    }

    private async Task UpdateAsync(UpdateRun run)
    {
        var token = run.Stop.Token;
        try
        {
            await Task.Yield();
            foreach (var kind in run.Requested)
            {
                if (updateRun != run || token.IsCancellationRequested) return;
                var row = versions.Object(kind);
                if (row is null) versions[kind] = row = Installation.Assess(null, null, null, null);
                if (checkingVersions.Remove(kind, out var current)) current.Cancel();
                row["checking"] = false;
                row["updating"] = true;
                row.Remove("update_error");
                run.State["current"] = kind;
                UpdateEvent("progress", run);
                var profile = profiles.Resolve(ProviderCapabilities.Builtin(kind));
                bool success = false;
                HarnessCommand? command = null;
                try
                {
                    if (row.Flag("update_requires_terminal") || row.Text("update_command") is not { } prior)
                        throw new InvalidOperationException("No automatic update is available for this installation.");
                    command = await profiles.CommandAsync(profile, Environment.CurrentDirectory);
                    var plan = await InstallProbe.DetectAsync(command, profile.Harness, http, token);
                    if (plan is not { Update: { } update, Terminal: false } || prior != plan.Display(false) || !profiles.Current(profile))
                        throw new InvalidOperationException("The installation changed. Check for updates again.");
                    if (plan.Prepare is { } prepare) (await prepare.RunAsync(token, 900)).RequireSuccess();
                    token.ThrowIfCancellationRequested();
                    if (!profiles.Current(profile))
                        throw new InvalidOperationException("The installation changed. Check for updates again.");
                    run.Applying = true;
                    (await update.RunAsync(host.Stopping, 900)).RequireSuccess();
                    success = true;
                }
                catch (Exception e)
                {
                    if (host.Stopping.IsCancellationRequested || updateRun != run) return;
                    row["update_error"] = command?.Redact(e.Message) ?? e.Message;
                }
                finally { run.Applying = false; }
                if (updateRun != run || host.Stopping.IsCancellationRequested) return;
                row["updating"] = false;
                if (success)
                {
                    row["update_available"] = false;
                    if (profiles.Current(profile)) BeginListing(profile);
                }
                else run.State["failed"]!.AsArray().Add(kind);
                run.State["completed"] = run.State.Number("completed") + 1;
                if (token.IsCancellationRequested)
                {
                    CompleteUpdate(run, run.State.Number("completed") == run.Requested.Length ? "finished" : "cancelled");
                    return;
                }
            }
            if (updateRun != run || token.IsCancellationRequested) return;
            run.State["current"] = null;
            CompleteUpdate(run, "finished");
        }
        finally
        {
            if (updateRun == run) updateRun = null;
            run.Stop.Dispose();
        }
    }

    private void CompleteUpdate(UpdateRun run, string action)
    {
        updateRun = null;
        UpdateEvent(action, run);
        CheckProfiles();
        CheckVersions();
    }

    private void UpdateEvent(string action, UpdateRun run)
    {
        host.Notify("toast", Wire.Tag("provider_update_" + action, new JsonObject
        {
            ["operation"] = run.Id, ["run"] = run.State.Copy()
        }));
        Publish();
    }
}
