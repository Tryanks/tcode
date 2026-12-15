#if TCODE_BROWSER
using System.Net.WebSockets;
using System.Runtime.Versioning;
using System.Text;
using System.Text.Json.Nodes;

[assembly: SupportedOSPlatform("browser")]

namespace Tcode;

internal sealed partial class Connection
{
    private readonly ClientWebSocket socket = new();
    private readonly byte[] buffer = new byte[32 * 1024];
    internal static string? ServingHostName => (string?)BrowserSession.Current["host_name"];
    internal static string BrowserDeviceName => (string?)BrowserSession.Current["device_name"] ?? "Browser";

    private static Task<JsonNode?> StoreWhileOffline(string host, JsonObject request)
    {
        if (host != "local" && host != BrowserSession.HostId) throw new IOException("Different serving machine.");
        return Task.FromResult<JsonNode?>(BrowserStorage.Deliver(request));
    }

    private Task<JsonNode?> OutboxAsync(JsonObject request, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        return StoreWhileOffline(machine, request);
    }

    private async Task OpenAsync(string? hostId, CancellationToken cancel)
    {
        using var handshake = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        handshake.CancelAfter(TimeSpan.FromSeconds(15));
        if (!await BrowserSession.CheckAsync(handshake.Token).ConfigureAwait(false))
            throw new IOException("Browser sign-in required.");
        if (hostId != null && hostId != BrowserSession.HostId) throw new IOException("Different serving machine.");
        machine = BrowserSession.HostId;
        var ws = new UriBuilder(BrowserSession.Origin) { Path = "/ws", Scheme = "wss" }.Uri;
        await socket.ConnectAsync(ws, handshake.Token).ConfigureAwait(false);
        var hello = new JsonObject
        {
            ["type"] = "hello", ["protocol_version"] = Remote.ProtocolVersion.Current, ["device_id"] = BrowserSession.DeviceId
        };
        await WriteAsync(hello.ToJsonString(), handshake.Token).ConfigureAwait(false);
        var response = JsonNode.Parse(await ReadAsync(handshake.Token).ConfigureAwait(false) ?? throw new EndOfStreamException());
        if ((string?)response?["reason"] == "token") BrowserSession.Reload();
        if ((string?)response?["type"] != "hello_ok" || (int?)response["protocol_version"] != Remote.ProtocolVersion.Current ||
            (string?)response["host_id"] != machine || (string?)response["device_id"] != BrowserSession.DeviceId)
        {
            CanRetry = false;
            throw new IOException((string?)response?["reason"] ?? "Browser protocol mismatch.");
        }
        Volatile.Write(ref transportPath, (string?)response["path"]);
    }

    private async Task WriteAsync(string line, CancellationToken cancel) =>
        await socket.SendAsync(Encoding.UTF8.GetBytes(line).AsMemory(), WebSocketMessageType.Text, true, cancel).ConfigureAwait(false);

    private async Task<string?> ReadAsync(CancellationToken cancel)
    {
        using var message = new MemoryStream();
        ValueWebSocketReceiveResult frame;
        do
        {
            frame = await socket.ReceiveAsync(buffer.AsMemory(), cancel).ConfigureAwait(false);
            if (frame.MessageType == WebSocketMessageType.Close) return null;
            if (frame.MessageType != WebSocketMessageType.Text || message.Length + frame.Count > 16 * 1024 * 1024)
                throw new InvalidDataException("Invalid host message.");
            message.Write(buffer, 0, frame.Count);
        } while (!frame.EndOfMessage);
        return Encoding.UTF8.GetString(message.GetBuffer(), 0, checked((int)message.Length));
    }

    private Task CloseAsync()
    {
        socket.Dispose();
        return Task.CompletedTask;
    }

    internal sealed class Pairing : IAsyncDisposable
    {
        internal Task<string> PairAsync(string invitation, string? address, CancellationToken cancel) =>
            Task.FromException<string>(new NotSupportedException("The browser connects to its serving machine."));

        public ValueTask DisposeAsync() => default;
    }

    internal static Task ForgetAsync(string id)
        => Task.FromException(new NotSupportedException("The browser connects to its serving machine."));

    internal static Task<JsonArray> ListHostsAsync()
    {
        var host = BrowserSession.Current;
        return Task.FromResult(new JsonArray(new JsonObject
        {
            ["host_id"] = host?["host_id"]?.DeepClone(), ["name"] = host?["host_name"]?.DeepClone()
        }));
    }
}
#endif
