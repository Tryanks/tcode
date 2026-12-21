using System.Collections.Concurrent;
using System.IO.Compression;
using System.Net;
using System.Security.Cryptography;
using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Host;

internal sealed partial class RemoteListener
{
    private readonly NativeHosting owner;
    private readonly HostRuntime host;
    private readonly Func<HostPeer, Stream, Stream, CancellationToken, Task>? serve;
    private readonly bool advertise;
    private readonly CancellationTokenSource lifetime;
    private readonly ConcurrentDictionary<IrohLink, Attachment> connections = [];
    private readonly SemaphoreSlim groupWake = new(0, 1);
    private readonly SemaphoreSlim machineSlots = new(4, 4);
    private readonly SemaphoreSlim originalSlots = new(16, 16);
    private readonly EditorServer ssh;
    private Task? running;
    internal IrohEndpoint Endpoint { get; }
    internal Traverse Network { get; }
    internal string[] Sources { get; }

    public RemoteListener(NativeHosting owner, HostRuntime host, IrohEndpoint endpoint, Traverse network, string[] sources,
        Func<HostPeer, Stream, Stream, CancellationToken, Task>? serve, bool advertise)
    {
        this.owner = owner;
        this.host = host;
        this.serve = serve;
        this.advertise = advertise;
        Endpoint = endpoint;
        Network = network;
        Sources = sources;
        lifetime = CancellationTokenSource.CreateLinkedTokenSource(host.Stopping);
        ssh = new EditorServer(host.DataDirectory);
    }

    private sealed class Attachment(IrohLink link, CancellationToken cancel) : IDisposable
    {
        internal readonly CancellationTokenSource Lifetime = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        internal readonly SemaphoreSlim Tunnels = new(56);
        internal HostPeer? Peer;
        internal int Main;
        internal string Id { get; } = "iroh:" + Guid.NewGuid().ToString("N");

        internal void Close(long code, string reason)
        {
            try { Lifetime.Cancel(); }
            catch (ObjectDisposedException) { }
            link.Close(code, reason);
        }

        public void Dispose()
        {
            Close(0, "done");
            Lifetime.Dispose();
            Tunnels.Dispose();
        }
    }

    internal void Start(byte[] key)
    {
        var name = owner.Registry!.Name;
        running = Task.Run(async () =>
        {
            var token = lifetime.Token;
            try
            {
                await Task.WhenAll(AcceptAsync(token), GroupLoopAsync(token), WatchAsync(name, token),
                    Network.MaintainAsync(Endpoint, key, () => host.Post(() => owner.Notify(this)), token));
            }
            catch (OperationCanceledException) when (token.IsCancellationRequested) { }
            finally { CryptographicOperations.ZeroMemory(key); }
        });
    }

    internal void Stop() => lifetime.Cancel();

    internal async ValueTask DisposeAsync()
    {
        Stop();
        try { if (running != null) await running; }
        finally
        {
            foreach (var pair in connections) pair.Value.Close(0, "shutdown");
            foreach (var machine in outbound.Keys) DropMachine(machine);
            await Endpoint.DisposeAsync();
            await ssh.DisposeAsync();
            lifetime.Dispose();
            groupWake.Dispose();
            machineSlots.Dispose();
            originalSlots.Dispose();
        }
    }

    internal JsonObject? Path(string device)
    {
        foreach (var (link, attachment) in connections)
        {
            if (attachment.Peer?.DeviceId != device || attachment.Lifetime.IsCancellationRequested) continue;
            try { return link.Path.ToJson(); }
            catch (ObjectDisposedException) { }
        }
        return null;
    }

    internal void EnforceChanges(bool membership)
    {
        foreach (var (_, active) in connections)
        {
            var peer = active.Peer;
            if (peer == null) continue;
            if (!owner.Access.Current(peer)) active.Close(3, "revoked");
            else if (membership && peer.Full && peer.DeviceId != null) active.Close(4, "group changed");
        }
        foreach (var id in outbound.Keys)
            if (owner.Registry?.Machine(id) == null) DropMachine(id);
    }

    private static void Trace(string operation, Exception error)
        => System.Diagnostics.Trace.TraceWarning("Tcode {0}: {1}", operation, error.Message);

    private async Task WatchAsync(string name, CancellationToken cancel)
    {
        LocalDiscovery? publication = null;
        string[] previous = [];
        string? relay = null;
        string? paths = null;
        bool? invited = null;
        try
        {
            while (!cancel.IsCancellationRequested)
            {
                var address = Endpoint.Address();
                if (advertise && !address.Addresses.SequenceEqual(previous))
                {
                    previous = address.Addresses;
                    try
                    {
                        publication?.Dispose();
                        publication = LocalDiscovery.Publish(Endpoint.Id, name, Endpoint.Port,
                            address.Addresses.Select(a => IPEndPoint.Parse(a).Address));
                    }
                    catch (Exception e) { Trace("LAN announcement", e); }
                }
                var changed = address.Relay != relay;
                relay = address.Relay;
                await host.OnHostAsync(async () =>
                {
                    if (cancel.IsCancellationRequested) return;
                    var live = string.Join('\n', connections.Values.Select(p => p.Peer?.DeviceId)
                        .OfType<string>().Distinct().Order().Select(id => id + Path(id)?.ToJsonString()));
                    if (paths != live || changed || invited != owner.Registry?.HasInvite)
                    {
                        paths = live;
                        invited = owner.Registry?.HasInvite;
                        owner.Notify(this);
                    }
                    if (changed && owner.Registry?.Group != null)
                        await owner.EditAsync(this, next => { next.RefreshMachine(Sources, relay); return true; }, cancel);
                });
                await Task.Delay(TimeSpan.FromSeconds(1), cancel);
            }
        }
        finally { publication?.Dispose(); }
    }

    private async Task AcceptAsync(CancellationToken cancel)
    {
        var tasks = new HashSet<Task>();
        try
        {
            while (!cancel.IsCancellationRequested)
            {
                tasks.RemoveWhere(t => t.IsCompleted);
                if (tasks.Count >= 128)
                {
                    await Task.WhenAny(tasks).WaitAsync(cancel);
                    continue;
                }
                try
                {
                    var incoming = await Endpoint.AcceptPendingAsync(cancel);
                    if (incoming == null) break;
                    tasks.Add(HandleAsync(incoming, cancel));
                }
                catch (IOException error)
                {
                    Trace("incoming handshake", error);
                    await Task.Delay(100, cancel);
                }
            }
        }
        finally { await Task.WhenAll(tasks); }
    }

    private async Task HandleAsync(Task<IrohLink> incoming, CancellationToken cancel)
    {
        try
        {
            using var link = await incoming;
            using var active = new Attachment(link, cancel);
            var stop = active.Lifetime.Token;
            if (link.Protocol is IrohEndpoint.Pair or IrohEndpoint.Group)
            {
                await HandshakeAsync(link, stop);
                return;
            }
            if (link.Protocol != IrohEndpoint.Main) return;
            var known = await host.OnHostAsync(() =>
            {
                var identity = owner.Registry;
                if (identity == null || stop.IsCancellationRequested) return false;
                if (identity.Machine(link.RemoteId) is { } machine && link.RemoteId != identity.Id)
                    active.Peer = new HostPeer(active.Id, MachineId: link.RemoteId, Name: machine.String("name"));
                return active.Peer != null || identity.HasDevice(link.RemoteId);
            });
            if (!known)
            {
                using var timeout = Timeout(stop);
                using var stream = await link.AcceptAsync(timeout.Token);
                await ReadAsync(new BufferedStream(stream), timeout.Token);
                await FinishAsync(stream, RemoteRegistry.Rejected("unpaired", "hello_rejected"), timeout.Token);
                return;
            }
            connections[link] = active;
            var tasks = new HashSet<Task>();
            try
            {
                while (!stop.IsCancellationRequested)
                {
                    tasks.RemoveWhere(t => t.IsCompleted);
                    if (tasks.Count >= 64)
                    {
                        await Task.WhenAny(tasks).WaitAsync(stop);
                        continue;
                    }
                    var stream = await link.AcceptAsync(stop);
                    tasks.Add(StreamAsync(active, link, stream, stop));
                }
            }
            finally
            {
                connections.TryRemove(link, out _);
                active.Lifetime.Cancel();
                await Task.WhenAll(tasks);
                host.Post(() => owner.Notify(this));
            }
        }
        catch (Exception e) when (e is IOException or OperationCanceledException or ObjectDisposedException) { }
        catch (Exception error) { Trace("remote connection", error); }
    }

    private async Task HandshakeAsync(IrohLink link, CancellationToken cancel)
    {
        using var timeout = Timeout(cancel);
        var pairing = link.Protocol == IrohEndpoint.Pair;
        using var stream = await link.AcceptAsync(timeout.Token);
        var request = await ReadMessageAsync(stream, timeout.Token, pairing ? ControlLimit : GroupLimit, 5);
        JsonObject reply;
        try
        {
            if (pairing && (string?)request["type"] != "pair") reply = RemoteRegistry.Rejected("expected a pair line", "refused");
            else
            {
                var path = link.Path;
                reply = await host.OnHostAsync(() => owner.EditAsync(this, next => pairing ?
                    next.Pair(link.RemoteId, request) : next.ReceiveGroup(link.RemoteId, request, path), timeout.Token));
            }
        }
        catch (Exception error) when (error is InvalidDataException or InvalidOperationException or ProtocolException)
        {
            reply = RemoteRegistry.Rejected("invalid", pairing ? "pair_rejected" : "rejected");
        }
        catch (Exception error) when (error is IOException or UnauthorizedAccessException)
        {
            Trace("saving remote membership", error);
            reply = RemoteRegistry.Rejected("busy", pairing ? "pair_rejected" : "rejected");
        }
        await FinishAsync(stream, reply, timeout.Token, pairing ? RosterLimit : GroupLimit);
    }

    private static async Task FinishAsync(IrohStream stream, JsonObject reply, CancellationToken cancel, int max = ControlLimit)
    {
        using var timeout = Timeout(cancel, 15);
        await WriteAsync(stream, reply, timeout.Token, max);
        await stream.FinishAsync(timeout.Token);
        await stream.WaitSentAsync(timeout.Token);
    }

    private static Task RefuseAsync(IrohStream stream, string reason, CancellationToken cancel)
        => FinishAsync(stream, RemoteRegistry.Rejected(reason, "refused"), cancel);

    private async Task StreamAsync(Attachment active, IrohLink link, IrohStream stream, CancellationToken cancel)
    {
        using var input = new BufferedStream(stream);
        try
        {
            var request = await ReadAsync(input, cancel);
            var type = request.String("type");
            if (active.Peer is { MachineId: not null } machine)
            {
                if (type == "machine") await ServeMachineAsync(machine, input, stream, request, cancel);
                else await RefuseAsync(stream, "Machine requests only.", cancel);
                return;
            }
            if (type == "hello")
            {
                if (Interlocked.Exchange(ref active.Main, 1) != 0)
                {
                    await RefuseAsync(stream, "One main stream per connection.", cancel);
                    return;
                }
                try { await ServeAsync(active, link, stream, input, request, cancel); }
                finally { active.Close(0, "main stream closed"); }
                return;
            }
            var peer = await host.OnHostAsync(() => active.Peer != null && owner.Access.Current(active.Peer) ? active.Peer : null);
            if (peer == null) await RefuseAsync(stream, "hello required", cancel);
            else if (peer.ViewOnly) await RefuseAsync(stream, "This connection is read-only.", cancel);
            else if (type == "original")
                await OriginalAsync(peer, request["target"]!.AsObject(), stream, cancel);
            else if (type is "connect" or "ssh")
                await TunnelAsync(active, peer, request, input, stream, cancel);
            else await RefuseAsync(stream, "Unknown stream.", cancel);
        }
        catch (Exception e) when (e is IOException or OperationCanceledException or ObjectDisposedException) { }
        catch (Exception e) { Trace("stream", e); }
    }

    private async Task ServeAsync(Attachment active, IrohLink link, IrohStream stream, BufferedStream input,
        JsonObject request, CancellationToken cancel)
    {
        if (!ProtocolVersion.Accept(request, out var responseVersion))
        {
            var rejection = RemoteRegistry.Rejected("protocol", "hello_rejected");
            rejection["version"] = ProtocolVersion.Description();
            await FinishAsync(stream, rejection, cancel);
            return;
        }
        var claim = RemoteRegistry.DeviceClaim(request);
        var reply = await host.OnHostAsync(async () =>
        {
            if (serve == null || owner.Registry?.HasDevice(link.RemoteId) != true)
                return RemoteRegistry.Rejected("unpaired", "hello_rejected");
            await owner.EditAsync(this, next => { next.RefreshDevice(link.RemoteId, claim); return true; }, cancel);
            active.Peer = owner.Registry.Admit(link.RemoteId, active.Id);
            if (active.Peer == null) return RemoteRegistry.Rejected("closed", "hello_rejected");
            var hello = ProtocolVersion.Header("hello_ok", responseVersion);
            hello["host_name"] = owner.Registry.Name;
            if (active.Peer.SpaceId == null && owner.Registry.RosterFor(link.RemoteId) is { } roster)
                hello["group"] = roster;
            owner.Notify(this);
            return hello;
        });
        if (active.Peer == null) { await FinishAsync(stream, reply, cancel); return; }
        await WriteAsync(stream, reply, cancel, RosterLimit);
        await using var reader = new DeflateStream(input, CompressionMode.Decompress, leaveOpen: true);
        await using var writer = new DeflateStream(stream, CompressionLevel.Fastest, leaveOpen: true);
        await serve!(active.Peer, reader, writer, cancel);
    }
}
