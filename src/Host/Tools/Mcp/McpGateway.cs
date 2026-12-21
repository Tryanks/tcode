using System.Net;
using System.Security.Cryptography;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Http;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed record McpReply(JsonArray Content, bool IsError = false)
{
    public static McpReply TextResult(string value, bool error = false)
        => new(new JsonArray(new JsonObject { ["type"] = "text", ["text"] = value }), error);

    public static McpReply Data(JsonNode? value) => TextResult(value?.ToJsonString() ?? "null");

    public static JsonObject Image(string data, string mime)
        => new() { ["type"] = "image", ["data"] = data, ["mimeType"] = mime };

    public JsonObject ToJson() => new() { ["content"] = Content, ["isError"] = IsError };
}

internal delegate Task<McpReply> McpDispatch(SessionState session, string tool, JsonObject args, CancellationToken cancel);

internal sealed class McpGateway(HostRuntime host, McpDispatch dispatch,
    Action<SessionState, string>? listingRequested = null) : IAsyncDisposable
{
    private sealed class EmbeddedLifetime : IHostLifetime
    {
        public Task WaitForStartAsync(CancellationToken cancellationToken) => Task.CompletedTask;
        public Task StopAsync(CancellationToken cancellationToken) => Task.CompletedTask;
    }

    private sealed record Registration(SessionState Session, McpServer Server, McpEndpoint Endpoint)
    {
        public readonly Dictionary<string, CancellationTokenSource> Running = [];

        public void Cancel()
        {
            foreach (var operation in Running.Values.ToArray()) operation.Cancel();
        }
    }

    private readonly Dictionary<string, Registration> grants = [];
    private Task<WebApplication>? application;

    private async Task<WebApplication> StartAsync()
    {
        var builder = WebApplication.CreateEmptyBuilder(new WebApplicationOptions
        {
            ApplicationName = typeof(McpGateway).Assembly.GetName().Name,
            ContentRootPath = host.DataDirectory
        });
        builder.Logging.ClearProviders();
        builder.Services.AddSingleton<IHostLifetime, EmbeddedLifetime>();
        builder.WebHost.UseSockets().UseKestrelCore().ConfigureKestrel(options =>
        {
            options.Listen(IPAddress.Loopback, 0);
            options.AddServerHeader = false;
            options.Limits.MaxRequestBodySize = 4 * 1024 * 1024;
            options.Limits.RequestHeadersTimeout = TimeSpan.FromSeconds(10);
        });
        var app = builder.Build();
        app.Run(ServeAsync);
        try
        {
            await app.StartAsync(host.Stopping);
            return app;
        }
        catch
        {
            await app.DisposeAsync();
            throw;
        }
    }

    public async Task<IReadOnlyList<McpEndpoint>> RegisterAsync(SessionState session,
        IReadOnlyList<McpServer> servers, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (servers.Count == 0) return [];
        if (application is null or { IsFaulted: true } or { IsCanceled: true }) application = StartAsync();
        var listener = await application.WaitAsync(cancel);
        if (!host.Sessions.TryGetValue(session.Id, out var live) || live != session)
            throw new ProtocolException("session_not_found", "The thread no longer exists.");
        var root = new Uri(listener.Urls.Single());
        Revoke(session.Id);
        var endpoints = new List<McpEndpoint>();
        foreach (var server in servers)
        {
            var token = Convert.ToHexStringLower(RandomNumberGenerator.GetBytes(32));
            var endpoint = new McpEndpoint(server.Name, new Uri(root, server.Path), token,
                server.Tools.Select(tool => tool.Name).ToArray());
            grants.Add(token, new(session, server, endpoint));
            endpoints.Add(endpoint);
        }
        return endpoints;
    }

    public void Revoke(string sessionId)
    {
        foreach (var grant in grants.Values.Where(g => g.Session.Id == sessionId).ToArray())
        {
            grants.Remove(grant.Endpoint.Bearer);
            grant.Cancel();
        }
    }

    public void Cancel(string sessionId)
    {
        foreach (var grant in grants.Values.Where(g => g.Session.Id == sessionId).ToArray()) grant.Cancel();
    }

    public void RefreshPolicy()
    {
        foreach (var grant in grants.Values.ToArray())
            if (Access(grant) != 200) grant.Cancel();
    }

    private int Access(Registration registration)
    {
        if (!grants.ContainsKey(registration.Endpoint.Bearer) ||
            host.Sessions.GetValueOrDefault(registration.Session.Id) != registration.Session) return 401;
        try { return registration.Server.Allowed(host, registration.Session) ? 200 : 403; }
        catch (ProtocolException) { return 403; }
    }

    private static JsonObject Error(JsonNode? id, int code, string message) => new()
    {
        ["jsonrpc"] = "2.0", ["id"] = id?.DeepClone(),
        ["error"] = new JsonObject { ["code"] = code, ["message"] = message }
    };

    private static JsonObject Success(JsonNode id, JsonNode result)
        => new() { ["jsonrpc"] = "2.0", ["id"] = id.DeepClone(), ["result"] = result };

    private async Task ServeAsync(HttpContext context)
    {
        var request = context.Request;
        var response = context.Response;
        var aborted = context.RequestAborted;
        response.Headers.CacheControl = "no-store";
        if (request.Host.Host != "127.0.0.1" || request.Host.Port != context.Connection.LocalPort ||
            request.Headers.Origin.Count > 0 && request.Headers.Origin.ToString() != $"http://{request.Host}")
        {
            response.StatusCode = 403;
            return;
        }
        var auth = request.Headers.Authorization.ToString();
        var path = request.Path.Value;
        Registration? grant = null;
        if (auth.StartsWith("Bearer ", StringComparison.OrdinalIgnoreCase) && auth.Length == 71)
            grant = await host.OnHostAsync(() => grants.GetValueOrDefault(auth[7..]));
        if (grant is null || grant.Server.Path != path)
        {
            response.StatusCode = 401;
            return;
        }
        var access = await host.OnHostAsync(() => Access(grant));
        if (access != 200)
        {
            response.StatusCode = access;
            return;
        }
        if (!HttpMethods.IsPost(request.Method))
        {
            response.Headers.Allow = "POST";
            response.StatusCode = 405;
            return;
        }
        if (!request.HasJsonContentType())
        {
            response.StatusCode = 415;
            return;
        }

        JsonObject? reply;
        try
        {
            var message = await JsonNode.ParseAsync(request.Body, cancellationToken: aborted);
            if (message is not JsonObject rpc)
                reply = Error(null, -32600, "Expected a JSON-RPC request.");
            else
            {
                var result = await host.OnHostAsync(async () =>
                {
                    var status = Access(grant);
                    var payload = status == 200 ? await HandleAsync(grant, rpc, aborted) : null;
                    return (status, payload);
                });
                if (result.status != 200)
                {
                    response.StatusCode = result.status;
                    return;
                }
                reply = result.payload;
            }
        }
        catch (JsonException) { reply = Error(null, -32700, "Invalid JSON."); }
        catch (BadHttpRequestException bad) { response.StatusCode = bad.StatusCode; return; }
        catch (OperationCanceledException) when (aborted.IsCancellationRequested) { return; }
        if (reply is null)
        {
            response.StatusCode = 202;
            return;
        }
        response.ContentType = "application/json";
        await response.WriteAsync(reply.ToJsonString(), aborted);
    }

    private async Task<JsonObject?> HandleAsync(Registration grant, JsonObject message, CancellationToken aborted)
    {
        var id = message["id"];
        if (Text(message["jsonrpc"]) != "2.0" || Text(message["method"]) is not string method ||
            id is not null && id.GetValueKind() is not (JsonValueKind.String or JsonValueKind.Number))
            return Error(null, -32600, "Invalid JSON-RPC envelope.");
        var parameters = message["params"] as JsonObject ?? new();
        if (id is null)
        {
            if (method == "notifications/cancelled" && parameters["requestId"] is JsonValue requestId)
                grant.Running.GetValueOrDefault(requestId.ToJsonString())?.Cancel();
            return null;
        }
        var server = grant.Server;
        switch (method)
        {
            case "initialize":
                var version = Text(parameters["protocolVersion"]);
                return Success(id, new JsonObject
                {
                    ["protocolVersion"] = version is "2025-03-26" or "2025-06-18" or "2025-11-25"
                        ? version : "2025-11-25",
                    ["capabilities"] = new JsonObject { ["tools"] = new JsonObject() },
                    ["serverInfo"] = new JsonObject
                    {
                        ["name"] = server.Name,
                        ["version"] = typeof(McpGateway).Assembly.GetName().Version?.ToString(3) ?? "1.0.0"
                    },
                    ["instructions"] = server.Instructions
                });
            case "ping":
                return Success(id, new JsonObject());
            case "tools/list":
                listingRequested?.Invoke(grant.Session, server.Name);
                return Success(id, new JsonObject { ["tools"] = List(server.Tools.Select(t => t.Definition())) });
            case "tools/call":
                var tool = server.Tools.FirstOrDefault(t => t.Name == Text(parameters["name"]));
                if (tool is null) return Error(id, -32602, "Unknown tool.");
                if (parameters["arguments"] is not (JsonObject or null)) return Error(id, -32602, "Invalid arguments.");
                var args = parameters["arguments"] as JsonObject ?? new();
                using (var call = CancellationTokenSource.CreateLinkedTokenSource(aborted, host.Stopping))
                {
                    var key = id.ToJsonString();
                    if (!grant.Running.TryAdd(key, call)) return Error(id, -32600, "Duplicate active request id.");
                    McpReply result;
                    try
                    {
                        tool.Validate(args);
                        result = await dispatch(grant.Session, tool.Name, args, call.Token);
                    }
                    catch (OperationCanceledException) { result = McpReply.TextResult("cancelled", true); }
                    catch (Exception e) when (e is ProtocolException or IOException or UnauthorizedAccessException)
                    {
                        result = McpReply.TextResult(e.Message, true);
                    }
                    catch (Exception e)
                    {
                        host.Notify("error", Wire.Tag("external", e.Message), grant.Session.Id);
                        return Error(id, -32603, "The host could not complete this tool call.");
                    }
                    finally { grant.Running.Remove(key); }
                    return Success(id, result.ToJson());
                }
            default: return Error(id, -32601, "Unknown method.");
        }
    }

    public async ValueTask DisposeAsync()
    {
        foreach (var registration in grants.Values.ToArray()) registration.Cancel();
        grants.Clear();
        if (application is null) return;
        WebApplication app;
        try { app = await application; }
        catch (Exception) when (application.IsFaulted || application.IsCanceled) { return; }
        await app.StopAsync(TimeSpan.FromSeconds(5));
        await app.DisposeAsync();
    }
}
