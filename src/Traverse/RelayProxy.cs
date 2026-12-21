using System.Net;
using System.Net.Security;
using Microsoft.AspNetCore.Http.Features;

namespace Tcode.Traverse;

internal sealed class RelayProxy : IDisposable
{
    private readonly RelayWorker worker;
    private readonly HttpMessageInvoker client;
    private readonly CancellationToken shutdown;
    private readonly bool secured;
    private long accepted;
    internal long Accepted => Interlocked.Read(ref accepted);

    internal RelayProxy(RelayWorker worker, Certificates? certificates, CancellationToken shutdown)
    {
        this.worker = worker;
        this.shutdown = shutdown;
        secured = certificates != null;
        var handler = new SocketsHttpHandler
        {
            UseCookies = false, AllowAutoRedirect = false, UseProxy = false,
            ConnectTimeout = TimeSpan.FromSeconds(5), ActivityHeadersPropagator = null
        };
        if (certificates != null) handler.SslOptions = new SslClientAuthenticationOptions
        {
            RemoteCertificateValidationCallback = (_, cert, _, _) => certificates.Matches(cert)
        };
        client = new HttpMessageInvoker(handler);
    }

    internal async Task HandleAsync(HttpContext context)
    {
        if (worker.Relay is not { } service || worker.Stopped.IsCancellationRequested)
        {
            context.Response.StatusCode = StatusCodes.Status503ServiceUnavailable;
            return;
        }
        if (context.Features.Get<IHttpUpgradeFeature>() is not { IsUpgradableRequest: true } upgrade ||
            !string.Equals(context.Request.Headers.Upgrade, "websocket", StringComparison.OrdinalIgnoreCase))
        {
            context.Response.StatusCode = StatusCodes.Status400BadRequest;
            return;
        }
        var address = new UriBuilder(secured ? "https" : "http", service.Address.ToString(), service.Port, "relay").Uri;
        using var message = new HttpRequestMessage(HttpMethod.Get, address);
        message.Headers.Connection.Add("Upgrade");
        message.Headers.Upgrade.ParseAdd("websocket");
        foreach (var header in new[] { "Sec-WebSocket-Key", "Sec-WebSocket-Version", "Sec-WebSocket-Protocol", "X-Iroh-Relay-Client-Auth-V1" })
            if (context.Request.Headers.TryGetValue(header, out var values))
                message.Headers.TryAddWithoutValidation(header, values.ToArray());
        using var until = CancellationTokenSource.CreateLinkedTokenSource(shutdown, context.RequestAborted, worker.Stopped);
        try
        {
            until.CancelAfter(TimeSpan.FromSeconds(30));
            using var reply = await client.SendAsync(message, until.Token);
            if (reply.StatusCode != HttpStatusCode.SwitchingProtocols)
            {
                context.Response.StatusCode = (int)reply.StatusCode;
                return;
            }
            until.CancelAfter(Timeout.InfiniteTimeSpan);
            context.Response.Headers.Upgrade = "websocket";
            foreach (var header in new[] { "Sec-WebSocket-Accept", "Sec-WebSocket-Protocol" })
                if (reply.Headers.TryGetValues(header, out var values)) context.Response.Headers[header] = values.ToArray();
            if (secured) context.Response.Headers.StrictTransportSecurity = "max-age=63072000; includeSubDomains";
            await using var tunnel = await reply.Content.ReadAsStreamAsync(until.Token);
            await using var socket = await upgrade.UpgradeAsync();
            Interlocked.Increment(ref accepted);
            await CopyAsync(socket, socket, tunnel, until.Token);
        }
        catch (Exception error) when (error is IOException or HttpRequestException or OperationCanceledException)
        {
            if (!context.Response.HasStarted) context.Response.StatusCode = StatusCodes.Status502BadGateway;
        }
    }

    internal static async Task CopyAsync(Stream input, Stream output, Stream tunnel, CancellationToken cancel)
    {
        using var close = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        var incoming = tunnel.CopyToAsync(output, 32768, close.Token);
        var outgoing = input.CopyToAsync(tunnel, 32768, close.Token);
        await Task.WhenAny(incoming, outgoing);
        await close.CancelAsync();
        try { await Task.WhenAll(incoming, outgoing); }
        catch (OperationCanceledException) when (close.IsCancellationRequested) { }
    }

    public void Dispose() => client.Dispose();
}
