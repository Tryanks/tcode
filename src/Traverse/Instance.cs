using System.Net;
using System.Text;
using Microsoft.AspNetCore.Connections;
using Microsoft.AspNetCore.Connections.Features;
using Microsoft.AspNetCore.Server.Kestrel.Core;

namespace Tcode.Traverse;

internal sealed class Instance : IAsyncDisposable
{
    private readonly Config config;
    private readonly DateTimeOffset updated;
    private readonly WebApplication app;
    private readonly PacketService packets;
    private readonly RelayWorker worker;
    private readonly RelayProxy relay;
    private readonly RegionGate gate;
    private readonly Certificates? certificates;
    private readonly HttpClient metrics = new(new SocketsHttpHandler { UseProxy = false, AllowAutoRedirect = false })
        { Timeout = TimeSpan.FromSeconds(5) };
    private readonly object privateListener = new();
    private Task? sweeping;
    private ListenOptions? http, https, monitoring;
    private CancellationTokenRegistration exited;
    private byte[]? manifest;
    private int disposed;

    internal IPEndPoint Http => http!.IPEndPoint!;
    internal IPEndPoint? Https => https?.IPEndPoint;
    internal IPEndPoint? Metrics => monitoring?.IPEndPoint;
    internal IPEndPoint? Discovery => worker.Discovery;
    internal Uri Address => config.PublicBase(Http, Https?.Port ?? 443);
    internal bool Failed => worker.Failed;

    private Instance(Config configuration, DateTimeOffset timestamp)
    {
        config = configuration;
        updated = timestamp;
        if (OperatingSystem.IsWindows()) Directory.CreateDirectory(config.DataDir);
        else Directory.CreateDirectory(config.DataDir, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);

        var builder = WebApplication.CreateSlimBuilder();
        builder.Configuration.Sources.Clear();
        builder.Logging.AddFilter("Microsoft.AspNetCore", LogLevel.Warning);
        builder.WebHost.ConfigureKestrel(Listen);
        app = builder.Build();
        worker = new RelayWorker(config, app.Logger);
        gate = new RegionGate(config.Lock);
        certificates = config.Tls.Enabled ? new Certificates(config, app.Logger) : null;
        packets = new PacketService(config);
        relay = new RelayProxy(worker, certificates, app.Lifetime.ApplicationStopping);
        app.Run(DispatchAsync);
    }

    private void Listen(KestrelServerOptions options)
    {
        options.AddServerHeader = false;
        options.Limits.RequestHeadersTimeout = TimeSpan.FromSeconds(30);
        options.Listen(config.HttpBind, listener =>
        {
            listener.Protocols = HttpProtocols.Http1;
            http = listener;
        });
        if (config.Tls.Enabled)
            options.Listen(config.Tls.Bind, listener =>
            {
                listener.Protocols = HttpProtocols.Http1;
                Certificates.Attach(listener, config.Tls.Mode == "letsencrypt", () => certificates!, () => worker);
                https = listener;
            });
        if (config.Metrics != null)
            options.Listen(config.Metrics, listener =>
            {
                listener.Protocols = HttpProtocols.Http1;
                listener.Use(next => connection =>
                {
                    connection.Items[privateListener] = true;
                    return next(connection);
                });
                monitoring = listener;
            });
    }

    internal static async Task<Instance> StartAsync(Config config, DateTimeOffset updated, CancellationToken cancel = default)
    {
        var instance = new Instance(config, updated);
        try
        {
            await instance.StartAsync(cancel);
            return instance;
        }
        catch
        {
            await instance.DisposeAsync();
            throw;
        }
    }

    private async Task StartAsync(CancellationToken cancel)
    {
        await app.StartAsync(cancel);
        await worker.StartAsync(Address, cancel);
        exited = worker.Stopped.Register(app.Lifetime.StopApplication);
        sweeping = packets.EvictAsync(app.Logger, app.Lifetime.ApplicationStopping);
        var published = config.Manifest(Address, updated, (ushort)(worker.Discovery?.Port ?? 0));
        Volatile.Write(ref manifest, Encoding.UTF8.GetBytes(published.ToJsonString()));
        app.Logger.LogInformation("Serving Traverse at {Address}, QUIC discovery {Endpoint}", Address, worker.Discovery);
    }

    internal Task WaitAsync(CancellationToken cancel = default) => app.WaitForShutdownAsync(cancel);

    private async Task MetricsAsync(HttpContext context)
    {
        if (context.Request.Method != "GET" || context.Request.Path.Value is not ("/" or "/metrics"))
        {
            context.Response.StatusCode = 404;
            return;
        }
        if (worker.Metrics == null)
        {
            context.Response.StatusCode = 503;
            return;
        }
        var text = await metrics.GetStringAsync($"http://{worker.Metrics}/metrics", context.RequestAborted);
        var result = new StringBuilder(text.Length + 600);
        foreach (var line in text.AsSpan().EnumerateLines())
        {
            if (line.IsEmpty || line.SequenceEqual("# EOF")) continue;
            int split = line.IndexOf(' ');
            if (config.Quic && line.StartsWith("relayserver_qad_") && split > 0 && !line[..split].Contains('{'))
                result.Append(line[..split]).Append("{component=\"qad\"}").Append(line[split..]).Append('\n');
            else result.Append(line).Append('\n');
        }
        result.Append("# TYPE traverse_relay_accepts counter\ntraverse_relay_accepts_total ")
            .Append(relay.Accepted).Append('\n').Append(packets.Metrics()).Append("# EOF\n");
        context.Response.ContentType = "application/openmetrics-text; version=1.0.0; charset=utf-8";
        await context.Response.WriteAsync(result.ToString(), context.RequestAborted);
    }

    private async Task DispatchAsync(HttpContext context)
    {
        var response = context.Response;
        var request = context.Request;
        if (Volatile.Read(ref manifest) is not { } bytes)
        {
            response.StatusCode = 503;
            return;
        }
        if (context.Features.Get<IConnectionItemsFeature>()?.Items.ContainsKey(privateListener) == true)
        {
            await MetricsAsync(context);
            return;
        }
        var path = request.Path.Value ?? "";
        var cancel = context.RequestAborted;
        if (path == "/relay")
        {
            if (request.Method != "GET" || config.Tls.Enabled && !request.IsHttps) { response.StatusCode = 404; return; }
            await gate.AdmitAsync(context, relay.HandleAsync);
            return;
        }
        if (path.StartsWith("/pkarr/", StringComparison.Ordinal) && path.Length > 7 && !path[7..].Contains('/'))
        {
            await packets.HandleAsync(context, path[7..]);
            return;
        }
        if (path.Length > 1 && path.IndexOf('/', 1) == -1 &&
            path is not ("/relays.json" or "/healthz" or "/ping" or "/generate_204" or "/robots.txt" or "/metrics"))
        {
            await packets.HandleAsync(context, path[1..]);
            return;
        }
        if (request.Method is not ("GET" or "HEAD")) { response.StatusCode = 405; return; }
        switch (path)
        {
            case "/relays.json":
                response.ContentType = "application/json";
                response.Headers.CacheControl = "public, max-age=300";
                response.Headers.AccessControlAllowOrigin = "*";
                response.ContentLength = bytes.Length;
                if (request.Method != "HEAD") await response.Body.WriteAsync(bytes, cancel);
                break;
            case "/ping":
                response.Headers.AccessControlAllowOrigin = "*";
                break;
            case "/generate_204":
                response.StatusCode = 204;
                var challenge = request.Headers["X-Iroh-Challenge"].FirstOrDefault();
                if (challenge is { Length: > 0 and < 64 } && challenge.All(c => char.IsAsciiLetterOrDigit(c) || c is '.' or '-' or '_'))
                    response.Headers["X-Iroh-Response"] = "response " + challenge;
                break;
            case "/":
            case "/robots.txt":
            case "/healthz":
                var text = path switch
                {
                    "/robots.txt" => "User-agent: *\nDisallow: /\n",
                    "/healthz" => "ok",
                    _ => "Traverse: an iroh relay and pkarr store for Tcode. See /relays.json.\n"
                };
                response.ContentType = "text/plain; charset=utf-8";
                if (request.Method != "HEAD") await response.WriteAsync(text, cancel);
                break;
            default:
                response.StatusCode = 404;
                break;
        }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        app.Lifetime.StopApplication();
        await exited.DisposeAsync();
        try
        {
            await app.StopAsync(TimeSpan.FromSeconds(10));
            if (sweeping != null) await sweeping;
        }
        finally
        {
            await worker.DisposeAsync();
            await app.DisposeAsync();
            relay.Dispose();
            metrics.Dispose();
            packets.Dispose();
            certificates?.Dispose();
        }
    }
}
