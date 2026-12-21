using System.Net;
using System.Net.WebSockets;
using System.Security.Authentication;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Text.Json;
using System.Text.Json.Nodes;
using Microsoft.AspNetCore.Builder;
using Microsoft.AspNetCore.Hosting;
using Microsoft.AspNetCore.Http;
using Microsoft.Extensions.DependencyInjection;
using Microsoft.Extensions.Hosting;
using Microsoft.Extensions.Logging;

namespace Tcode.Host.Web;

internal sealed class BrowserServer(HostRuntime host, BrowserAccounts accounts, BrowserOptions options) : IAsyncDisposable
{
    private sealed class Lifetime : IHostLifetime
    {
        public Task WaitForStartAsync(CancellationToken cancel) => Task.CompletedTask;
        public Task StopAsync(CancellationToken cancel) => Task.CompletedTask;
    }

    private WebApplication? app;
    private X509Certificate2? certificate;
    private readonly CancellationTokenSource stopping = new();
    private BrowserAssets assets = null!;
    private string cookie = "";
    internal BrowserOptions Options => options;
    internal Uri? Address { get; private set; }
    internal string? Fingerprint => certificate?.GetCertHashString(HashAlgorithmName.SHA256);

    internal async Task StartAsync(CancellationToken cancel)
    {
        if (!options.Loopback && !accounts.Configured)
            throw new InvalidOperationException("Set a browser password before listening outside loopback.");
        assets = new BrowserAssets(options.Bundle);
        certificate = options.LoadCertificate(host.DataDirectory);
        var builder = WebApplication.CreateEmptyBuilder(new WebApplicationOptions
        {
            ApplicationName = typeof(BrowserServer).Assembly.GetName().Name, ContentRootPath = host.DataDirectory
        });
        builder.Logging.ClearProviders();
        builder.Services.AddSingleton<IHostLifetime, Lifetime>();
        builder.WebHost.UseSockets().UseKestrelCore().UseKestrelHttpsConfiguration().ConfigureKestrel(server =>
        {
            server.AddServerHeader = false;
            server.Limits.MaxRequestBodySize = 16384;
            server.Limits.MaxConcurrentConnections = 256;
            server.Limits.MaxConcurrentUpgradedConnections = 128;
            server.Limits.RequestHeadersTimeout = TimeSpan.FromSeconds(10);
            server.Listen(options.Listen, listener => listener.UseHttps(https =>
            {
                https.ServerCertificate = certificate;
                https.SslProtocols = SslProtocols.Tls12 | SslProtocols.Tls13;
            }));
        });
        app = builder.Build();
        app.UseWebSockets(new WebSocketOptions
        {
            KeepAliveInterval = TimeSpan.FromSeconds(15), KeepAliveTimeout = TimeSpan.FromSeconds(20)
        });
        app.Run(DispatchAsync);
        await app.StartAsync(cancel);
        var origin = new UriBuilder(app.Urls.Single());
        if (options.PublicName != null) origin.Host = options.PublicName;
        Address = origin.Uri;
        cookie = "__Host-tcode-" + Address.Port;
    }

    private static async Task JsonAsync(HttpContext context, int code, JsonObject result)
    {
        context.Response.StatusCode = code;
        context.Response.ContentType = "application/json";
        await context.Response.WriteAsync(result.ToJsonString(), context.RequestAborted);
    }

    private bool Matches(HttpContext context)
    {
        var request = context.Request;
        if (!request.IsHttps || !request.Host.HasValue) return false;
        var hostname = request.Host.Host.Trim('[', ']');
        if (options.PublicName != null && !hostname.Equals(options.PublicName, StringComparison.OrdinalIgnoreCase)) return false;
        if (!certificate!.MatchesHostname(hostname, allowCommonName: false)) return false;
        if (options.Loopback && (context.Connection.RemoteIpAddress is not { } ip || !IPAddress.IsLoopback(ip))) return false;
        if (request.Headers["Sec-Fetch-Site"] is { Count: > 0 } from && from != "same-origin" && from != "none") return false;
        var origin = request.Headers.Origin;
        if (origin.Count == 0 && !context.WebSockets.IsWebSocketRequest && !HttpMethods.IsPost(request.Method)) return true;
        return origin.Count == 1 && string.Equals(origin[0], "https://" + request.Host.Value, StringComparison.OrdinalIgnoreCase);
    }

    private async Task DispatchAsync(HttpContext context)
    {
        var request = context.Request;
        var response = context.Response;
        response.Headers.CacheControl = "no-store";
        response.Headers.XContentTypeOptions = "nosniff";
        response.Headers.XFrameOptions = "DENY";
        response.Headers["Referrer-Policy"] = "no-referrer";
        response.Headers["Cross-Origin-Resource-Policy"] = "same-origin";
        if (Address == null || !Matches(context) || request.Query.ContainsKey("token") || request.Query.ContainsKey("t"))
        {
            response.StatusCode = StatusCodes.Status403Forbidden;
            return;
        }
        try
        {
            var path = request.Path.Value ?? "/";
            string? token = request.Cookies[cookie];
            var device = accounts.Authenticate(token);
            if (path == "/ws")
            {
                await ConnectAsync(context, device);
                return;
            }
            if (path == "/auth/state" && HttpMethods.IsGet(request.Method))
            {
                if (device?.SpaceId is { } space && !await host.OnHostAsync(() => host.Remote?.GetSpacePeer(space) != null))
                    device = null;
                await JsonAsync(context, 200, State(device));
                return;
            }
            if (path == "/original" && HttpMethods.IsGet(request.Method))
            {
                await OriginalAsync(context, device);
                return;
            }
            if (HttpMethods.IsPost(request.Method))
            {
                if (!request.HasJsonContentType()) { response.StatusCode = 415; return; }
                if (path == "/auth/logout")
                {
                    if (device != null) accounts.Revoke(device.Id);
                    response.Cookies.Delete(cookie, Cookie());
                    response.StatusCode = 204;
                    return;
                }
                if (path is "/auth/login" or "/auth/setup")
                {
                    await SignInAsync(context, path == "/auth/setup", token);
                    return;
                }
                response.StatusCode = 404;
                return;
            }
            if (!HttpMethods.IsGet(request.Method) && !HttpMethods.IsHead(request.Method)) { response.StatusCode = 405; return; }
            await assets.ServeAsync(context, path);
        }
        catch (Exception error) when (error is OperationCanceledException or WebSocketException)
        {
            if (response.HasStarted) context.Abort();
            else response.StatusCode = 408;
        }
        catch (Exception error) when (error is JsonException or InvalidDataException or ProtocolException or BadHttpRequestException)
        {
            if (response.HasStarted) { context.Abort(); return; }
            await JsonAsync(context, error is ProtocolException { Code: "already_configured" } ? 409 : 400,
                new JsonObject { ["error"] = error is ProtocolException e ? e.Code : "bad_request" });
        }
    }

    private JsonObject State(BrowserAccounts.Device? device)
    {
        var body = new JsonObject { ["mode"] = "password", ["configured"] = accounts.Configured };
        if (device != null)
        {
            body["host_id"] = accounts.HostId;
            body["host_name"] = accounts.Name;
            body["device_id"] = device.Id;
            body["device_name"] = device.Name;
            body["view_only"] = device.ViewOnly;
            body["space_id"] = device.SpaceId;
            body["protocol_version"] = Wire.Version;
        }
        return body;
    }

    private static CookieOptions Cookie() => new()
    {
        Secure = true, HttpOnly = true, SameSite = SameSiteMode.Strict, IsEssential = true, Path = "/"
    };

    private static string Label(JsonNode? input, string fallback)
    {
        if (input is not JsonValue value || !value.TryGetValue<string>(out var text) || string.IsNullOrWhiteSpace(text)
            || text.Length > 96 || text.Any(char.IsControl)) return fallback;
        return text.Trim();
    }

    private async Task SignInAsync(HttpContext context, bool setup, string? previous)
    {
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(context.RequestAborted, stopping.Token);
        deadline.CancelAfter(TimeSpan.FromSeconds(15));
        if (setup && !options.Loopback) { context.Response.StatusCode = 403; return; }
        var input = await JsonNode.ParseAsync(context.Request.Body, documentOptions: new JsonDocumentOptions { MaxDepth = 6 },
            cancellationToken: deadline.Token);
        if (input is not JsonObject data || data["password"] is not JsonValue secret || !secret.TryGetValue<string>(out var password))
            throw new InvalidDataException();
        var grant = await accounts.LoginAsync(setup, password, Label(data["device_name"], "Browser"), Label(data["platform"], "Web"),
            previous, deadline.Token);
        if (grant == null)
        {
            await JsonAsync(context, 403, new() { ["error"] = "invalid_password" });
            return;
        }
        var cookieOptions = Cookie();
        cookieOptions.Expires = DateTimeOffset.FromUnixTimeSeconds(grant.Device.Expiry);
        context.Response.Cookies.Append(cookie, grant.Secret, cookieOptions);
        var body = State(grant.Device);
        if (!setup && data["device_id"] is JsonValue && data["cookie"] is null) body["token"] = grant.Secret;
        await JsonAsync(context, 200, body);
    }

    private Task<HostPeer?> AttachAsync(BrowserAccounts.Device device, CancellationTokenSource exit)
        => host.OnHostAsync(() =>
        {
            var id = "web:" + Guid.NewGuid().ToString("N");
            var peer = device.SpaceId is { } space
                ? host.Remote?.GetSpacePeer(space) is { } scope
                    ? scope with { Id = id, DeviceId = device.Id, Name = device.Name } : null
                : new HostPeer(id, device.Id, ViewOnly: device.ViewOnly, Name: device.Name);
            return peer != null && accounts.Attach(device, peer, exit) ? peer : null;
        });

    internal static string? BrowserPath(IPAddress? peer, string host)
    {
        if (peer == null) return null;
        if (IPAddress.IsLoopback(peer) && host.Equals("localhost", StringComparison.OrdinalIgnoreCase)) return "local";
        if (!Remote.NetworkPath.IsLocal(peer) || !IPAddress.TryParse(host.Trim('[', ']'), out var address) ||
            !Remote.NetworkPath.IsLocal(address)) return "direct";
        return IPAddress.IsLoopback(peer) && IPAddress.IsLoopback(address) ? "local" : "lan";
    }

    private async Task ConnectAsync(HttpContext context, BrowserAccounts.Device? device)
    {
        if (!context.WebSockets.IsWebSocketRequest) { context.Response.StatusCode = 400; return; }
        using var socket = await context.WebSockets.AcceptWebSocketAsync();
        using var stream = new BrowserTransport(socket);
        using var exit = CancellationTokenSource.CreateLinkedTokenSource(context.RequestAborted, stopping.Token, host.Stopping);
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(exit.Token);
        timeout.CancelAfter(TimeSpan.FromSeconds(5));
        var hello = await stream.HelloAsync(timeout.Token);
        if (device == null && hello["token"] is JsonValue token && token.TryGetValue<string>(out var secret))
            device = accounts.Authenticate(secret);
        var compatible = Tcode.Remote.ProtocolVersion.Accept(hello, out var responseVersion);
        string? reason = (string?)hello["type"] != "hello" || !compatible ? "protocol" :
            device == null || (string?)hello["device_id"] is { } id && id != device.Id ? "token" : null;
        var peer = reason == null ? await AttachAsync(device!, exit) : null;
        if (peer == null)
        {
            await stream.SendAsync(new() { ["type"] = "hello_error", ["reason"] = reason ?? "token" }, timeout.Token);
            await socket.CloseOutputAsync(WebSocketCloseStatus.PolicyViolation, "Sign in", timeout.Token);
            return;
        }
        try
        {
            var response = State(device);
            response["type"] = "hello_ok";
            response["protocol_version"] = responseVersion;
            response["path"] = BrowserPath(context.Connection.RemoteIpAddress, context.Request.Host.Host);
            await stream.SendAsync(response, timeout.Token);
            await host.ServeAsync(peer, stream, stream, exit.Token);
            if (socket.State == WebSocketState.CloseReceived)
                await socket.CloseOutputAsync(WebSocketCloseStatus.NormalClosure, null, exit.Token);
        }
        finally { accounts.Detach(device!, exit); }
    }

    private async Task OriginalAsync(HttpContext context, BrowserAccounts.Device? device)
    {
        if (device == null && context.Request.Headers.Authorization.ToString() is { } header &&
            header.StartsWith("Bearer ", StringComparison.OrdinalIgnoreCase)) device = accounts.Authenticate(header[7..]);
        if (device == null) { context.Response.StatusCode = 401; return; }
        var target = JsonNode.Parse(context.Request.Query["target"].ToString()) as JsonObject ?? throw new InvalidDataException();
        using var exit = CancellationTokenSource.CreateLinkedTokenSource(context.RequestAborted, stopping.Token, host.Stopping);
        var peer = await AttachAsync(device, exit);
        if (peer == null) { context.Response.StatusCode = 401; return; }
        try
        {
            await using var original = await host.OpenOriginalAsync(peer, target, exit.Token);
            context.Response.ContentType = "application/octet-stream";
            context.Response.Headers.ContentDisposition = "attachment";
            context.Response.ContentLength = original.Length;
            if (original.Width is int w && original.Height is int h) context.Response.Headers["X-Image-Dimensions"] = $"{w}x{h}";
            await original.Input.CopyToAsync(context.Response.Body, exit.Token);
        }
        finally { accounts.Detach(device, exit); }
    }

    public async ValueTask DisposeAsync()
    {
        await stopping.CancelAsync();
        try
        {
            if (app != null)
            {
                try { await app.StopAsync(TimeSpan.FromSeconds(10)); }
                finally { await app.DisposeAsync(); }
            }
        }
        finally { certificate?.Dispose(); stopping.Dispose(); }
    }
}
