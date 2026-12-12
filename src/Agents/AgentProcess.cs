using System.ComponentModel;
using System.Diagnostics;
using System.Text;

namespace Tcode;

internal sealed class AgentProcess : IDisposable
{
    private readonly Process child;
    private readonly CancellationTokenRegistration cancellation;
    private readonly Task drain;
    private readonly StringBuilder diagnostics = new();

    public StreamWriter Input => child.StandardInput;
    public StreamReader Output => child.StandardOutput;

    public AgentProcess(AgentRequest request, CancellationToken token)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(request.Executable);
        token.ThrowIfCancellationRequested();
        var utf8 = new UTF8Encoding(false);
        var start = new ProcessStartInfo(request.Executable)
        {
            WorkingDirectory = Path.GetFullPath(request.Directory),
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardInputEncoding = utf8,
            StandardOutputEncoding = utf8,
            StandardErrorEncoding = utf8,
            UseShellExecute = false,
            CreateNoWindow = true
        };
        if (OperatingSystem.IsWindows())
            WindowsLaunch.Resolve(start, Environment.GetEnvironmentVariable("PATH") ?? "");
        foreach (string argument in request.Arguments ?? [])
            start.ArgumentList.Add(argument);
        child = Process.Start(start) ?? throw new IOException($"Could not start {request.Provider}.");
        Input.NewLine = "\n";
        Input.AutoFlush = true;
        drain = DrainAsync(child.StandardError);
        cancellation = token.Register(Stop);
    }

    private async Task DrainAsync(StreamReader stderr)
    {
        var buffer = new char[2048];
        try
        {
            int count;
            while ((count = await stderr.ReadAsync(buffer.AsMemory()).ConfigureAwait(false)) > 0)
            {
                lock (diagnostics)
                {
                    diagnostics.Append(buffer, 0, count);
                    if (diagnostics.Length > 8192)
                        diagnostics.Remove(0, diagnostics.Length - 8192);
                }
            }
        }
        catch (IOException) { }
        catch (ObjectDisposedException) { }
    }

    public async Task<string> FailureAsync()
    {
        await Task.WhenAny(drain, Task.Delay(500)).ConfigureAwait(false);
        string status = child.HasExited ? $"exited with code {child.ExitCode}" : "closed its output";
        lock (diagnostics)
            return $"{Path.GetFileName(child.StartInfo.FileName)} {status} before the turn completed. {diagnostics.ToString().Trim()}".TrimEnd();
    }

    public async Task FinishAsync()
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromMilliseconds(500));
        try
        {
            Input.Close();
            await child.WaitForExitAsync(timeout.Token).ConfigureAwait(false);
        }
        catch (Exception error) when (error is IOException or OperationCanceledException or ObjectDisposedException) { }
    }

    private void Stop()
    {
        try
        {
            if (!child.HasExited)
                child.Kill(entireProcessTree: true);
        }
        catch (InvalidOperationException) { }
        catch (Exception error) when (error is Win32Exception or AggregateException or NotSupportedException)
        {
            try { child.Kill(); }
            catch (Exception failure) when (failure is InvalidOperationException or Win32Exception) { }
        }
    }

    public void Dispose()
    {
        cancellation.Dispose();
        try { Stop(); }
        finally { child.Dispose(); }
    }
}
