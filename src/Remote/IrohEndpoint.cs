using System.Net;
using System.Net.Sockets;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Remote.IrohNative;

namespace Tcode.Remote;

internal sealed record Relay(string Url, ushort? QuicPort, string? Region);
internal sealed record DialTarget(string Id, string? Relay, string[] Addresses);
internal sealed record NetworkPath(bool Direct, bool Lan, string? Relay, bool Probing, string? Address, ulong Latency)
{
    internal static bool IsLocal(IPAddress address)
    {
        if (IPAddress.IsLoopback(address)) return true;
        if (address.IsIPv4MappedToIPv6) address = address.MapToIPv4();
        if (address.AddressFamily == AddressFamily.InterNetworkV6) return address.IsIPv6LinkLocal || address.IsIPv6UniqueLocal;
        var bytes = address.GetAddressBytes();
        return bytes[0] == 10 || bytes[0] == 192 && bytes[1] == 168 ||
            bytes[0] == 172 && bytes[1] is >= 16 and <= 31 || bytes[0] == 169 && bytes[1] == 254;
    }

    internal JsonObject ToJson() => new()
    {
        ["direct"] = Direct, ["lan"] = Lan, ["relay"] = Relay, ["probing_direct"] = Probing
    };
}

internal sealed class IrohEndpoint : IAsyncDisposable
{
    internal const string Main = "tcode/1";
    internal const string Pair = "tcode/pair/1";
    internal const string Group = "tcode/group/1";
    private readonly IrohHandle endpoint;
    private int closed;
    internal string Id { get; }

    private IrohEndpoint(IrohHandle endpoint, string id) => (this.endpoint, Id) = (endpoint, id);

    internal static string PublicId(byte[] secret)
    {
        if (UniffiContractVersion() != 30) throw new IOException("Unsupported iroh native interface.");
        if (secret.Length != 32) throw new InvalidDataException("Invalid Tcode identity.");
        Status status = default;
        var key = SecretKeyFromBytes(NativeBuffer.Bytes(secret), ref status);
        status.Check();
        var id = SecretKeyPublic(key, ref status);
        status.Check();
        return ReadId(id);
    }

    internal static string ReadId(ulong id)
    {
        Status status = default;
        var key = EndpointIdToBytes(id, ref status);
        status.Check();
        return Convert.ToHexStringLower(key.Payload());
    }

    internal static async Task<IrohEndpoint> BindAsync(byte[] secret, ushort? port,
        IReadOnlyCollection<Relay> relays, bool hosting, CancellationToken cancel)
    {
        var id = PublicId(secret);
        Status status = default;
        var builderId = BuilderNew(ref status);
        status.Check();
        using var builder = new IrohHandle(builderId, CloneBuilder, FreeBuilder);
        BuilderApplyMinimal(builder.Borrow(), ref status);
        status.Check();
        BuilderSecretKey(builder.Borrow(), NativeBuffer.Bytes(secret), ref status);
        status.Check();
        if (hosting)
        {
            BuilderAlpns(builder.Borrow(), NativeBuffer.Strings([Pair, Main, Group]), ref status);
            status.Check();
        }
        if (port is ushort configured)
        {
            BuilderBindAddr(builder.Borrow(), NativeBuffer.Text($"0.0.0.0:{configured}"), ref status);
            status.Check();
        }
        ulong mode;
        if (relays.Count == 0) mode = RelayModeDisabled(ref status);
        else
        {
            var mapId = RelayMapEmpty(ref status);
            status.Check();
            using var map = new IrohHandle(mapId, CloneRelayMap, FreeRelayMap);
            foreach (var relay in relays)
            {
                RelayMapInsert(map.Borrow(), NativeBuffer.Relay(relay.Url, relay.QuicPort), ref status);
                status.Check();
            }
            mode = RelayModeCustom(map.Borrow(), ref status);
        }
        status.Check();
        BuilderRelayMode(builder.Borrow(), mode, ref status);
        status.Check();
        var endpoint = await NativeFuture.Handle(BuilderBind(builder.Borrow()), cancel).ConfigureAwait(false);
        return new IrohEndpoint(new(endpoint, CloneEndpoint, FreeEndpoint), id);
    }

    internal async Task SetRelayAsync(Relay relay, bool enabled, CancellationToken cancel)
    {
        if (enabled)
            await NativeFuture.Done(EndpointInsertRelay(endpoint.Borrow(), NativeBuffer.Relay(relay.Url, relay.QuicPort)), cancel).ConfigureAwait(false);
        else
            await NativeFuture.Boolean(EndpointRemoveRelay(endpoint.Borrow(), NativeBuffer.Text(relay.Url)), cancel).ConfigureAwait(false);
    }

    internal Task OnlineAsync(CancellationToken cancel) => NativeFuture.Done(EndpointOnline(endpoint.Borrow()), cancel);

    internal ushort Port
    {
        get
        {
            Status status = default;
            var sockets = EndpointBoundSockets(endpoint.Borrow(), ref status);
            status.Check();
            var ports = new NativeReader(sockets.Take()).Strings().Select(IPEndPoint.Parse).ToList();
            return checked((ushort)(ports.FirstOrDefault(p => p.AddressFamily == AddressFamily.InterNetwork)
                ?? ports.First()).Port);
        }
    }

    internal DialTarget Address()
    {
        Status status = default;
        var handle = EndpointAddr(endpoint.Borrow(), ref status);
        status.Check();
        using var address = new IrohHandle(handle, CloneEndpointAddr, FreeEndpointAddr);
        var urls = EndpointAddrRelayUrl(address.Borrow(), ref status);
        status.Check();
        var relay = new NativeReader(urls.Take()).OptionalText();
        var direct = EndpointAddrDirectAddresses(address.Borrow(), ref status);
        status.Check();
        return new(Id, relay, new NativeReader(direct.Take()).Strings());
    }

    internal async Task<IrohLink> ConnectAsync(DialTarget target, string protocol, CancellationToken cancel)
    {
        Status status = default;
        var id = EndpointIdFromBytes(NativeBuffer.Bytes(Convert.FromHexString(target.Id)), ref status);
        status.Check();
        var address = EndpointAddrNew(id, NativeBuffer.Optional(target.Relay),
            NativeBuffer.Strings(target.Addresses), ref status);
        status.Check();
        var link = await NativeFuture.Handle(EndpointConnect(endpoint.Borrow(), address,
            NativeBuffer.Bytes(Encoding.UTF8.GetBytes(protocol))), cancel).ConfigureAwait(false);
        var connection = new IrohLink(link);
        if (connection.RemoteId == target.Id && connection.Protocol == protocol) return connection;
        connection.Dispose();
        throw new IOException("The peer identity or negotiated protocol changed.");
    }

    internal async Task<IrohLink?> AcceptAsync(CancellationToken cancel)
    {
        var connecting = await AcceptPendingAsync(cancel).ConfigureAwait(false);
        return connecting == null ? null : await connecting.ConfigureAwait(false);
    }

    internal async Task<Task<IrohLink>?> AcceptPendingAsync(CancellationToken cancel)
    {
        var incoming = (await NativeFuture.Buffer(EndpointAcceptNext(endpoint.Borrow()), cancel)
            .ConfigureAwait(false)).Take();
        var reader = new NativeReader(incoming);
        if (!reader.Flag()) return null;
        var accepting = await NativeFuture.Handle(IncomingAccept(reader.UInt64()), cancel).ConfigureAwait(false);
        return HandshakeAsync(accepting, cancel);
    }

    private static async Task<IrohLink> HandshakeAsync(ulong accepting, CancellationToken cancel)
    {
        var connection = await NativeFuture.Handle(AcceptingConnect(accepting), cancel).ConfigureAwait(false);
        return new IrohLink(connection);
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref closed, 1) != 0) return;
        try { await NativeFuture.Done(EndpointClose(endpoint.Borrow()), CancellationToken.None).ConfigureAwait(false); }
        finally { endpoint.Dispose(); }
    }
}

internal sealed class IrohLink : IDisposable
{
    private readonly IrohHandle connection;
    private int disposed;
    internal string Protocol { get; }
    internal string RemoteId { get; }

    internal IrohLink(ulong handle)
    {
        connection = new IrohHandle(handle, CloneConnection, FreeConnection);
        try
        {
            Status status = default;
            var id = ConnectionRemoteId(connection.Borrow(), ref status);
            status.Check();
            RemoteId = IrohEndpoint.ReadId(id);
            var protocol = ConnectionAlpn(connection.Borrow(), ref status);
            status.Check();
            Protocol = Encoding.UTF8.GetString(protocol.Payload());
            ConnectionSetMaxConcurrentBiStreams(connection.Borrow(), 64, ref status);
            status.Check();
            ConnectionSetMaxConcurrentUniStreams(connection.Borrow(), 0, ref status);
            status.Check();
        }
        catch { connection.Dispose(); throw; }
    }

    internal NetworkPath Path
    {
        get
        {
            Status status = default;
            var paths = ConnectionPaths(connection.Borrow(), ref status);
            status.Check();
            var data = new NativeReader(paths.Take());
            var count = data.Int32();
            NetworkPath? selected = null;
            var probing = false;
            for (var i = 0; i < count; i++)
            {
                data.Text();
                var active = data.Flag();
                var address = data.Text();
                var ip = data.Flag();
                var relay = data.Flag();
                var latency = data.UInt64();
                data.Read(9 * sizeof(ulong) + sizeof(uint));
                if (!active) probing |= ip;
                if (!active && selected != null) continue;
                var local = ip && IPEndPoint.TryParse(address, out var remote) && NetworkPath.IsLocal(remote.Address);
                selected = new NetworkPath(ip, local, relay ? address : null, false, ip ? address : null, latency);
            }
            return selected is not null ? selected with { Probing = !selected.Direct && probing }
                : new NetworkPath(false, false, null, false, null, 0);
        }
    }

    internal async Task<IrohStream> OpenAsync(CancellationToken cancel)
        => new(await NativeFuture.Handle(ConnectionOpenBi(connection.Borrow()), cancel).ConfigureAwait(false));

    internal async Task<IrohStream> AcceptAsync(CancellationToken cancel)
        => new(await NativeFuture.Handle(ConnectionAcceptBi(connection.Borrow()), cancel).ConfigureAwait(false));

    internal async Task<string> ClosedAsync(CancellationToken cancel)
        => Encoding.UTF8.GetString((await NativeFuture.Buffer(ConnectionClosed(connection.Borrow()), cancel)
            .ConfigureAwait(false)).Take());

    internal void Close(long code, string reason)
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        try
        {
            Status status = default;
            ConnectionClose(connection.Borrow(), code, NativeBuffer.Bytes(Encoding.UTF8.GetBytes(reason)), ref status);
            status.Check();
        }
        finally { connection.Dispose(); }
    }

    public void Dispose() => Close(0, "closed");
}
