using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Host;

internal sealed class NativeHosting(Func<HostPeer, Stream, Stream, CancellationToken, Task>? serve, ushort? port,
    bool? enabled, bool pairing, bool advertise) : IHostModule, IAsyncDisposable
{
    private sealed record Configuration(bool Enabled, string Name, string[] Sources)
    {
        internal bool Matches(Configuration? other)
            => Enabled == other?.Enabled && Name == other.Name && Sources.SequenceEqual(other.Sources);
    }

    private HostRuntime host = null!;
    private RemoteDirectory directory = null!;
    private readonly SemaphoreSlim editing = new(1);
    private readonly CancellationTokenSource stopping = new();
    private Configuration? requested;
    private Task configuring = Task.CompletedTask;
    private string? problem;
    private ushort? failedPort;
    private RemoteListener? listener;
    internal RemoteRegistry? Registry { get; private set; }
    internal RemoteAccess Access { get; private set; } = null!;
    internal bool HasMachineLink => listener != null && Registry?.Group != null;
    internal bool IsListening => listener != null;
    internal Task ReadyAsync(CancellationToken cancel) => configuring.WaitAsync(cancel);
    internal event Action? GroupChanged;

    public void Register(HostRuntime runtime)
    {
        host = runtime;
        directory = new RemoteDirectory(host.DataDirectory);
        Access = new RemoteAccess(host, () => Registry);
        host.Authorizing += Access.Authorize;
        host.Query("hosting", QueryAsync);
        host.Topic("hosting", SnapshotAsync);
        host.Started += Configure;
        host.SettingsChanged += Configure;
    }

    private void Configure()
    {
        var name = ((string?)host.Settings["remote_host_name"])?.Trim();
        var next = new Configuration(enabled ?? (bool?)host.Settings["remote_hosting_enabled"] == true,
            string.IsNullOrEmpty(name) ? Environment.MachineName : name,
            Traverse.Settings(host.Settings["traverse"] as JsonObject));
        if (next.Matches(requested)) return;
        requested = next;
        var old = listener;
        listener = null;
        old?.Stop();
        configuring = ConfigureAsync(configuring, old, next);
    }

    private async Task ConfigureAsync(Task previous, RemoteListener? old, Configuration next)
    {
        try
        {
            await previous;
            if (old != null) await old.DisposeAsync();
            if (stopping.IsCancellationRequested || next != requested) return;
            await editing.WaitAsync(stopping.Token);
            try
            {
                problem = null;
                failedPort = null;
                Registry = await Task.Run(() => RemoteRegistry.Load(directory, next.Name, pairing, next.Enabled), stopping.Token);
                if (Registry == null || !next.Enabled || next != requested || stopping.IsCancellationRequested) return;
                var key = Registry.Key;
                var network = new Traverse(directory, next.Sources);
                await network.StartupAsync(stopping.Token);
                ushort configuredPort = port ?? 47420;
                IrohEndpoint endpoint;
                try { endpoint = await IrohEndpoint.BindAsync(key, configuredPort, network.Relays, true, stopping.Token); }
                catch (IOException error) when (configuredPort != 0)
                {
                    failedPort = configuredPort;
                    throw new IOException($"Cannot start iroh on UDP port {configuredPort}. {error.Message}", error);
                }
                if (next != requested || stopping.IsCancellationRequested) { await endpoint.DisposeAsync(); return; }
                listener = new RemoteListener(this, host, endpoint, network, next.Sources, serve, advertise);
                listener.Start(key);
            }
            finally { editing.Release(); }
        }
        catch (OperationCanceledException) when (stopping.IsCancellationRequested) { }
        catch (Exception error)
        {
            problem = error.Message;
            System.Diagnostics.Trace.TraceError("Remote hosting unavailable: {0}", error.Message);
        }
        finally
        {
            if (!stopping.IsCancellationRequested)
            {
                host.Invalidate("hosting");
                host.SessionsDriver?.RefreshPolicy();
                if (Registry != null) host.NotifySpacesChanged();
                GroupChanged?.Invoke();
            }
        }
    }

    private RemoteListener Active()
        => listener ?? throw new ProtocolException("hosting_unavailable", problem ?? "Remote hosting is disabled.");

    private async Task<JsonObject?> SnapshotAsync(HostCall call)
    {
        await configuring.WaitAsync(call.Cancel);
        if (listener != null) return Wire.Tag("hosting_replaced", Snapshot());
        return Wire.Tag("hosting_replaced", new JsonObject
        {
            ["enabled"] = false, ["expires_in_secs"] = 0, ["host_id"] = Registry?.Id ?? "",
            ["host_name"] = requested?.Name ?? "", ["devices"] = new JsonArray(),
            ["spaces"] = new JsonArray(), ["traverse"] = new JsonArray(),
            ["failed_port"] = (int?)failedPort,
            ["unavailable"] = enabled == false ? "browser_only" : problem == null ? "disabled" : "start_failed"
        });
    }

    private JsonObject Snapshot(string? created = null)
    {
        var active = Active();
        var relay = active.Endpoint.Address().Relay;
        return Registry!.Snapshot(active.Endpoint.Port, relay, active.Sources, active.Network.Status(relay), active.Path, created);
    }

    internal void Notify(RemoteListener sender)
    {
        if (sender == listener) host.Invalidate("hosting");
    }

    internal async Task<T> EditAsync<T>(RemoteListener sender, Func<RemoteRegistry, T> change, CancellationToken cancel)
    {
        await editing.WaitAsync(cancel);
        try
        {
            if (sender != listener || Registry == null) throw new ProtocolException("hosting_unavailable", "Remote hosting stopped.");
            var before = Registry;
            var next = before.Copy();
            var result = change(next);
            next.Revise(before);
            var saved = next.ChangedFrom(before);
            if (saved) await Task.Run(next.Save, cancel);
            Registry = next;
            bool groupChanged = !JsonNode.DeepEquals(before.Group, next.Group);
            bool membership = !before.Members().SequenceEqual(next.Members());
            if (saved)
            {
                sender.EnforceChanges(membership);
                if (!JsonNode.DeepEquals(before.Spaces, next.Spaces))
                {
                    host.SessionsDriver?.RefreshPolicy();
                    host.NotifySpacesChanged();
                    host.Invalidate("scope");
                    host.Invalidate("space_index");
                }
                if (groupChanged)
                {
                    try { await Task.Run(() => next.UpdateRoster(before)); }
                    catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException)
                    { System.Diagnostics.Trace.TraceWarning("Could not update machine list: {0}", e.Message); }
                    sender.WakeGroup();
                    GroupChanged?.Invoke();
                }
            }
            Notify(sender);
            return result;
        }
        finally { editing.Release(); }
    }

    private async Task<JsonObject> QueryAsync(HostCall call)
    {
        await configuring.WaitAsync(call.Cancel);
        var active = Active();
        var action = call.Args["action"] as JsonObject ?? throw new ProtocolException("decode_error", "Missing hosting action.");
        var kind = action.Required("type");
        string? created = null;
        try
        {
            switch (kind)
            {
                case "state": break;
                case "group":
                    await GroupActionAsync(active, action["content"]!.AsObject(), call.Cancel);
                    break;
                case "set_enabled":
                case "new_invitation":
                case "revoke_device":
                case "spaces":
                    created = await EditAsync<string?>(active, next =>
                    {
                        switch (kind)
                        {
                            case "set_enabled": next.Enable(action["content"]!.GetValue<bool>()); break;
                            case "new_invitation": next.Mint(); break;
                            case "revoke_device": next.Revoke(action["content"]!.GetValue<string>()); break;
                            case "spaces": return next.EditSpace(action["content"]!.AsObject());
                        }
                        return null;
                    }, call.Cancel);
                    break;
                default: throw new ProtocolException("decode_error", "Unknown hosting action.");
            }
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or InvalidDataException or InvalidOperationException)
        {
            throw new ProtocolException(kind switch
            {
                "group" => "group_update_failed", "spaces" => "space_update_failed", "revoke_device" => "revoke_failed",
                _ => "pairing_update_failed"
            }, e.Message);
        }
        return Wire.Tag("hosting", Snapshot(created));
    }

    private async Task GroupActionAsync(RemoteListener active, JsonObject action, CancellationToken cancel)
    {
        var args = action["content"] as JsonObject;
        var relay = active.Endpoint.Address().Relay;
        switch (action.Required("type"))
        {
            case "join":
                var invite = Invitation.Parse(args!.Required("link"));
                var line = Registry!.JoinRequest(invite, active.Sources, relay);
                var target = new DialTarget(invite.HostId, invite.Relay, invite.Addresses((string?)args!["address"]));
                var (joined, path) = await active.ExchangeAsync(target, line, cancel);
                await EditAsync(active, next =>
                {
                    next.Joined(invite, joined, path);
                    next.RefreshMachine(active.Sources, relay);
                    return true;
                }, cancel);
                break;
            case "leave":
                if (Registry?.Group == null) return;
                var peers = Registry.OtherMachines().Select(RemoteRegistry.Target).ToList();
                var leaving = await EditAsync(active, next => next.Leaving(), cancel);
                await Task.WhenAll(peers.Select(peer => active.InformAsync(peer, leaving, cancel)));
                break;
            default:
                var removed = await EditAsync(active, next => next.EditGroup(action, active.Sources, relay), cancel);
                if (removed != null)
                    await active.InformAsync(RemoteRegistry.Target(removed), Registry!.GroupLine(), cancel);
                break;
        }
    }

    internal async Task<(JsonObject Result, NetworkPath Path)> SendAsync(string machine, JsonObject request, CancellationToken cancel)
    {
        if (!HasMachineLink) throw new ProtocolException("no_group", "This machine is not hosting a machine group.");
        var peer = Registry!.Machine(machine);
        if (peer == null || machine == Registry.Id) throw new ProtocolException("not_member", "Choose another machine in this group.");
        return await Active().SendAsync(RemoteRegistry.Target(peer), request, cancel);
    }

    public async ValueTask DisposeAsync()
    {
        stopping.Cancel();
        var active = listener;
        listener = null;
        active?.Stop();
        await configuring;
        if (active != null) await active.DisposeAsync();
        stopping.Dispose();
        editing.Dispose();
    }
}
