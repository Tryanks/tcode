using System.Collections.Concurrent;
using System.Security.Cryptography;
using System.Text.Json.Nodes;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Remote;

public sealed class RemoteClient(string dataDirectory, string? name = null, string? platform = null) : IAsyncDisposable
{
    private readonly RemoteDirectory directory = new(dataDirectory);
    private readonly SemaphoreSlim binding = new(1);
    private readonly CancellationTokenSource lifetime = new();
    private readonly Dictionary<string, Binding> endpoints = [];
    private Binding? pairedEndpoint;
    private readonly ConcurrentDictionary<RemoteConnection, string> live = new();
    private (byte[] Key, JsonObject Claim)? device;
    private int closed;

    public Func<string, CancellationToken, Task<string[]>>? BrowseAsync { get; set; }
    public event Action? HostsChanged;
    public JsonArray List() => directory.Hosts();

    public void ObserveScope(RemoteConnection connection, JsonNode? scope)
    {
        if (!live.TryGetValue(connection, out var id)) return;
        var kind = (string?)scope?["type"];
        if (kind is not ("full" or "space")) return;
        var space = kind == "space" ? (string?)scope?["content"]?["space_id"] : null;
        var title = kind == "space" ? (string?)scope?["content"]?["space_name"] : null;
        if (kind == "space" && (!ValidText(space, 64) || !ValidText(title))) return;
        if (directory.UpdateIfChanged(hosts =>
        {
            if (RemoteDirectory.Find(hosts, id) is not { } host) return false;
            if (space == null)
            {
                var hadId = host.Remove("space_id");
                return host.Remove("space_name") || hadId;
            }
            if ((string?)host["space_id"] == space && (string?)host["space_name"] == title &&
                host["group_id"] == null && host["label"] == null) return false;
            RemoteDirectory.ApplyRoster(hosts, id, null, null);
            host["space_id"] = space;
            host["space_name"] = title;
            return true;
        })) HostsChanged?.Invoke();
    }

    public void Forget(string hostId)
    {
        directory.Update(hosts =>
        {
            if (RemoteDirectory.Find(hosts, hostId) is { } host) hosts.Remove(host);
        });
        foreach (var (connection, id) in live)
            if (string.Equals(id, hostId, StringComparison.OrdinalIgnoreCase)) _ = connection.DisposeAsync();
        HostsChanged?.Invoke();
    }

    private sealed class Binding(Traverse traverse, IrohEndpoint endpoint, JsonObject claim, CancellationToken cancel)
        : IAsyncDisposable
    {
        private readonly CancellationTokenSource lifetime = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        private Task? maintenance;
        internal JsonObject Claim { get; } = claim;
        internal int Leases { get; set; }

        internal Task<IrohLink> DialAsync(DialTarget target, string protocol, CancellationToken cancel,
            Func<string, CancellationToken, Task<string[]>>? browse)
        {
            maintenance ??= Task.Run(() => traverse.MaintainAsync(endpoint, null, null, lifetime.Token));
            return traverse.ConnectAsync(endpoint, target, protocol, cancel, browse);
        }

        public async ValueTask DisposeAsync()
        {
            lifetime.Cancel();
            try
            {
                if (maintenance != null) await maintenance.ConfigureAwait(false);
            }
            catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { }
            finally
            {
                lifetime.Dispose();
                await endpoint.DisposeAsync().ConfigureAwait(false);
            }
        }
    }

    private async Task<Binding> AcquireAsync(string[] sources, CancellationToken cancel)
    {
        await binding.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            ObjectDisposedException.ThrowIf(closed != 0, this);
            var id = string.Join('\n', sources);
            if (!endpoints.TryGetValue(id, out var entry))
            {
                device ??= await Task.Run(() => directory.LoadDevice(name, platform), cancel).ConfigureAwait(false);
                var traverse = new Traverse(directory, sources);
                await traverse.StartupAsync(cancel).ConfigureAwait(false);
                var endpoint = await IrohEndpoint.BindAsync(device.Value.Key, null, traverse.Relays, false, cancel)
                    .ConfigureAwait(false);
                endpoints[id] = entry = new Binding(traverse, endpoint, device.Value.Claim, lifetime.Token);
            }
            if (entry == pairedEndpoint) pairedEndpoint = null;
            else entry.Leases++;
            return entry;
        }
        finally { binding.Release(); }
    }

    private async ValueTask ReleaseAsync(Binding entry, bool reserveForSession = false)
    {
        await binding.WaitAsync().ConfigureAwait(false);
        try
        {
            if (closed != 0) return;
            if (reserveForSession)
            {
                var previous = pairedEndpoint;
                pairedEndpoint = entry;
                if (previous == null) return;
                entry = previous;
            }
            if (--entry.Leases > 0) return;
            endpoints.Remove(endpoints.First(kv => kv.Value == entry).Key);
        }
        finally { binding.Release(); }
        await entry.DisposeAsync().ConfigureAwait(false);
    }

    public async Task<JsonObject> PairAsync(string link, string? address = null, CancellationToken cancel = default)
    {
        Invitation invite;
        try { invite = Invitation.Parse(link); }
        catch (InvalidDataException e) { throw new IOException("Invalid Tcode invitation", e); }
        var typed = invite.Addresses(address);
        _ = directory.Hosts();
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token);
        var entry = await AcquireAsync(invite.Traverse, stop.Token).ConfigureAwait(false);
        bool paired = false;
        try
        {
            IrohLink connected;
            try
            {
                connected = await entry.DialAsync(new(invite.HostId, invite.Relay, typed), IrohEndpoint.Pair, stop.Token, BrowseAsync)
                    .ConfigureAwait(false);
            }
            catch (Exception e) when (e is IOException or TimeoutException)
            { throw new IOException("could not connect to the machine: " + e.Message, e); }
            using var connection = connected;
            JsonObject reply;
            try
            {
                using var timeout = Timeout(stop.Token);
                using var stream = await connection.OpenAsync(timeout.Token).ConfigureAwait(false);
                var request = new JsonObject { ["type"] = "pair", ["secret"] = invite.Secret, ["device"] = entry.Claim.DeepClone() };
                if (invite.Space != null) request["space"] = invite.Space;
                await WriteAsync(stream, request, timeout.Token).ConfigureAwait(false);
                await stream.FinishAsync(timeout.Token).ConfigureAwait(false);
                reply = await ReadAsync(new BufferedStream(stream), timeout.Token, RosterLimit).ConfigureAwait(false);
            }
            catch (Exception e) when (e is IOException || e is OperationCanceledException && !stop.IsCancellationRequested)
            { throw new IOException("lost the connection to the machine: " + e.Message, e); }

            if ((string?)reply["type"] == "pair_rejected")
                throw new IOException((string?)reply["reason"] switch
                {
                    "disabled" => "pairing_disabled", "already_member" => "already_member",
                    "space_unavailable" => "space_unavailable", "busy" => "the machine could not record the pairing; try again",
                    _ => "invalid or expired invitation"
                });
            if ((string?)reply["type"] != "paired" || !ValidText((string?)reply["host_name"]))
                throw new InvalidDataException("invalid pairing response: unexpected reply");
            var host = new JsonObject { ["host_id"] = invite.HostId, ["name"] = reply.String("host_name") };
            if (invite.Space != null)
            {
                host["space_id"] = invite.Space;
                host["space_name"] = reply["space_name"]?.DeepClone();
            }
            if (invite.Traverse.Length > 0) host["traverse"] = Array(invite.Traverse);
            if (invite.Relay != null) host["relay"] = invite.Relay;
            Learn(host, connection.Path, typed);
            directory.Update(hosts =>
            {
                stop.Token.ThrowIfCancellationRequested();
                if (RemoteDirectory.Find(hosts, invite.HostId) is { } saved) hosts.Remove(saved);
                hosts.Add(host);
                if (reply["group"] is JsonObject roster && invite.Space == null)
                    RemoteDirectory.ApplyRoster(hosts, invite.HostId, roster, directory.LocalId());
            });
            HostsChanged?.Invoke();
            paired = true;
            return host.DeepClone().AsObject();
        }
        finally { await ReleaseAsync(entry, paired).ConfigureAwait(false); }
    }

    private static void Learn(JsonObject host, NetworkPath path, string[] typed)
    {
        if (ValidUrl(path.Relay)) host["relay"] = path.Relay;
        RemoteDirectory.Addresses(host, path.Address != null ? typed.Append(path.Address) : typed);
    }

    public async Task<RemoteConnection> ConnectAsync(string hostId, CancellationToken cancel = default)
    {
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancel, lifetime.Token);
        var host = RemoteDirectory.Find(List(), hostId) ?? throw new IOException("Unknown machine.");
        var entry = await AcquireAsync(Strings(host["traverse"]), stop.Token).ConfigureAwait(false);
        IrohLink? link = null;
        IrohStream? stream = null;
        try
        {
            var target = new DialTarget(hostId.ToLowerInvariant(), (string?)host["relay"], Strings(host["addrs"]));
            link = await entry.DialAsync(target, IrohEndpoint.Main, stop.Token, BrowseAsync).ConfigureAwait(false);
            using var timeout = Timeout(stop.Token);
            BufferedStream input;
            JsonObject reply;
            int offered = ProtocolVersion.Current;
            while (true)
            {
                stream = await link.OpenAsync(timeout.Token).ConfigureAwait(false);
                input = new BufferedStream(stream);
                var hello = ProtocolVersion.Header("hello", offered);
                hello["device"] = entry.Claim.DeepClone();
                await WriteAsync(stream, hello, timeout.Token).ConfigureAwait(false);
                reply = await ReadAsync(input, timeout.Token, RosterLimit).ConfigureAwait(false);
                if (!ProtocolVersion.LegacyRejection(reply) || ProtocolVersion.Previous(offered) == 0) break;
                input.Dispose();
                offered = ProtocolVersion.Previous(offered);
            }
            if (!ProtocolVersion.AcceptedReply(reply, offered))
                throw new IOException((string?)reply["reason"] switch
                {
                    "closed" => "AccessClosed", "unpaired" => "AuthenticationRejected", _ => "ProtocolMismatch"
                });
            var active = link.Path;
            directory.Update(hosts =>
            {
                var current = RemoteDirectory.Find(hosts, hostId) ?? throw new IOException("Unknown machine.");
                current["name"] = reply.String("host_name");
                current["last_connected_unix"] = Now;
                Learn(current, active, []);
                if (current["space_id"] == null && (reply["group"] != null || current["group_id"] != null))
                    RemoteDirectory.ApplyRoster(hosts, target.Id, reply["group"]?.AsObject(), directory.LocalId());
            });
            HostsChanged?.Invoke();
            var connection = new RemoteConnection(link, input, stream, async connection =>
            {
                live.TryRemove(connection, out _);
                await ReleaseAsync(entry).ConfigureAwait(false);
            });
            live[connection] = target.Id;
            return connection;
        }
        catch
        {
            stream?.Dispose();
            link?.Dispose();
            await ReleaseAsync(entry).ConfigureAwait(false);
            throw;
        }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref closed, 1) != 0) return;
        lifetime.Cancel();
        foreach (var connection in live.Keys) await connection.DisposeAsync().ConfigureAwait(false);
        await binding.WaitAsync().ConfigureAwait(false);
        try
        {
            foreach (var entry in endpoints.Values) await entry.DisposeAsync().ConfigureAwait(false);
            endpoints.Clear();
            pairedEndpoint = null;
            if (device.HasValue) CryptographicOperations.ZeroMemory(device.Value.Key);
            lifetime.Dispose();
        }
        finally { binding.Release(); }
    }
}
