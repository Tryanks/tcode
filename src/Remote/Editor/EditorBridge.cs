using System.Diagnostics;
using System.IO.Pipes;
using System.Security.Cryptography;
using System.Text;

namespace Tcode.Remote;

public sealed class EditorBridge(string dataDirectory) : IAsyncDisposable
{
    private sealed record Grant(WeakReference<RemoteConnection> Link, long Opened, EditorPeer? Editor);
    private const PipeOptions Options = PipeOptions.CurrentUserOnly | PipeOptions.Asynchronous;
    private readonly Lock gate = new();
    private readonly Dictionary<string, Grant> machines = new(StringComparer.Ordinal);
    private readonly string root = Path.GetFullPath(dataDirectory);
    private readonly SemaphoreSlim editing = new(1, 1);
    private readonly CancellationTokenSource lifetime = new();
    private Task? listening;
    private bool disposed;

    public static string SettingsPath => EditorSettings.PathForUser();

    public static string RemotePath(string path, string? home)
    {
        if (path.Length < 3 || !char.IsAsciiLetter(path[0]) || path[1] != ':' || path[2] is not ('/' or '\\')) return path;
        var root = home?.Replace('\\', '/').TrimEnd('/');
        var target = path.Replace('\\', '/').TrimEnd('/');
        if (!string.IsNullOrEmpty(root) && target.StartsWith(root, StringComparison.OrdinalIgnoreCase))
        {
            var suffix = target[root.Length..];
            if (suffix.Length == 0) return "~";
            if (suffix.StartsWith('/') && !suffix.Split('/').Any(part => part == "..")) return "~" + suffix;
        }
        throw new ArgumentException("Windows remote editor paths must be inside the host user's home directory.", nameof(path));
    }

    private static string Cli()
    {
        var extensions = OperatingSystem.IsWindows() ? ".exe" : "";
        foreach (var name in new[] { "zed", "zeditor", "zed-cli", "zedit" })
            foreach (var directory in (Environment.GetEnvironmentVariable("PATH") ?? "").Split(Path.PathSeparator))
            {
                if (!Path.IsPathFullyQualified(directory)) continue;
                var path = Path.Combine(directory, name + extensions);
                if (File.Exists(path) && (OperatingSystem.IsWindows() ||
                    (File.GetUnixFileMode(path) & (UnixFileMode.UserExecute | UnixFileMode.GroupExecute | UnixFileMode.OtherExecute)) != 0))
                    return path;
            }
        throw new FileNotFoundException("Install Zed's command-line launcher to open this folder.");
    }

    private static void Open(string cli, string target)
    {
        var start = new ProcessStartInfo(cli) { UseShellExecute = false, CreateNoWindow = true };
        start.ArgumentList.Add(target);
        using var launched = Process.Start(start) ?? throw new IOException("Could not start Zed.");
    }

    public static Task OpenLocalAsync(string path, CancellationToken cancel = default)
    {
        cancel.ThrowIfCancellationRequested();
        if (!Path.IsPathFullyQualified(path) || !Directory.Exists(path) && !File.Exists(path))
            throw new FileNotFoundException("The path does not exist.", path);
        Open(Cli(), path);
        return Task.CompletedTask;
    }

    public async Task OpenAsync(RemoteConnection connection, string path, CancellationToken cancel = default)
    {
        var cli = Cli();
        var machine = connection.HostId;
        var url = EditorSettings.MachineUrl(machine, path);
        var executable = Environment.ProcessPath ?? throw new IOException("Cannot find Tcode's executable.");
        CancellationToken close;
        lock (gate)
        {
            ObjectDisposedException.ThrowIf(disposed, this);
            close = lifetime.Token;
        }
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancel, close);
        cancel = stop.Token;
        await editing.WaitAsync(cancel).ConfigureAwait(false);
        try
        {
            lock (gate)
            {
                ObjectDisposedException.ThrowIf(disposed, this);
                if (listening == null || listening.IsCompleted)
                {
                    var first = Server();
                    listening = Task.Run(() => ListenAsync(first, lifetime.Token));
                }
            }
            if (await EditorSettings.PrepareAsync(root, executable, SettingsPath, machine, cancel).ConfigureAwait(false))
                await Task.Delay(TimeSpan.FromSeconds(1), cancel).ConfigureAwait(false);
            lock (gate)
            {
                ObjectDisposedException.ThrowIf(disposed, this);
                var previous = machines.GetValueOrDefault(machine);
                EditorPeer? bound = previous?.Editor is { } editor && editor.Alive() ? editor : null;
                machines[machine] = new(new(connection), Stopwatch.GetTimestamp(), bound);
                try { Open(cli, url); }
                catch
                {
                    if (previous != null) machines[machine] = previous;
                    else machines.Remove(machine);
                    throw;
                }
            }
        }
        finally { editing.Release(); }
    }

    private static string PipeName(string data)
    {
        var root = Path.TrimEndingDirectorySeparator(Path.GetFullPath(data));
        if (OperatingSystem.IsWindows()) root = root.ToUpperInvariant();
        var hash = SHA256.HashData(Encoding.UTF8.GetBytes(root));
        return "tcode-editor-" + Convert.ToHexStringLower(hash.AsSpan(0, 16));
    }

    private NamedPipeServerStream Server()
        => new(PipeName(root), PipeDirection.InOut, NamedPipeServerStream.MaxAllowedServerInstances,
            PipeTransmissionMode.Byte, Options, 65536, 65536);

    private async Task ListenAsync(NamedPipeServerStream next, CancellationToken cancel)
    {
        var clients = new List<Task>();
        try
        {
            while (!cancel.IsCancellationRequested)
            {
                clients.RemoveAll(task => task.IsCompleted);
                await next.WaitForConnectionAsync(cancel);
                var current = next;
                next = Server();
                if (clients.Count >= 32) current.Dispose();
                else clients.Add(ServeAsync(current, cancel));
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
        finally
        {
            next.Dispose();
            await Task.WhenAll(clients);
        }
    }

    private RemoteConnection Admit(string id, EditorPeer editor)
    {
        lock (gate)
        {
            ObjectDisposedException.ThrowIf(disposed, this);
            if (!machines.TryGetValue(id, out var grant) || !grant.Link.TryGetTarget(out var link))
                throw new UnauthorizedAccessException("This machine is not connected in Tcode.");
            if (grant.Editor != null)
            {
                if (grant.Editor != editor || !editor.Alive()) throw new UnauthorizedAccessException("Open this machine in Zed from Tcode.");
            }
            else
            {
                if (Stopwatch.GetElapsedTime(grant.Opened) >= TimeSpan.FromSeconds(60))
                    throw new UnauthorizedAccessException("The editor grant has expired.");
                machines[id] = grant with { Editor = editor };
            }
            return link;
        }
    }

    private async Task ServeAsync(NamedPipeServerStream pipe, CancellationToken cancel)
    {
        using var peer = pipe;
        bool approved = false;
        try
        {
            using var timeout = RemoteProtocol.Timeout(cancel, 15);
            var id = await ReadAsync(pipe, timeout.Token);
            if (!RemoteProtocol.ValidId(id)) throw new UnauthorizedAccessException("Invalid machine identifier.");
            var editor = await EditorPeer.RequireZedAsync(pipe, timeout.Token);
            var connection = Admit(id, editor);
            await using var target = await connection.OpenSshAsync(timeout.Token);
            await pipe.WriteAsync("ok\n"u8.ToArray(), timeout.Token);
            approved = true;
            await PipeAsync(pipe, pipe, target, cancel);
        }
        catch (Exception error)
        {
            if (approved || cancel.IsCancellationRequested) return;
            Trace.TraceWarning("Editor grant refused: {0}", error.Message);
            try
            {
                using var timeout = RemoteProtocol.Timeout(cancel, 3);
                await pipe.WriteAsync("refused Open this machine in Zed from Tcode.\n"u8.ToArray(), timeout.Token);
            }
            catch (Exception io) when (io is IOException or OperationCanceledException or ObjectDisposedException) { }
        }
    }

    private static async Task<string> ReadAsync(Stream stream, CancellationToken cancel)
    {
        var bytes = new byte[256];
        for (int i = 0; i < bytes.Length; i++)
        {
            await stream.ReadExactlyAsync(bytes.AsMemory(i, 1), cancel).ConfigureAwait(false);
            if (bytes[i] == '\n') return Encoding.ASCII.GetString(bytes, 0, i);
        }
        throw new InvalidDataException("The editor request is too long.");
    }

    public static async Task ProxyAsync(string dataDirectory, string hostId, Stream input, Stream output,
        CancellationToken cancel = default)
    {
        if (!RemoteProtocol.ValidId(hostId)) throw new ArgumentException("Invalid machine identifier.", nameof(hostId));
        using var timeout = RemoteProtocol.Timeout(cancel, 15);
        await using var pipe = new NamedPipeClientStream(".", PipeName(dataDirectory), PipeDirection.InOut, Options);
        await pipe.ConnectAsync(3000, timeout.Token).ConfigureAwait(false);
        EditorPeer.RequireOurExecutable(pipe);
        await pipe.WriteAsync(Encoding.ASCII.GetBytes(hostId + "\n"), timeout.Token).ConfigureAwait(false);
        var reply = await ReadAsync(pipe, timeout.Token).ConfigureAwait(false);
        if (reply != "ok") throw new UnauthorizedAccessException(reply.StartsWith("refused ", StringComparison.Ordinal) ? reply[8..] : reply);
        await PipeAsync(input, output, pipe, cancel).ConfigureAwait(false);
    }

    private static async Task PipeAsync(Stream input, Stream output, Stream tunnel, CancellationToken cancel)
    {
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        async Task CopyAsync(Stream from, Stream to)
        {
            var buffer = new byte[32768];
            try
            {
                while (await from.ReadAsync(buffer, stop.Token).ConfigureAwait(false) is var count && count > 0)
                {
                    await to.WriteAsync(buffer.AsMemory(0, count), stop.Token).ConfigureAwait(false);
                    await to.FlushAsync(stop.Token).ConfigureAwait(false);
                }
            }
            catch (Exception error) when (stop.IsCancellationRequested &&
                error is IOException or OperationCanceledException or ObjectDisposedException) { }
        }
        var write = CopyAsync(input, tunnel);
        var read = CopyAsync(tunnel, output);
        var completed = await Task.WhenAny(write, read).ConfigureAwait(false);
        stop.Cancel();
        await completed.ConfigureAwait(false);
        if (input is PipeStream) await Task.WhenAll(write, read).ConfigureAwait(false);
    }

    public async ValueTask DisposeAsync()
    {
        lock (gate)
        {
            if (disposed) return;
            disposed = true;
            machines.Clear();
        }
        await lifetime.CancelAsync().ConfigureAwait(false);
        try
        {
            if (listening != null) await listening.ConfigureAwait(false);
        }
        finally
        {
            await editing.WaitAsync().ConfigureAwait(false);
            editing.Release();
            lifetime.Dispose();
        }
    }
}
