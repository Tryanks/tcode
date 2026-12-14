using System.IO.Pipes;
using System.Security.Cryptography;
using System.Text;

namespace Tcode.Host;

public sealed class LocalEndpoint : IAsyncDisposable
{
    private readonly HostRuntime host;
    private readonly CancellationTokenSource lifetime;
    private readonly Task listener;
    private readonly Lock gate = new();
    private readonly HashSet<Task> clients = [];
    private readonly TaskCompletionSource idle = new(TaskCreationOptions.RunContinuationsAsynchronously);
    private bool exiting;
    private int disposed;

    public LocalEndpoint(HostRuntime owner)
    {
        host = owner;
        lifetime = CancellationTokenSource.CreateLinkedTokenSource(owner.Stopping);
        listener = AcceptAsync(Server());
    }

    public Task Completion => listener;

    private static string Name(string directory)
    {
        var fullPath = Path.TrimEndingDirectorySeparator(Path.GetFullPath(directory));
        if (OperatingSystem.IsWindows()) fullPath = fullPath.ToUpperInvariant();
        var bytes = SHA256.HashData(Encoding.UTF8.GetBytes(fullPath));
        return $"tcode-v{Wire.Version}-{Convert.ToHexStringLower(bytes)[..32]}";
    }

    private NamedPipeServerStream Server() => new(Name(host.DataDirectory), PipeDirection.InOut,
        NamedPipeServerStream.MaxAllowedServerInstances, PipeTransmissionMode.Byte,
        PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);

    public static async Task<NamedPipeClientStream?> ConnectAsync(string directory, int milliseconds,
        CancellationToken cancel = default)
    {
        var client = new NamedPipeClientStream(".", Name(directory), PipeDirection.InOut,
            PipeOptions.Asynchronous | PipeOptions.CurrentUserOnly);
        try
        {
            await client.ConnectAsync(milliseconds, cancel).ConfigureAwait(false);
            // A pipe may have connected in the gap between the last view leaving
            // and a retiring host closing its listening handle. Confirm admission.
            using var ready = CancellationTokenSource.CreateLinkedTokenSource(cancel);
            ready.CancelAfter(TimeSpan.FromSeconds(15));
            var ping = """{"id":0,"payload":{"type":"query","content":{"type":"ping"}}}""";
            await client.WriteAsync(Encoding.UTF8.GetBytes(ping + "\n"), ready.Token).ConfigureAwait(false);
            await foreach (var packet in Frames.ReadAsync(client, ready.Token).ConfigureAwait(false))
            {
                if ((string?)packet["content"]?["result"]?["Ok"]?["type"] == "pong") return client;
                break;
            }
            client.Dispose();
            return null;
        }
        catch (IOException) when (!cancel.IsCancellationRequested) { client.Dispose(); return null; }
        catch (TimeoutException) { client.Dispose(); return null; }
        catch { client.Dispose(); throw; }
    }

    public static async Task<NamedPipeClientStream> ConnectOrStartAsync(string directory,
        Func<string, CancellationToken, Task<NamedPipeClientStream>> start, CancellationToken cancel)
    {
        // The host owns tcode.lock throughout its life. Serialize only the
        // gap between spawning a host and finishing its database upgrade.
        // A cancelled or crashed launcher releases the file automatically.
        while (true)
        {
            if (await ConnectAsync(directory, 120, cancel).ConfigureAwait(false) is { } active) return active;
            using var startup = ProfilePaths.TryStart(directory);
            if (startup == null) continue;
            cancel.ThrowIfCancellationRequested();
            return await ConnectAsync(directory, 80, cancel).ConfigureAwait(false)
                ?? await start(directory, cancel).ConfigureAwait(false);
        }
    }

    public static async Task DetachAsync(NamedPipeClientStream client)
    {
        if (!client.IsConnected) return;
        // Cancelled startup, an old host or an interrupted frame must not
        // prevent closing a window. Disposing the pipe still drops the peer.
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(3));
        try
        {
            await client.WriteAsync("{\"disconnect\":true}\n"u8.ToArray(), timeout.Token).ConfigureAwait(false);
            var drain = new byte[16 * 1024];
            while (await client.ReadAsync(drain, timeout.Token).ConfigureAwait(false) != 0) { }
        }
        catch (OperationCanceledException) when (timeout.IsCancellationRequested) { }
        catch (IOException) { }
        catch (InvalidOperationException) when (!client.IsConnected) { }
    }

    private async Task AcceptAsync(NamedPipeServerStream waiting)
    {
        try
        {
            while (true)
            {
                await waiting.WaitForConnectionAsync(lifetime.Token).ConfigureAwait(false);
                Task serving;
                NamedPipeServerStream accepted;
                lock (gate)
                {
                    if (idle.Task.IsCompleted || lifetime.IsCancellationRequested) return;
                    accepted = waiting;
                    waiting = Server();
                    serving = ServeLocalAsync(accepted);
                    clients.Add(serving);
                }
                _ = ReapAsync(serving, accepted);
            }
        }
        catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { }
        finally { waiting.Dispose(); }
    }

    private Task ServeLocalAsync(NamedPipeServerStream pipe)
    {
        var connection = new HostConnection(host, new HostPeer($"local:{Guid.NewGuid():N}"));
        return connection.RunAsync(pipe, pipe, lifetime.Token, localPipe: true);
    }

    private async Task ReapAsync(Task serving, NamedPipeServerStream accepted)
    {
        try { await serving.ConfigureAwait(false); }
        catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { }
        catch (IOException) { }
        catch (Exception error) { Console.Error.WriteLine($"Local client: {error.Message}"); }
        finally
        {
            lock (gate)
            {
                clients.Remove(serving);
                // The client observes EOF before it releases the parent pipe.
                // At that point this connection must no longer count as a sibling.
                if (exiting && clients.Count == 0) idle.TrySetResult();
                accepted.Dispose();
            }
        }
    }

    public Task WhenUnused()
    {
        lock (gate)
        {
            exiting = true;
            if (clients.Count == 0) idle.TrySetResult();
            return idle.Task;
        }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        await lifetime.CancelAsync();
        try { await listener.ConfigureAwait(false); }
        finally
        {
            await WhenUnused().ConfigureAwait(false);
            lifetime.Dispose();
        }
    }
}
