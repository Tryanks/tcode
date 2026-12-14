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

    private async Task AcceptAsync(NamedPipeServerStream waiting)
    {
        try
        {
            while (true)
            {
                await waiting.WaitForConnectionAsync(lifetime.Token).ConfigureAwait(false);
                Task serving;
                lock (gate)
                {
                    if (idle.Task.IsCompleted || lifetime.IsCancellationRequested) return;
                    var accepted = waiting;
                    waiting = Server();
                    serving = ServeLocalAsync(accepted);
                    clients.Add(serving);
                }
                _ = ReapAsync(serving);
            }
        }
        catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { }
        finally { waiting.Dispose(); }
    }

    private async Task ServeLocalAsync(NamedPipeServerStream pipe)
    {
        using (pipe)
        {
            var peer = new HostPeer($"local:{Guid.NewGuid():N}");
            await host.ServeAsync(peer, pipe, pipe, lifetime.Token).ConfigureAwait(false);
        }
    }

    private async Task ReapAsync(Task serving)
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
                if (exiting && clients.Count == 0) idle.TrySetResult();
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
