#if !TCODE_BROWSER
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode;

internal sealed partial class Connection
{
    private RemoteClient? devices;
    private RemoteConnection? remote;
    private StreamReader? reader;
    private StreamWriter? output;
    private Task? heartbeat;
    private readonly static SemaphoreSlim OutboxAccess = new(1, 1);

#if TCODE_DESKTOP
    internal static string DeviceDataDirectory => Host.ProfilePaths.DataDirectory;
    private static RemoteClient Client() => new(DeviceDataDirectory);
#endif

    private async Task OpenAsync(string? hostId, CancellationToken cancel)
    {
        Stream receive, send;
        if (string.IsNullOrEmpty(hostId))
        {
#if TCODE_DESKTOP
            pipe = await AttachDesktopAsync(cancel).ConfigureAwait(false);
            receive = send = pipe;
#else
            CanRetry = false;
            throw new IOException("No paired machine selected.");
#endif
        }
        else
        {
#if ANDROID
            await MobileDiscovery.RequestLocalNetwork().WaitAsync(cancel);
#endif
            devices = PendingPair?.Take(hostId);
            if (devices != null) MobileDiagnostics.Record("paired-endpoint");
            devices ??= Client();
            devices.HostsChanged += MachinesChanged;
            try
            {
                using var network = AcquireDiscovery();
                MobileDiagnostics.Record("connecting");
                remote = await devices.ConnectAsync(hostId, cancel).ConfigureAwait(false);
                MobileDiagnostics.Record("connected");
            }
            catch (Exception e)
            {
                if (e is IOException { Message: "AuthenticationRejected" or "ProtocolMismatch" or "AccessClosed" or "Unknown machine." })
                    CanRetry = false;
                await devices.DisposeAsync().ConfigureAwait(false);
                devices = null;
                throw;
            }
            receive = remote.Input;
            send = remote.Output;
            UpdateRoute(remote.Path);
            MobileDiagnostics.Record(Path switch
            {
                "lan" => "route-lan", "direct" => "route-tunnel", _ => "route-relay"
            });
        }
        reader = new StreamReader(receive, Encoding.UTF8, false, 16384, leaveOpen: true);
        output = new StreamWriter(send, new UTF8Encoding(false), 16384, leaveOpen: true) { NewLine = "\n" };
        Volatile.Write(ref available, true);
    }

    private static IDisposable? AcquireDiscovery()
    {
#if ANDROID
        return MobileDiscovery.Acquire();
#else
        return null;
#endif
    }

    private MachineRoute? currentRoute;

    private void UpdateRoute(JsonObject path)
    {
        var route = MachineRoute.From(path);
        Volatile.Write(ref transportPath, route.Kind switch
        {
            "lan" => "lan", "tunnel" => "direct", _ => (string?)path["relay"] ?? "relay"
        });
        if (currentRoute == route) return;
        currentRoute = route;
        RouteChanged?.Invoke(this, route);
    }

    private async Task HeartbeatAsync(Action<string> onError, CancellationToken cancel)
    {
        try
        {
            using var tick = new PeriodicTimer(TimeSpan.FromSeconds(20));
            while (await tick.WaitForNextTickAsync(cancel).ConfigureAwait(false))
            {
                await ProbeAsync(TimeSpan.FromSeconds(15)).ConfigureAwait(false);
                if (remote != null) UpdateRoute(remote.Path);
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
        catch (Exception e) when (e is IOException or ObjectDisposedException or OperationCanceledException)
        {
            HeartbeatExpired = e is OperationCanceledException;
            MobileDiagnostics.Record("heartbeat-failed", e);
            await FailAsync(e, onError).ConfigureAwait(false);
        }
    }

    private async Task<string?> ReadAsync(CancellationToken cancel)
    {
        if (reader is null) throw new IOException("No host connected.");
        var line = await reader.ReadLineAsync(cancel).ConfigureAwait(false);
        if (line is { Length: > 16777216 }) throw new InvalidDataException("Host response exceeds the protocol limit.");
        return line;
    }

    private async Task WriteAsync(string line, CancellationToken cancel)
    {
        if (output is null) throw new IOException("No host connected.");
        if (Encoding.UTF8.GetByteCount(line) > 16777216)
            throw new InvalidDataException("This request exceeds the 16 MiB protocol limit.");
        await output.WriteLineAsync(line.AsMemory(), cancel).ConfigureAwait(false);
        await output.FlushAsync(cancel).ConfigureAwait(false);
    }

    private async Task CloseAsync()
    {
        await CloseAllPreviewsAsync().ConfigureAwait(false);
        if (remote != null)
        {
            if (pump != null) await pump.ConfigureAwait(false);
            await writer.WaitAsync().ConfigureAwait(false);
            try { await remote.DisposeAsync().ConfigureAwait(false); }
            finally { writer.Release(); }
        }
        if (devices != null) await devices.DisposeAsync().ConfigureAwait(false);
        if (devices != null) MobileDiagnostics.Record("transport-closed");
#if TCODE_DESKTOP
        if (pipe != null)
        {
            try
            {
                if (pump != null) await pump.ConfigureAwait(false);
                await writer.WaitAsync().ConfigureAwait(false);
                try { await Host.LocalEndpoint.DetachAsync(pipe).ConfigureAwait(false); }
                finally { writer.Release(); }
            }
            finally { await pipe.DisposeAsync().ConfigureAwait(false); }
        }
        await StopChildAsync().ConfigureAwait(false);
#endif
        if (heartbeat != null) await heartbeat.ConfigureAwait(false);
    }

    internal static async Task<string> PairAsync(string invitation, string? address = null, CancellationToken cancel = default)
    {
        await using var pairing = new Pairing();
        return await pairing.PairAsync(invitation, address, cancel).ConfigureAwait(false);
    }

    internal sealed class Pairing : IAsyncDisposable
    {
        private sealed record Ready(string Id, RemoteClient Client);
        private readonly Lock gate = new();
        private Ready? ready;
        private bool disposed;

        internal RemoteClient? Take(string id)
        {
            lock (gate)
            {
                if (ready?.Id != id) return null;
                var client = ready.Client;
                ready = null;
                return client;
            }
        }

        private void Cancel(Ready attempt)
        {
            lock (gate)
            {
                if (ready != attempt) return;
                ready = null;
            }
            _ = attempt.Client.DisposeAsync();
        }

        internal async Task<string> PairAsync(string invitation, string? address, CancellationToken cancel)
        {
#if TCODE_DESKTOP
            Host.ProfilePaths.RequireRelocated(DeviceDataDirectory);
#elif ANDROID
            if (!await MobileDiscovery.RequestLocalNetwork().WaitAsync(cancel) && (address != null ||
                invitation.Contains("traverse=off", StringComparison.OrdinalIgnoreCase)))
                throw new IOException("local_network_denied");
#endif
            using var network = AcquireDiscovery();
            var client = Client();
            Ready attempt;
            Ready? previous;
            try
            {
                var data = await client.PairAsync(invitation, address, cancel).ConfigureAwait(false);
                string id = (string?)data["host_id"] ?? throw new InvalidDataException("Missing paired machine ID.");
                attempt = new(id, client);
                lock (gate)
                {
                    cancel.ThrowIfCancellationRequested();
                    ObjectDisposedException.ThrowIf(disposed, this);
                    previous = ready;
                    ready = attempt;
                }
            }
            catch
            {
                await client.DisposeAsync().ConfigureAwait(false);
                throw;
            }
            cancel.Register(() => Cancel(attempt));
            if (previous != null) await previous.Client.DisposeAsync().ConfigureAwait(false);
            return attempt.Id;
        }

        public ValueTask DisposeAsync()
        {
            Ready? remaining;
            lock (gate)
            {
                disposed = true;
                remaining = ready;
                ready = null;
            }
            return remaining?.Client.DisposeAsync() ?? default;
        }
    }

    internal static async Task<JsonArray> ListHostsAsync()
    {
        await using var client = Client();
        return client.List();
    }

    internal static async Task ForgetAsync(string id)
    {
        await using var client = Client();
        client.Forget(id);
    }

    private static Task<JsonNode?> StoreWhileOffline(string host, JsonObject request)
        => UseOutboxAsync(host, request, CancellationToken.None);

    private Task<JsonNode?> OutboxAsync(JsonObject request, CancellationToken cancel)
        => UseOutboxAsync(machine, request, cancel);

    private static async Task<JsonNode?> UseOutboxAsync(string host, JsonObject request, CancellationToken cancel)
    {
        if (request["command"]?["type"] is JsonNode type && !DeliveryPolicy.Save(type.GetValue<string>()))
            return new JsonObject { ["saved"] = false };
        var dir = System.IO.Path.Combine(DeviceDataDirectory, "outbox");
        var id = Convert.ToHexStringLower(SHA256.HashData(Encoding.UTF8.GetBytes(host)));
        var path = System.IO.Path.Combine(dir, id + ".json");
        await OutboxAccess.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            if (OperatingSystem.IsWindows()) Directory.CreateDirectory(dir);
            else Directory.CreateDirectory(dir, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
            await using var ownership = await LockOutboxAsync(path + ".lock", cancel).ConfigureAwait(false);
            var entries = File.Exists(path)
                ? JsonNode.Parse(await File.ReadAllTextAsync(path, cancel).ConfigureAwait(false)) as JsonArray
                    ?? throw new InvalidDataException("Invalid pending commands.")
                : new JsonArray();
            var box = new Outbox(entries);
            var answer = box.Handle(request);
            if (box.Dirty)
            {
                var file = path + ".new";
                await File.WriteAllTextAsync(file, entries.ToJsonString(), cancel).ConfigureAwait(false);
                File.Move(file, path, true);
            }
            return answer;
        }
        finally { OutboxAccess.Release(); }
    }

    private static async Task<FileStream> LockOutboxAsync(string file, CancellationToken cancel)
    {
        long until = Environment.TickCount64 + 3000;
        while (true)
        {
            try { return new FileStream(file, FileMode.OpenOrCreate, FileAccess.ReadWrite, FileShare.None); }
            catch (IOException) when (Environment.TickCount64 < until)
            {
                await Task.Delay(20, cancel).ConfigureAwait(false);
            }
        }
    }
}
#endif
