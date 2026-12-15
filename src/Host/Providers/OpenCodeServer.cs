using System.Net;
using System.Net.Http.Headers;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class OpenCodeServer : IAsyncDisposable
{
    private readonly HttpClient http = new(new SocketsHttpHandler { UseProxy = false, AllowAutoRedirect = false });
    private readonly HarnessCommand launch;
    private readonly HarnessCommand client;
    private readonly CancellationToken stopping;
    private HarnessProcess? process;
    private Task? drain;
    private HttpResponseMessage? events;
    private StreamReader? reader;
    internal string Directory { get; set; }

    internal OpenCodeServer(HarnessCommand command, IReadOnlyList<McpEndpoint> servers, CancellationToken stopping)
    {
        this.stopping = stopping;
        Directory = command.Cwd;
        var password = Convert.ToHexStringLower(RandomNumberGenerator.GetBytes(24));
        var credentials = Convert.ToBase64String(Encoding.UTF8.GetBytes("opencode:" + password));
        http.DefaultRequestHeaders.Authorization = new AuthenticationHeaderValue("Basic", credentials);
        client = command.WithEnv("OPENCODE_PASSWORD", password);
        var configured = client;
        if (servers.Count > 0)
        {
            var content = command.Environment.GetValueOrDefault("OPENCODE_CONFIG_CONTENT") ??
                Environment.GetEnvironmentVariable("OPENCODE_CONFIG_CONTENT");
            configured = configured.WithEnv("OPENCODE_CONFIG_CONTENT", MergeConfig(content, servers).ToJsonString());
        }
        launch = configured with
        {
            Arguments = ["serve", .. command.Arguments, "--stdio", "--hostname", "127.0.0.1"],
            Secrets = [.. configured.Secrets, credentials, .. servers.Select(server => server.Bearer)]
        };
    }

    internal static async Task<(string Root, JsonObject[] Documents)> GlobalConfigAsync(HarnessCommand command, CancellationToken cancel)
    {
        var path = (await command.Append("debug", "paths", "config").RunAsync(cancel)).RequireSuccess().Trim();
        var config = (await command.Append("debug", "config", "--standalone").RunAsync(cancel)).RequireSuccess();
        if (JsonNode.Parse(config) is not JsonArray sources)
            throw new InvalidDataException("Expected OpenCode configuration sources.");
        var documents = sources.OfType<JsonObject>().Where(source => source.Text("type") == "document"
            && Path.GetDirectoryName(source.Text("path")) == path).Select(source => source.Object("info")).OfType<JsonObject>().ToArray();
        return (path, documents);
    }

    internal static JsonObject MergeConfig(string? content, IReadOnlyList<McpEndpoint> servers)
    {
        var config = content is null ? new JsonObject() : ParseObject(content) ??
            throw new ProtocolException("invalid_configuration", "OPENCODE_CONFIG_CONTENT must contain a JSON object to attach MCP servers.");
        var entries = config.Ensure("mcp").Ensure("servers");
        foreach (var server in servers)
            entries[server.Name] = new JsonObject
            {
                ["type"] = "remote", ["url"] = server.Url.AbsoluteUri, ["codemode"] = false,
                ["headers"] = new JsonObject { ["Authorization"] = "Bearer " + server.Bearer }
            };
        return config;
    }

    internal async Task StartAsync(CancellationToken cancel)
    {
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(cancel, stopping);
        timeout.CancelAfter(TimeSpan.FromSeconds(60));
        try
        {
            await ConnectAsync(timeout.Token);
            while (!(await GetAsync("/api/plugin", timeout.Token)).Rows("data").Any())
                while ((await NextAsync(timeout.Token)).Text("type") != "plugin.updated") { }
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested && !stopping.IsCancellationRequested)
        {
            throw new TimeoutException("OpenCode did not load its plugins within 60 seconds.");
        }
    }

    internal HarnessCommand Client() => client.Append("--server", http.BaseAddress!.AbsoluteUri);

    private async Task ConnectAsync(CancellationToken cancel)
    {
        process = await HarnessProcess.StartAsync(launch, stopping);
        var line = await process.Output.ReadLineAsync(cancel);
        drain = process.Output.BaseStream.CopyToAsync(Stream.Null, stopping);
        if (!Uri.TryCreate(ParseObject(line).Text("url"), UriKind.Absolute, out var endpoint) ||
            endpoint.Scheme != "http" || !endpoint.IsLoopback || endpoint.UserInfo.Length > 0)
            throw await StartupFailureAsync("OpenCode did not announce a local HTTP endpoint.");
        http.BaseAddress = endpoint;
        while (true)
        {
            if (process.Exited) throw await StartupFailureAsync("OpenCode exited before its API became available.");
            try
            {
                using var response = await http.GetAsync("/api/info", cancel);
                if (response.StatusCode == HttpStatusCode.OK) break;
                if (response.StatusCode == HttpStatusCode.InternalServerError)
                    throw await StartupFailureAsync("OpenCode failed to start.");
                if (response.StatusCode is HttpStatusCode.Unauthorized or HttpStatusCode.Forbidden)
                    throw await StartupFailureAsync("OpenCode rejected the local API credentials.");
            }
            catch (HttpRequestException) { }
            await Task.Delay(100, cancel);
        }
        events = await http.GetAsync("/api/event", HttpCompletionOption.ResponseHeadersRead, cancel);
        events.EnsureSuccessStatusCode();
        reader = new StreamReader(await events.Content.ReadAsStreamAsync(cancel), Encoding.UTF8);
        while ((await NextAsync(cancel)).Text("type") != "server.connected") { }
    }

    private async Task<IOException> StartupFailureAsync(string reason)
    {
        Stop();
        if (process is not null)
        {
            var diagnostic = (await process.ErrorOutput.WaitAsync(TimeSpan.FromSeconds(2))).Trim();
            if (diagnostic.Length > 0) reason += "\n" + diagnostic;
        }
        return new IOException(reason);
    }

    internal async Task<JsonObject> NextAsync(CancellationToken cancel)
    {
        var data = new StringBuilder();
        while (await reader!.ReadLineAsync(cancel) is { } line)
        {
            if (line.StartsWith("data:", StringComparison.Ordinal))
            {
                if (data.Length > 0) data.Append('\n');
                data.Append(line.AsSpan(line.StartsWith("data: ", StringComparison.Ordinal) ? 6 : 5));
            }
            else if (line.Length == 0 && data.Length > 0)
                return ParseObject(data.ToString()) ?? throw new InvalidDataException("OpenCode sent invalid SSE data.");
        }
        throw new EndOfStreamException("OpenCode closed the event stream.");
    }

    internal Task<JsonObject> GetAsync(string path, CancellationToken cancel)
        => SendAsync(HttpMethod.Get, path, null, cancel);

    internal Task<JsonObject> PostAsync(string path, JsonNode? body, CancellationToken cancel)
        => SendAsync(HttpMethod.Post, path, body, cancel);

    internal async Task<JsonObject> SendAsync(HttpMethod method, string path, JsonNode? body, CancellationToken cancel, string? directory = null)
    {
        if (!path.StartsWith("/api/", StringComparison.Ordinal))
            throw new InvalidOperationException("Unexpected OpenCode API path.");
        using var request = new HttpRequestMessage(method, path);
        request.Headers.Add("x-opencode-directory", Uri.EscapeDataString(directory ?? Directory));
        if (body is not null) request.Content = new StringContent(body.ToJsonString(), Encoding.UTF8, "application/json");
        using var response = await http.SendAsync(request, cancel);
        var text = await response.Content.ReadAsStringAsync(cancel);
        if (!response.IsSuccessStatusCode)
        {
            var detail = ParseObject(text).Text("message") ?? text[..Math.Min(65536, text.Length)];
            throw new HttpRequestException($"OpenCode HTTP {(int)response.StatusCode}. {launch.Redact(detail)}", null, response.StatusCode);
        }
        if (string.IsNullOrWhiteSpace(text)) return new();
        var node = JsonNode.Parse(text);
        return node as JsonObject ?? new JsonObject { ["data"] = node };
    }

    internal void Stop() => process?.Stop();

    public async ValueTask DisposeAsync()
    {
        Stop();
        reader?.Dispose();
        events?.Dispose();
        http.Dispose();
        if (process is not null) await process.DisposeAsync();
        if (drain is not null)
            try { await drain; }
            catch (Exception e) when (e is IOException or ObjectDisposedException or OperationCanceledException) { }
    }
}
