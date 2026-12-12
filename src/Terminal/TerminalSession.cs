using System.Text;
using System.Threading.Channels;
using MiniPty;
using Emulator = Terminal.Emulation.Terminal;

namespace Tcode;

internal sealed class TerminalSession : IDisposable
{
    readonly PtySession pty;
    readonly Channel<ReadOnlyMemory<byte>> input = Channel.CreateBounded<ReadOnlyMemory<byte>>(512);
    readonly Action changed;
    readonly Lock gate = new();
    readonly Emulator screen = new(80, 24, 3000);
    bool disposed;
    string status;

    public TerminalSession(string directory, Action changed)
    {
        this.changed = changed;
        var windows = OperatingSystem.IsWindows();
        var shell = Environment.GetEnvironmentVariable(windows ? "ComSpec" : "SHELL");
        if (string.IsNullOrWhiteSpace(shell) || !File.Exists(shell))
            shell = windows ? "cmd.exe" : "/bin/sh";
        status = Path.GetFileName(shell);
        pty = Pty.Start(new PtyStartInfo
        {
            FileName = shell,
            WorkingDirectory = directory,
            Size = new PtySize(screen.Columns, screen.Rows),
            TerminalName = "xterm-256color",
            KillProcessTree = true
        });
        screen.Response += (_, bytes) => Send(bytes.ToArray());
        Completion = Task.Run(ReadAsync);
        _ = Task.Run(WriteAsync);
    }

    public Task Completion { get; }
    public bool Running { get { lock (gate) return !disposed; } }
    public string Status { get { lock (gate) return status; } }

    public T Read<T>(Func<Emulator, T> read)
    {
        lock (gate) return read(screen);
    }

    public void Resize(int columns, int rows)
    {
        lock (gate)
        {
            if (screen.Columns == columns && screen.Rows == rows) return;
            try
            {
                if (!disposed && !pty.HasExited) pty.Resize(new PtySize(columns, rows));
                screen.Resize(columns, rows, !OperatingSystem.IsWindows());
            }
            catch (Exception e) { status = e.Message; }
        }
        changed();
    }

    public bool Send(string text) => Send(Encoding.UTF8.GetBytes(text));

    bool Send(byte[] bytes)
    {
        if (input.Writer.TryWrite(bytes)) return true;
        lock (gate)
        {
            if (disposed) return false;
            status = "Shell input is busy";
        }
        changed();
        return false;
    }

    async Task WriteAsync()
    {
        try
        {
            await foreach (var bytes in input.Reader.ReadAllAsync())
                await pty.WriteInputAsync(bytes);
        }
        catch (Exception e)
        {
            lock (gate)
            {
                if (disposed || pty.HasExited) return;
                status = e.Message;
                input.Writer.TryComplete();
            }
            changed();
        }
    }

    async Task ReadAsync()
    {
        string result;
        try
        {
            await foreach (var chunk in pty.ReadOutputAsync())
            {
                lock (gate)
                {
                    if (disposed) return;
                    screen.Write(chunk.Data.Span);
                }
                changed();
            }
            result = $"Exited · {(await pty.WaitForExitAsync()).ExitCode}";
        }
        catch (Exception e) { result = e.Message; }
        Close(result);
    }

    public void Dispose() => Close("Stopped");

    void Close(string result)
    {
        lock (gate)
        {
            if (disposed) return;
            status = result;
            disposed = true;
            input.Writer.TryComplete();
            pty.Dispose();
        }
        changed();
    }
}
