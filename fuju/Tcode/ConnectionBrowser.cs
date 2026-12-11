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

    private static readonly JsonNode InitialHost = JsonNode.Parse(BrowserContext())!;
    internal static string? ServingHostName => (string?)InitialHost["name"];
    internal static string BrowserDeviceName => (string)InitialHost["browser_family"]!;

    [JSImport("globalThis.tcodeBrowser.outbox")]
    private static partial Task<string> BrowserOutbox(string request);

    private static async Task<JsonNode?> StoreWhileOffline(string host, JsonObject request)
        => JsonNode.Parse(await BrowserOutbox(request.ToJsonString()).ConfigureAwait(false));

    private async Task<JsonNode?> OutboxAsync(JsonObject request, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        // Dismissing a menu disposes its Fuju synchronization context. The IndexedDB
        // transaction and the delivery gate must finish after that control unmounts.
        return JsonNode.Parse(await BrowserOutbox(request.ToJsonString()).ConfigureAwait(false));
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
        await socket.ConnectAsync(ws, handshake.Token).ConfigureAwait(false);
        var hello = new JsonObject
        {
            ["type"] = "hello", ["protocol_version"] = context["protocol_version"]?.DeepClone(),
            ["token"] = token, ["device"] = context["device"]?.DeepClone()
        };
        await WriteAsync(hello.ToJsonString(), handshake.Token).ConfigureAwait(false);
        var response = JsonNode.Parse(await ReadAsync(handshake.Token).ConfigureAwait(false) ?? throw new EndOfStreamException());
        if ((string?)response?["reason"] == "token") SignIn();
        if ((string?)response?["type"] != "hello_ok" ||
            (int?)response?["protocol_version"] != (int?)context["protocol_version"])
        {
            CanRetry = false;
            throw new IOException((string?)response?["reason"] ?? "Browser protocol mismatch.");
        }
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

    internal async Task CopyOriginalAsync(JsonNode target, Stream destination, CancellationToken cancel, Action<ImageTransferProgress>? progress = null)
    {
        using var request = new HttpRequestMessage(HttpMethod.Get,
            new Uri(origin ?? throw new IOException("Connection closed."), "/original?target=" + Uri.EscapeDataString(target.ToJsonString())));
        request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token);
        using var response = await http.SendAsync(request, HttpCompletionOption.ResponseHeadersRead, cancel).ConfigureAwait(false);
        int code = (int)response.StatusCode;
        if (code != 200)
            throw new Rejected(code switch { 401 or 403 => "out_of_scope", 404 => "not_found", 409 => "changed", _ => "io" },
                $"original request failed ({code})");
        long length = response.Content.Headers.ContentLength ?? throw new InvalidDataException("original has no length");
        using var reader = await response.Content.ReadAsStreamAsync(cancel).ConfigureAwait(false);
        Fuju.Size? size = null;
        if (response.Headers.TryGetValues("X-Image-Dimensions", out var dimensions) &&
            dimensions.FirstOrDefault()?.Split('x') is [var w, var h] &&
            int.TryParse(w, out int width) && int.TryParse(h, out int height)) size = new(width, height);
        var status = new ImageTransferProgress(0, length, size, response.Content.Headers.ContentType?.MediaType);
        progress?.Invoke(status);
        byte[] buffer = new byte[64 * 1024];
        int count;
        while ((count = await reader.ReadAsync(buffer, cancel).ConfigureAwait(false)) != 0)
        {
            status = status.Receive(count);
            await destination.WriteAsync(buffer.AsMemory(0, count), cancel).ConfigureAwait(false);
            progress?.Invoke(status);
        }
        status.VerifyComplete();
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
