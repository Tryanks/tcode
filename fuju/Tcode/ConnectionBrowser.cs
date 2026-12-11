#if TCODE_BROWSER
using System.Net.Http.Headers;
using System.Net.WebSockets;
using System.Runtime.InteropServices.JavaScript;
using System.Runtime.Versioning;
using System.Text;
using System.Text.Json.Nodes;

[assembly: SupportedOSPlatform("browser")]

namespace Tcode;

internal sealed partial class Connection
{
    private readonly ClientWebSocket socket = new();
    private readonly HttpClient http = new();
    private Uri? origin;
    private string token = string.Empty;
    private readonly byte[] buffer = new byte[32 * 1024];

    [JSImport("globalThis.tcodeBrowser.context")]
    private static partial string BrowserContext();

    [JSImport("globalThis.tcodeBrowser.outbox")]
    private static partial Task<string> BrowserOutbox(string request);

    private static async Task<JsonNode?> StoreWhileOffline(string host, JsonObject request)
        => JsonNode.Parse(await BrowserOutbox(request.ToJsonString()));

    private async Task<JsonNode?> OutboxAsync(JsonObject request, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        return JsonNode.Parse(await BrowserOutbox(request.ToJsonString()));
    }

    [JSImport("globalThis.tcodeBrowser.signIn")]
    private static partial void SignIn();

    private async Task OpenAsync(string? hostId, CancellationToken cancel)
    {
        var context = JsonNode.Parse(BrowserContext()) ?? throw new IOException("Browser session unavailable.");
        if (hostId != null && hostId != (string?)context["host_id"]) throw new IOException("Different serving machine.");
        token = (string?)context["token"] ?? throw new IOException("Browser sign-in required.");
        origin = new Uri((string)context["origin"]!);
        var ws = new UriBuilder(origin) { Path = "/ws", Scheme = origin.Scheme == "https" ? "wss" : "ws" }.Uri;
        using var handshake = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        handshake.CancelAfter(TimeSpan.FromSeconds(15));
        await socket.ConnectAsync(ws, handshake.Token);
        var hello = new JsonObject
        {
            ["type"] = "hello", ["protocol_version"] = context["protocol_version"]?.DeepClone(),
            ["token"] = token, ["device"] = context["device"]?.DeepClone()
        };
        await WriteAsync(hello.ToJsonString(), handshake.Token);
        var response = JsonNode.Parse(await ReadAsync(handshake.Token) ?? throw new EndOfStreamException());
        if ((string?)response?["reason"] == "token") SignIn();
        if ((string?)response?["type"] != "hello_ok" ||
            (int?)response?["protocol_version"] != (int?)context["protocol_version"])
        {
            CanRetry = false;
            throw new IOException((string?)response?["reason"] ?? "Browser protocol mismatch.");
        }
    }

    private async Task WriteAsync(string line, CancellationToken cancel) =>
        await socket.SendAsync(Encoding.UTF8.GetBytes(line).AsMemory(), WebSocketMessageType.Text, true, cancel);

    private async Task<string?> ReadAsync(CancellationToken cancel)
    {
        using var message = new MemoryStream();
        ValueWebSocketReceiveResult frame;
        do
        {
            frame = await socket.ReceiveAsync(buffer.AsMemory(), cancel);
            if (frame.MessageType == WebSocketMessageType.Close) return null;
            if (frame.MessageType != WebSocketMessageType.Text || message.Length + frame.Count > 16 * 1024 * 1024)
                throw new InvalidDataException("Invalid host message.");
            message.Write(buffer, 0, frame.Count);
        } while (!frame.EndOfMessage);
        return Encoding.UTF8.GetString(message.GetBuffer(), 0, checked((int)message.Length));
    }

    internal async Task CopyOriginalAsync(JsonNode target, Stream destination, CancellationToken cancel)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get,
            new Uri(origin ?? throw new IOException("Connection closed."), "/original?target=" + Uri.EscapeDataString(target.ToJsonString())));
        request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
        using var response = await http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, cancel);
        response.EnsureSuccessStatusCode();
        using var reader = await response.Content.ReadAsStreamAsync(cancel);
        await reader.CopyToAsync(destination, cancel);
    }

    private Task CloseAsync()
    {
        socket.Dispose();
        http.Dispose();
        return Task.CompletedTask;
    }

    internal static Task<string> PairAsync(string invitation, string? address = null) =>
        Task.FromException<string>(new NotSupportedException("The browser connects to its serving machine."));

    internal static Task ForgetAsync(string id)
        => Task.FromException(new NotSupportedException("The browser connects to its serving machine."));

    internal static Task<JsonArray> ListHostsAsync()
    {
        var host = JsonNode.Parse(BrowserContext());
        return Task.FromResult(new JsonArray(new JsonObject
        {
            ["host_id"] = host?["host_id"]?.DeepClone(), ["name"] = host?["name"]?.DeepClone()
        }));
    }
}
#endif
