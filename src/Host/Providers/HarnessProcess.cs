using System.Diagnostics;
using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host.Providers;

internal sealed record HarnessCommand(string Program, IReadOnlyList<string> Arguments,
    IReadOnlyDictionary<string, string> Environment, string Cwd, IReadOnlyCollection<string> Secrets)
{
    internal string? Variable(string key) => Environment.GetValueOrDefault(key) ?? System.Environment.GetEnvironmentVariable(key);

    internal string Redact(string text)
    {
        foreach (var secret in Secrets)
            if (secret.Length > 0) text = text.Replace(secret, "[redacted]", StringComparison.Ordinal);
        return text;
    }

    internal HarnessCommand Append(params IEnumerable<string> arguments) => this with { Arguments = [.. Arguments, .. arguments] };

    internal HarnessCommand WithEnv(string key, string value) => this with
    {
        Environment = new Dictionary<string, string>(Environment) { [key] = value },
        Secrets = [.. Secrets, value]
    };

    internal string? Resolve()
    {
        if (Path.IsPathRooted(Program) || Path.GetDirectoryName(Program) is { Length: > 0 })
        {
            var path = Path.GetFullPath(Program, Cwd);
            if (Executable(path)) return path;
            if (!OperatingSystem.IsWindows()) return null;
        }
        var pathEnv = Environment.GetValueOrDefault("PATH") ?? System.Environment.GetEnvironmentVariable("PATH") ?? "";
        var extensions = OperatingSystem.IsWindows() && !Path.HasExtension(Program)
            ? (Environment.GetValueOrDefault("PATHEXT") ?? System.Environment.GetEnvironmentVariable("PATHEXT") ?? ".EXE;.COM;.CMD").Split(';')
            : [""];
        foreach (var directory in pathEnv.Split(Path.PathSeparator, StringSplitOptions.RemoveEmptyEntries))
        {
            var folder = directory.Trim('"');
            if (!Path.IsPathFullyQualified(folder)) continue;
            foreach (var ext in extensions)
            {
                var path = Path.Combine(folder, Program + ext);
                if (Executable(path)) return path;
            }
        }
        return null;
    }

    private static bool Executable(string path)
    {
        if (!File.Exists(path)) return false;
        if (OperatingSystem.IsWindows()) return true;
        try
        {
            return (File.GetUnixFileMode(path) & (UnixFileMode.GroupExecute | UnixFileMode.UserExecute | UnixFileMode.OtherExecute)) != 0;
        }
        catch (IOException) { return false; }
        catch (UnauthorizedAccessException) { return false; }
    }

    internal ProcessStartInfo StartInfo()
    {
        if (!Directory.Exists(Cwd)) throw new ProtocolException("workspace_unavailable", $"The working directory is unavailable. {Cwd}");
        var start = new ProcessStartInfo
        {
            FileName = Resolve() ?? throw new FileNotFoundException($"Cannot find an executable for {Program}.", Program),
            WorkingDirectory = Cwd,
            UseShellExecute = false,
            CreateNoWindow = true,
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardInputEncoding = new UTF8Encoding(false),
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8
        };
        start.Environment.Remove("CLAUDECODE");
        start.Environment.Remove("CLAUDE_CODE_ENTRYPOINT");
        start.Environment.Remove("CLAUDE_CODE_CHILD_SESSION");
        foreach (var (key, value) in Environment) start.Environment[key] = value;
        if (OperatingSystem.IsWindows()) WindowsLaunch.Resolve(start, start.Environment["PATH"] ?? "");
        foreach (var argument in Arguments) start.ArgumentList.Add(argument);
        return start;
    }

    internal async Task<CommandResult> RunAsync(CancellationToken cancel, int timeoutSeconds = 30)
    {
        using var deadline = CancellationTokenSource.CreateLinkedTokenSource(cancel);
        deadline.CancelAfter(TimeSpan.FromSeconds(timeoutSeconds));
        try
        {
            await using var process = await HarnessProcess.StartAsync(this, deadline.Token);
            process.EndInput();
            var output = await process.Output.ReadToEndAsync(deadline.Token);
            var code = await process.ExitCodeAsync(deadline.Token);
            return new(code, output, await process.ErrorOutput);
        }
        catch (OperationCanceledException) when (!cancel.IsCancellationRequested)
        {
            throw new TimeoutException($"{Path.GetFileName(Program)} did not respond within {timeoutSeconds} seconds.");
        }
    }

    internal static IReadOnlyList<string> SplitArguments(string? text)
    {
        if (string.IsNullOrWhiteSpace(text)) return [];
        var result = new List<string>();
        var current = new StringBuilder();
        char quote = '\0';
        bool started = false;
        for (int i = 0; i < text.Length; i++)
        {
            char c = text[i];
            if (quote == '\0' && char.IsWhiteSpace(c))
            {
                if (started) result.Add(current.ToString());
                current.Clear();
                started = false;
                continue;
            }
            if (c == '\\' && quote != '\'' && i + 1 < text.Length)
            {
                char next = text[i + 1];
                if (next == '\n') { i++; continue; }
                if (quote == '\0' || next is '\\' or '"' or '$' or (char)96)
                {
                    c = next;
                    i++;
                }
            }
            else if (quote == '\0' && c is '\'' or '"') { quote = c; started = true; continue; }
            else if (quote != '\0' && c == quote) { quote = '\0'; continue; }
            started = true;
            current.Append(c);
        }
        if (quote != '\0') throw new ProtocolException("invalid_arguments", "An argument contains an unclosed quote.");
        if (started) result.Add(current.ToString());
        return result;
    }
}

internal sealed record CommandResult(int Code, string Output, string Error)
{
    internal string RequireSuccess()
    {
        if (Code != 0) throw new InvalidOperationException(Error.Trim() is { Length: > 0 } error
            ? error : $"The provider exited with status {Code}.");
        return Output;
    }
}

internal sealed class HarnessProcess : IAsyncDisposable
{
    private readonly Process process;
    private readonly SemaphoreSlim writer = new(1, 1);
    private readonly CancellationTokenRegistration registration;
    private int disposed;
    internal Task<string> ErrorOutput { get; }
    internal StreamReader Output => process.StandardOutput;
    internal StreamReader Errors => process.StandardError;
    internal bool Exited => process.HasExited;

    private HarnessProcess(Process process, HarnessCommand command, CancellationToken cancel, bool readErrors)
    {
        this.process = process;
        process.StandardInput.NewLine = "\n";
        registration = cancel.Register(Stop);
        ErrorOutput = readErrors ? ReadErrorsAsync(process.StandardError, command) : Task.FromResult("");
    }

    internal static Task<HarnessProcess> StartAsync(HarnessCommand command, CancellationToken cancel, bool readErrors = true)
        => Task.Run(() =>
        {
            cancel.ThrowIfCancellationRequested();
            var process = Process.Start(command.StartInfo()) ?? throw new InvalidOperationException("Unable to start the provider.");
            return new HarnessProcess(process, command, cancel, readErrors);
        }, cancel);

    private static async Task<string> ReadErrorsAsync(StreamReader reader, HarnessCommand command)
    {
        char[] buffer = new char[4096];
        var tail = new StringBuilder();
        while (await reader.ReadAsync(buffer) is var size && size > 0)
        {
            tail.Append(buffer, 0, size);
            if (tail.Length > 16384) tail.Remove(0, tail.Length - 16384);
        }
        return command.Redact(tail.ToString());
    }

    internal async Task WriteAsync(string text, CancellationToken cancel)
    {
        await writer.WaitAsync(cancel);
        try
        {
            await process.StandardInput.WriteLineAsync(text.AsMemory(), cancel);
            await process.StandardInput.FlushAsync(cancel);
        }
        finally { writer.Release(); }
    }

    internal Task WriteAsync(JsonObject payload, CancellationToken cancel)
        => WriteAsync(payload.ToJsonString(), cancel);

    internal void EndInput() => process.StandardInput.Close();

    internal async Task<int> ExitCodeAsync(CancellationToken cancel)
    {
        await process.WaitForExitAsync(cancel);
        return process.ExitCode;
    }

    internal void Stop()
    {
        try { if (!process.HasExited) process.Kill(true); }
        catch (InvalidOperationException) { }
        catch (System.ComponentModel.Win32Exception) when (process.HasExited) { }
    }

    public async ValueTask DisposeAsync()
    {
        if (Interlocked.Exchange(ref disposed, 1) != 0) return;
        await registration.DisposeAsync();
        try
        {
            Stop();
            await process.WaitForExitAsync();
            await ErrorOutput.WaitAsync(TimeSpan.FromSeconds(2));
        }
        catch (TimeoutException) { }
        finally { process.Dispose(); }
    }
}
