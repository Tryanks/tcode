using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host;

public sealed partial class ProviderModule
{
    private readonly Dictionary<(string Profile, string? Cwd), PluginCatalog> pluginCatalogs = [];

    private sealed class PluginCatalog(HarnessProfile profile, string? cwd)
    {
        internal HarnessProfile Profile { get; } = profile;
        internal string? Cwd { get; } = cwd;
        internal HashSet<string> Viewers { get; } = [];
        internal bool VisibleTo(HostPeer peer) => Cwd is null || Viewers.Contains(peer.Id);
        internal PluginListing Listing { get; set; } = new();
        internal JsonObject State { get; set; } = Stale("not_loaded");
        internal CancellationTokenSource? Reading { get; set; }
        internal PluginOperation? Operation { get; set; }
        internal Dictionary<string, JsonArray> Notes { get; } = [];

        internal static JsonObject Stale(string reason) => Wire.Tag("stale", new JsonObject { ["reason"] = reason });

        internal void StopReading(string reason)
        {
            Reading?.Cancel();
            Reading = null;
            State = Stale(reason);
        }

        internal JsonObject Snapshot()
        {
            var entries = Listing.Entries.Copies();
            foreach (var row in entries.OfType<JsonObject>())
                if (Notes.TryGetValue(row.Required("id"), out var extra))
                    foreach (var note in extra) row["diagnostics"]!.AsArray().Add(note?.DeepClone());
            return new JsonObject
            {
                ["profile_id"] = Profile.Id, ["context_cwd"] = Cwd, ["entries"] = entries,
                ["marketplaces"] = Listing.Markets.Copies(), ["marketplace_actions"] = Listing.MarketActions.Copies(),
                ["errors"] = StringArray(Listing.Errors), ["state"] = State.Copy(), ["loading"] = Reading is not null,
                ["pending"] = Operation is null ? new JsonArray() : new JsonArray(Operation.Change.Id),
                ["challenges"] = Operation?.Challenge is { } challenge ? new JsonArray(challenge.Copy()) : new JsonArray()
            };
        }
    }

    private sealed class PluginOperation(long id, PluginChange change)
    {
        internal long Id { get; } = id;
        internal PluginChange Change { get; } = change;
        internal JsonObject? Challenge { get; set; }
        internal bool Started { get; set; }
        internal CancellationTokenSource? Running { get; set; }
    }

    private JsonArray PluginCatalogs(HostPeer peer) => new(pluginCatalogs.Values.Where(row => row.VisibleTo(peer) && profiles.Current(row.Profile))
        .OrderBy(row => row.Profile.Id, StringComparer.Ordinal).ThenBy(row => row.Cwd, StringComparer.Ordinal)
        .Select(row => (JsonNode)row.Snapshot()).ToArray());

    private void RegisterPlugins()
    {
        host.Disconnected += peer => LeavePluginProjects(peer);
        foreach (var name in new[] { "install_provider_plugin", "uninstall_provider_plugin", "set_provider_plugin_enabled",
            "update_provider_plugin", "add_provider_marketplace", "remove_provider_marketplace", "refresh_provider_plugins",
            "cancel_plugin_operation", "stop_plugin_listing", "resolve_plugin_challenge" })
            host.Command(name, PluginCommand);
    }

    private JsonObject PluginCommand(HostCall call)
    {
        if (!call.Peer.Full) throw new ProtocolException("forbidden", "Managing plugins requires a full-access device.");
        var fields = call.Args;
        if (call.Type == "resolve_plugin_challenge")
        {
            ResolveChallenge(call.Peer, fields.Number("op_id"), fields.Flag("accept"));
            return Wire.Unit();
        }
        string id = fields.Required("profile_id");
        if (call.Type is "stop_plugin_listing" or "cancel_plugin_operation")
        {
            foreach (var item in pluginCatalogs.Values.Where(item => item.Profile.Id == id && item.VisibleTo(call.Peer)))
            {
                if (call.Type == "stop_plugin_listing")
                {
                    if (item.Reading is not null) item.StopReading("stopped");
                }
                else CancelPlugin(item, item.Operation?.Running != null);
            }
            Publish();
            return Wire.Unit();
        }
        var profile = profiles.Resolve(id);
        if (!ProviderCapabilities.Plugins(profile.Kind).Strings("actions").Any())
            throw new ProtocolException("plugin_management_unsupported", "This provider's plugins cannot be managed from Tcode.");
        string? cwd = fields.Trimmed("cwd");
        var key = (profile.Id, cwd);
        var current = pluginCatalogs.GetValueOrDefault(key);
        if (call.Type == "refresh_provider_plugins")
        {
            if (cwd is not null) LeavePluginProjects(call.Peer, id, cwd);
            if (current is null || !profiles.Current(current.Profile))
            {
                if (current is not null)
                {
                    current.StopReading("context_changed");
                    CancelPlugin(current, false);
                }
                current = pluginCatalogs[key] = new(profile, cwd);
            }
            if (cwd is not null) current.Viewers.Add(call.Peer.Id);
            if (current.Reading == null) ReadPlugins(current);
            Publish();
            return Wire.Unit();
        }
        if (current is null || !current.VisibleTo(call.Peer) || !profiles.Current(current.Profile) ||
            current.Reading != null || current.State.Text("type") != "fresh")
            throw new ProtocolException("plugin_catalog_stale", "List this provider's plugins again before changing them.");
        if (pluginCatalogs.Values.Any(item => item.Profile.Id == id && item.Operation is not null))
            throw new ProtocolException("plugin_operation_in_flight", "Another plugin change for this provider is still running.");
        var change = PluginChange.Parse(call.Type, fields);
        if (!change.Offered(profile.Kind, current.Listing, cwd is not null))
            throw new ProtocolException("plugin_action_unavailable", "This plugin action is not available here.");
        var operation = current.Operation = new PluginOperation(host.NextOperationId(), change);
        if (change.Action == "remove_marketplace") ConfirmRemoval(current, operation);
        else ExecutePlugin(current, operation);
        Publish();
        return Wire.Unit();
    }

    private void LeavePluginProjects(HostPeer peer, string? profile = null, string? keep = null)
    {
        foreach (var (key, item) in pluginCatalogs.ToArray())
        {
            if (key.Cwd == null || key.Cwd == keep || profile != null && key.Profile != profile ||
                !item.Viewers.Remove(peer.Id) || item.Viewers.Count > 0) continue;
            if (item.Operation?.Running != null) continue;
            CancelPlugin(item, false);
            item.StopReading("context_changed");
            pluginCatalogs.Remove(key);
        }
    }

    private void DropPlugins(string slot)
    {
        foreach (var key in pluginCatalogs.Keys.Where(k => k.Profile == slot).ToList())
        {
            if (!pluginCatalogs.Remove(key, out var current)) continue;
            current.StopReading("context_changed");
            CancelPlugin(current, false);
        }
    }

    private async Task<HarnessCommand> PluginContextAsync(PluginCatalog item, CancellationToken cancel)
    {
        string cwd = item.Cwd ?? item.Profile.Settings.Trimmed("home_path") ?? Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        if (cwd.Length == 0) cwd = Path.GetTempPath();
        if (item.Cwd is not null && (!Path.IsPathFullyQualified(cwd) || !Directory.Exists(cwd)))
            throw new DirectoryNotFoundException($"Plugin working directory unavailable. {cwd}");
        var command = await profiles.CommandAsync(item.Profile, cwd);
        cancel.ThrowIfCancellationRequested();
        return command;
    }

    private void ReadPlugins(PluginCatalog item)
    {
        var stop = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
        item.Reading?.Cancel();
        item.Reading = stop;
        Run(ListAsync());
        async Task ListAsync()
        {
            HarnessCommand? command = null;
            try
            {
                await Task.Yield();
                stop.CancelAfter(TimeSpan.FromMinutes(3));
                command = await PluginContextAsync(item, stop.Token);
                var value = await new PluginDriver(item.Profile, command, item.Cwd is not null).ListAsync(stop.Token);
                if (item.Reading != stop) return;
                item.Listing = value;
                item.State = Wire.Tag("fresh");
            }
            catch (Exception e) when (!host.Stopping.IsCancellationRequested)
            {
                if (item.Reading != stop) return;
                var message = e is OperationCanceledException ? "The provider plugin listing timed out." : command?.Redact(e.Message) ?? e.Message;
                item.State = Wire.Tag("error", new JsonObject { ["message"] = message });
            }
            finally
            {
                if (item.Reading == stop)
                {
                    item.Reading = null;
                    Publish();
                }
                stop.Dispose();
            }
        }
    }

    private void PluginToast(PluginCatalog item, PluginOperation op, string status, string? detail = null)
    {
        var fields = new JsonObject { ["operation"] = op.Id, ["profile_id"] = item.Profile.Id, ["target"] = op.Change.Target };
        if (detail is not null) fields["detail"] = detail;
        host.Notify("toast", Wire.Tag("plugin_operation_" + status, fields));
    }

    private void CancelPlugin(PluginCatalog item, bool refresh)
    {
        if (item.Operation is not { } op) return;
        item.Operation = null;
        op.Running?.Cancel();
        if (op.Started)
        {
            PluginToast(item, op, "cancelled");
            if (refresh) RefreshAfterChange(item, op.Change);
        }
    }

    private JsonObject Challenge(PluginCatalog item, PluginOperation op, JsonObject kind, string? native = null) => new()
    {
        ["op_id"] = host.NextOperationId(), ["profile_id"] = item.Profile.Id,
        ["entry_id"] = op.Change.Id, ["kind"] = kind, ["native_text"] = native
    };

    private void ConfirmRemoval(PluginCatalog item, PluginOperation op)
        => op.Challenge = Challenge(item, op, Wire.Tag("confirm_destructive",
            new JsonObject { ["uninstalls"] = item.Listing.Removal(op.Change.Id)?.DeepClone() ?? new JsonArray() }));

    private void ResolveChallenge(HostPeer peer, long? id, bool accept)
    {
        if (id is null || pluginCatalogs.Values.FirstOrDefault(item => item.Operation?.Challenge.Number("op_id") == id) is not { } current ||
            !current.VisibleTo(peer) || current.Operation is not { Challenge: { } challenge } op || !profiles.Current(current.Profile))
            throw new ProtocolException("unknown_plugin_challenge", "This confirmation is no longer pending.");
        if (!accept)
        {
            CancelPlugin(current, false);
            Publish();
            return;
        }
        var kind = challenge.Object("kind");
        var content = kind.Object("content");
        if (kind.Text("type") == "confirm_destructive" &&
            !JsonNode.DeepEquals(current.Listing.Removal(op.Change.Id), content?["uninstalls"]))
        {
            ConfirmRemoval(current, op);
            Publish();
            throw new ProtocolException("plugin_challenge_changed", "What this removes has changed. Confirm it again.");
        }
        op.Challenge = null;
        ExecutePlugin(current, op, content.Text("sha256"), content?["uninstalls"] as JsonArray);
        Publish();
    }

    private void ExecutePlugin(PluginCatalog item, PluginOperation op, string? accepted = null, JsonArray? removals = null)
    {
        var stop = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
        op.Running = stop;
        if (!op.Started)
        {
            op.Started = true;
            PluginToast(item, op, "started");
        }
        Run(ApplyAsync());
        async Task ApplyAsync()
        {
            HarnessCommand? command = null;
            try
            {
                await Task.Yield();
                stop.CancelAfter(TimeSpan.FromMinutes(10));
                command = await PluginContextAsync(item, stop.Token);
                var driver = new PluginDriver(item.Profile, command, item.Cwd is not null);
                if (removals is not null)
                {
                    var listing = await driver.ListAsync(stop.Token);
                    if (item.Operation != op) return;
                    if (listing.Removal(op.Change.Id) is not { } latest) throw new InvalidOperationException("The marketplace can no longer be removed.");
                    if (!JsonNode.DeepEquals(latest, removals))
                    {
                        item.StopReading("changed");
                        item.Listing = listing;
                        item.State = Wire.Tag("fresh");
                        ConfirmRemoval(item, op);
                        return;
                    }
                }
                var result = await driver.ApplyAsync(op.Change, accepted, stop.Token);
                if (item.Operation != op) return;
                if (result.Acceptance is { } prompt)
                {
                    op.Challenge = Challenge(item, op, Wire.Tag("accept_command", new JsonObject
                    {
                        ["command"] = command.Redact(prompt.Command), ["sha256"] = prompt.Hash, ["mode"] = prompt.Mode
                    }), command.Redact(prompt.NativeText));
                    return;
                }
                if (result.Diagnostics.Count == 0) item.Notes.Remove(op.Change.Id);
                else item.Notes[op.Change.Id] = result.Diagnostics;
                PluginToast(item, op, "succeeded");
            }
            catch (Exception e) when (!host.Stopping.IsCancellationRequested)
            {
                if (item.Operation != op) return;
                item.Notes.Remove(op.Change.Id);
                var message = e is OperationCanceledException ? "The plugin operation timed out." : command?.Redact(e.Message) ?? e.Message;
                PluginToast(item, op, "failed", message);
            }
            finally
            {
                op.Running = null;
                stop.Dispose();
                if (item.Operation == op && !host.Stopping.IsCancellationRequested)
                {
                    if (item.Cwd != null && item.Viewers.Count == 0)
                    {
                        pluginCatalogs.Remove((item.Profile.Id, item.Cwd));
                        if (op.Challenge != null) CancelPlugin(item, false);
                    }
                    if (op.Challenge is null)
                    {
                        item.Operation = null;
                        RefreshAfterChange(item, op.Change);
                    }
                    Publish();
                }
            }
        }
    }

    private void RefreshAfterChange(PluginCatalog item, PluginChange change)
    {
        bool shared = change.Scope is "project" or "local";
        foreach (var affected in catalog.Profiles.Where(p => p.Kind == item.Profile.Kind &&
            (shared || p.Settings.Text("home_path") == item.Profile.Settings.Text("home_path"))))
            Run(catalog.ClearCommandsAsync(affected));
        foreach (var other in pluginCatalogs.Values)
        {
            if (other.Profile.Kind != item.Profile.Kind || other.Profile.Settings.Text("home_path") != item.Profile.Settings.Text("home_path") &&
                !(shared && other.Cwd == item.Cwd)) continue;
            other.StopReading("changed");
            ReadPlugins(other);
        }
    }
}
