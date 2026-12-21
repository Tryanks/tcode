using System.Net;
using System.Net.Sockets;

namespace Tcode.Remote;

public sealed class RemotePreview(RemoteConnection connection) : IAsyncDisposable
{
    private sealed record Route(Uri Origin, int Port);
    private readonly Lock gate = new();
    private readonly Dictionary<(string Host, int Port), Route> routes = [];
    private readonly List<TcpListener> listeners = [];
    private readonly List<Task> workers = [];
    private readonly SemaphoreSlim slots = new(56);
    private readonly CancellationTokenSource lifetime = new();
    private bool closed;
    private string? proxy;
    public event Action<string, string>? Failed;

    public Task<string> ResolveAsync(string url, CancellationToken cancel = default)
    {
        cancel.ThrowIfCancellationRequested();
        if (url == "about:blank") return Task.FromResult(url);
        if (!Uri.TryCreate(url, UriKind.Absolute, out var target) || target.Scheme is not ("http" or "https")
            || target.Port < 1 || target.UserInfo.Length > 0) throw new ArgumentException("Invalid preview URL.", nameof(url));
        var host = target.IdnHost;
        if (host != "localhost" && (!IPAddress.TryParse(host, out var ip) || !IPAddress.IsLoopback(ip)))
            return Task.FromResult(url);
        lock (gate)
        {
            ObjectDisposedException.ThrowIf(closed, this);
            if (Actual(target) != null) return Task.FromResult(url);
            if (!routes.TryGetValue((host, target.Port), out var route))
            {
                if (routes.Count >= 64) throw new IOException("Too many active preview routes.");
                var servers = Bind(host);
                route = new(target, ((IPEndPoint)servers[0].LocalEndpoint).Port);
                routes.Add((host, target.Port), route);
                foreach (var server in servers) Start(server, target);
            }
            return Task.FromResult(new UriBuilder(target) { Port = route.Port }.Uri.AbsoluteUri);
        }
    }

    private Route? Actual(Uri address)
        => routes.Values.FirstOrDefault(r => r.Origin.IdnHost == address.IdnHost && r.Port == address.Port);

    public string Logical(string url)
    {
        if (!Uri.TryCreate(url, UriKind.Absolute, out var actual) || actual.Scheme is not ("http" or "https")) return url;
        lock (gate)
        {
            return Actual(actual) is { } route ?
                new UriBuilder(actual) { Port = route.Origin.Port }.Uri.AbsoluteUri : url;
        }
    }

    public Task<string> OpenProxyAsync(CancellationToken cancel = default)
    {
        cancel.ThrowIfCancellationRequested();
        lock (gate)
        {
            ObjectDisposedException.ThrowIf(closed, this);
            if (proxy == null)
            {
                var server = Listen(IPAddress.Loopback, 0);
                Start(server, null);
                proxy = "http://" + server.LocalEndpoint;
            }
            return Task.FromResult(proxy);
        }
    }

    private static TcpListener Listen(IPAddress address, int port)
    {
        var listener = new TcpListener(address, port);
        try { listener.Start(); }
        catch { listener.Dispose(); throw; }
        return listener;
    }

    private static TcpListener[] Bind(string host)
    {
        if (host != "localhost") return [Listen(IPAddress.Parse(host), 0)];
        for (int attempt = 0; ; attempt++)
        {
            var server = Listen(IPAddress.Loopback, 0);
            if (!Socket.OSSupportsIPv6) return [server];
            try { return [server, Listen(IPAddress.IPv6Loopback, ((IPEndPoint)server.LocalEndpoint).Port)]; }
            catch (SocketException error) when (error.SocketErrorCode == SocketError.AddressAlreadyInUse && attempt < 7)
            { server.Dispose(); }
            catch (SocketException error) when (error.SocketErrorCode is SocketError.AddressNotAvailable or SocketError.AddressFamilyNotSupported)
            { return [server]; }
            catch { server.Dispose(); throw; }
        }
    }

    private void Start(TcpListener server, Uri? target)
    {
        listeners.Add(server);
        workers.Add(Task.Run(() => ListenAsync(server, target, lifetime.Token)));
    }

    private async Task ListenAsync(TcpListener server, Uri? target, CancellationToken cancel)
    {
        var clients = new List<Task>();
        try
        {
            while (!cancel.IsCancellationRequested)
            {
                clients.RemoveAll(task => task.IsCompleted);
                var client = await server.AcceptTcpClientAsync(cancel);
                if (slots.Wait(0)) clients.Add(ServeAsync(client, target, cancel));
                else client.Dispose();
            }
        }
        catch (Exception error) when (cancel.IsCancellationRequested &&
            error is OperationCanceledException or SocketException or ObjectDisposedException) { }
        finally { await Task.WhenAll(clients); }
    }

    private async Task ServeAsync(TcpClient browser, Uri? target, CancellationToken cancel)
    {
        using var socket = browser;
        try
        {
            browser.NoDelay = true;
            using var output = browser.GetStream();
            using var input = new BufferedStream(output, 16384);
            PreviewRequest? request = null;
            if (target == null)
            {
                try
                {
                    using var timeout = RemoteProtocol.Timeout(cancel, 15);
                    request = await PreviewRequest.ReadAsync(input, timeout.Token);
                    target = request.Target;
                }
                catch (InvalidDataException)
                {
                    await output.WriteAsync("HTTP/1.1 400 Bad Request\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"u8.ToArray(), cancel);
                    return;
                }
            }
            Stream tunnel;
            try { tunnel = await connection.OpenTunnelAsync(target.IdnHost, checked((ushort)target.Port), cancel); }
            catch (Exception error) when (error is IOException or OperationCanceledException && !cancel.IsCancellationRequested)
            {
                if (request != null)
                    await output.WriteAsync("HTTP/1.1 502 Bad Gateway\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"u8.ToArray(), cancel);
                throw;
            }
            await using var transport = (RemoteDuplex)tunnel;
            if (request?.Connect == true)
                await output.WriteAsync("HTTP/1.1 200 Connection Established\r\n\r\n"u8.ToArray(), cancel);
            else if (request != null) await transport.WriteAsync(request.Header(), cancel);
            using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            async Task UploadAsync()
            {
                try
                {
                    if (request is { Upgrade: false, Connect: false }) await request.UploadAsync(input, transport, stop.Token);
                    else await input.CopyToAsync(transport, 16384, stop.Token);
                    await transport.FinishAsync(stop.Token);
                }
                catch { stop.Cancel(); throw; }
            }
            async Task DownloadAsync()
            {
                try
                {
                    await transport.CopyToAsync(output, 16384, stop.Token);
                    socket.Client.Shutdown(SocketShutdown.Send);
                    if (request is { Upgrade: false, Connect: false }) stop.Cancel();
                }
                catch { stop.Cancel(); throw; }
            }
            await Task.WhenAll(UploadAsync(), DownloadAsync());
        }
        catch (Exception error) when (error is IOException or SocketException or OperationCanceledException or InvalidDataException
            or ObjectDisposedException or ArgumentException)
        {
            if (!cancel.IsCancellationRequested && target != null && error is not OperationCanceledException)
                Failed?.Invoke(target.AbsoluteUri, error.Message);
        }
        finally { slots.Release(); }
    }

    public async ValueTask DisposeAsync()
    {
        lock (gate)
        {
            if (closed) return;
            closed = true;
            lifetime.Cancel();
            foreach (var listener in listeners) listener.Dispose();
            routes.Clear();
        }
        await Task.WhenAll(workers).ConfigureAwait(false);
        slots.Dispose();
        lifetime.Dispose();
    }
}
