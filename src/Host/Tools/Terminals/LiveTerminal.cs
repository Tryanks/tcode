using System.Text;
using System.Threading.Channels;
using MiniPty;
using Emulator = Terminal.Emulation.Terminal;

namespace Tcode.Host;

internal sealed class LiveTerminal : IAsyncDisposable
{
    private sealed record Write(byte[] Bytes, CancellationToken Cancel, TaskCompletionSource? Completion);
    internal sealed record Update(TerminalFrame Frame, bool Bell, string? Clipboard, string? Error);

    private readonly PtySession process;
    private readonly string shell;
    private readonly Lock gate = new();
    private readonly Emulator screen = new(80, 24, 1000);
    private readonly TerminalInputModes extensions = new();
    private readonly Action<LiveTerminal, Update> deliver;
    private readonly Channel<Write> writes = Channel.CreateBounded<Write>(new BoundedChannelOptions(512)
    {
        SingleReader = true
    });
    private readonly Channel<bool> updates = Channel.CreateBounded<bool>(new BoundedChannelOptions(1)
    {
        SingleReader = true, FullMode = BoundedChannelFullMode.DropWrite
    });
    private readonly Task reader, writer, publisher;
    private string? clipboard, failure;
    private string directory;
    private bool bell;
    private volatile bool exited;
    private int? exitCode;
    private long activity;
    private int disposed;

    public LiveTerminal(string cwd, Action<LiveTerminal, Update> deliver)
    {
        this.deliver = deliver;
        directory = cwd;
        var windows = OperatingSystem.IsWindows();
        var program = Environment.GetEnvironmentVariable(windows ? "COMSPEC" : "SHELL");
        if (string.IsNullOrWhiteSpace(program))
            program = windows ? "powershell.exe" : OperatingSystem.IsMacOS() ? "/bin/zsh" : "/bin/sh";
        shell = Path.GetFileNameWithoutExtension(program);
        process = Pty.Start(new PtyStartInfo
        {
            FileName = program,
            Arguments = windows ? [] : ["-l"],
            WorkingDirectory = directory,
            Size = new PtySize(80, 24),
            KillProcessTree = true,
            TerminalName = "xterm-256color",
            Environment = new Dictionary<string, string?>
            {
                ["TERM"] = "xterm-256color",
                ["TERM_PROGRAM"] = "tcode",
                ["COLORTERM"] = "truecolor"
            }
        });
        screen.Response += (_, bytes) => Respond(bytes.ToArray());
        screen.ClipboardWriteRequested += (_, text) => clipboard = text;
        screen.Bell += () => bell = true;
        reader = Task.Run(ReadOutputAsync);
        writer = Task.Run(WriteInputAsync);
        publisher = Task.Run(PublishAsync);
    }

    public void Refresh() => updates.Writer.TryWrite(true);
    public bool Exited => exited;
    public long Activity => Interlocked.Read(ref activity);
    public string Directory => Volatile.Read(ref directory);

    public bool IdleShell()
    {
        if (exited || Volatile.Read(ref disposed) != 0) return false;
        try
        {
            if (OperatingSystem.IsLinux() && ForegroundPid(process.ProcessId) != process.ProcessId) return false;
            return process.ActiveProcessName is string name && Path.GetFileNameWithoutExtension(name).TrimStart('-') == shell;
        }
        catch (Exception error) when (error is IOException or ObjectDisposedException or UnauthorizedAccessException)
        {
            return false;
        }
    }

    private static int ForegroundPid(int shellPid)
    {
        var stat = File.ReadAllText($"/proc/{shellPid}/stat");
        var fields = stat[(stat.LastIndexOf(')') + 2)..].Split(' ');
        return fields.Length > 5 && int.TryParse(fields[5], out var foreground) && foreground > 0
            ? foreground : shellPid;
    }

    private string UpdateProcess()
    {
        if (exited || Volatile.Read(ref disposed) != 0) return shell;
        try
        {
            if (OperatingSystem.IsLinux())
            {
                var pid = ForegroundPid(process.ProcessId);
                var path = new DirectoryInfo($"/proc/{pid}/cwd").LinkTarget;
                if (path is not null) Volatile.Write(ref directory, path);
            }
            return process.ActiveProcessName is { Length: > 0 } name ? name.TrimStart('-') : shell;
        }
        catch (Exception error) when (error is IOException or ObjectDisposedException or UnauthorizedAccessException)
        {
            return shell;
        }
    }

    public TerminalFrame Snapshot(TerminalFrame? previous = null)
    {
        var name = UpdateProcess();
        lock (gate)
        {
            if (extensions.WorkingDirectory is { } cwd && !OperatingSystem.IsLinux())
                Volatile.Write(ref directory, cwd);
            return new TerminalFrame(screen, previous, string.IsNullOrEmpty(screen.Title) ? name : screen.Title,
                directory, exited, exitCode, extensions.Keyboard, extensions.OtherKeys, extensions.Flags);
        }
    }

    public (string Text, bool Exited, int? ExitCode) ReadScreen()
    {
        lock (gate) return (string.Join('\n', screen.ReadText(0)), exited, exitCode);
    }

    public void Resize(int columns, int rows, int cellWidth, int cellHeight)
    {
        if (!exited)
            process.Resize(new PtySize(columns, rows),
                new PtyPixelSize(Math.Min(ushort.MaxValue, columns * cellWidth), Math.Min(ushort.MaxValue, rows * cellHeight)));
        lock (gate)
        {
            if (columns != screen.Columns || rows != screen.Rows)
                screen.Resize(columns, rows, !OperatingSystem.IsWindows());
        }
        updates.Writer.TryWrite(true);
    }

    public void Clear()
    {
        lock (gate)
        {
            var col = screen.CursorColumn;
            var current = screen.GetRow(screen.ScrollbackCount + screen.CursorRow);
            var cells = current.Cells.ToArray();
            var wrapped = current.Wrapped;
            screen.Write(Encoding.ASCII.GetBytes($"\x1b[3J\x1b[2J\x1b[1;{col + 1}H"));
            var first = screen.GetRow(screen.ScrollbackCount);
            Array.Copy(cells, first.Cells, Math.Min(cells.Length, first.Cells.Length));
            first.Wrapped = wrapped;
        }
        updates.Writer.TryWrite(true);
    }

    private static ProtocolException Unwritable() => new("terminal_exited", "This terminal is no longer accepting input.");

    private void Respond(byte[] bytes)
    {
        if (!writes.Writer.TryWrite(new(bytes, default, null)) && !exited)
            failure = "The terminal input queue could not accept a device response.";
    }

    public Task SendAsync(byte[] bytes, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (exited || Volatile.Read(ref disposed) != 0 || process.HasExited) throw Unwritable();
        var done = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        if (!writes.Writer.TryWrite(new(bytes, cancel, done)))
        {
            if (exited || writer.IsCompleted) throw Unwritable();
            throw new ProtocolException("terminal_busy", "The terminal input queue is full.");
        }
        Interlocked.Increment(ref activity);
        return done.Task;
    }

    private async Task WriteInputAsync()
    {
        try
        {
            await foreach (var input in writes.Reader.ReadAllAsync())
            {
                try
                {
                    input.Cancel.ThrowIfCancellationRequested();
                    if (exited || process.HasExited) throw Unwritable();
                    await process.WriteInputAsync(input.Bytes, input.Cancel);
                    input.Completion?.TrySetResult();
                    updates.Writer.TryWrite(true);
                }
                catch (OperationCanceledException) when (input.Cancel.IsCancellationRequested)
                {
                    input.Completion?.TrySetCanceled(input.Cancel);
                }
                catch (Exception error)
                {
                    input.Completion?.TrySetException(error is ProtocolException ? error :
                        new ProtocolException("terminal_write", error.Message));
                    if (input.Completion is null) ReportFailure(error);
                    break;
                }
            }
        }
        finally
        {
            writes.Writer.TryComplete();
            while (writes.Reader.TryRead(out var pending)) pending.Completion?.TrySetException(Unwritable());
        }
    }

    private void ReportFailure(Exception error)
    {
        if (Volatile.Read(ref disposed) != 0) return;
        lock (gate) failure = error.Message;
        updates.Writer.TryWrite(true);
    }

    private async Task ReadOutputAsync()
    {
        int? code = null;
        try
        {
            await foreach (var chunk in process.ReadOutputAsync())
            {
                lock (gate)
                {
                    screen.Write(chunk.Data.Span);
                    extensions.Read(chunk.Data.Span, Respond);
                }
                Interlocked.Increment(ref activity);
                updates.Writer.TryWrite(true);
            }
            code = (await process.WaitForExitAsync()).ExitCode;
        }
        catch (Exception error) { ReportFailure(error); }
        finally
        {
            lock (gate)
            {
                exited = true;
                exitCode = code;
            }
            writes.Writer.TryComplete();
            updates.Writer.TryWrite(true);
        }
    }

    private async Task PublishAsync()
    {
        TerminalFrame? previous = null;
        await foreach (var _ in updates.Reader.ReadAllAsync())
        {
            if (Volatile.Read(ref disposed) != 0) break;
            await Task.Delay(16);
            try
            {
                var frame = Snapshot(previous);
                Update result;
                lock (gate)
                {
                    result = new(frame, bell, clipboard, failure);
                    bell = false;
                    clipboard = null;
                    failure = null;
                }
                previous = frame;
                deliver(this, result);
            }
            catch (Exception error)
            {
                Console.Error.WriteLine($"Terminal projection failed. {error.Message}");
                previous = null;
            }
        }
    }

    public void Stop()
    {
        if (exited || Volatile.Read(ref disposed) != 0) return;
        try { process.Kill(); }
        catch (Exception error) when (error is IOException or InvalidOperationException) { ReportFailure(error); }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        writes.Writer.TryComplete();
        updates.Writer.TryComplete();
        await process.DisposeAsync();
        await Task.WhenAll(reader, writer, publisher);
    }
}
