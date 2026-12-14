using System.ComponentModel;
using System.Diagnostics;
using System.Text;

namespace Tcode.Host;

internal sealed record CommandOutput(int ExitCode, byte[] Data, string Error, bool Truncated)
{
    internal string Text => Encoding.UTF8.GetString(Data);
    internal string Line => Text.TrimEnd('\r', '\n');

    internal CommandOutput RequireSuccess(string operation)
    {
        if (ExitCode != 0)
        {
            var message = string.IsNullOrWhiteSpace(Error) ? Line : Error;
            throw new ProtocolException("git_failed", $"{operation} failed ({ExitCode}). {message}".TrimEnd());
        }
        return this;
    }
}

internal static class SourceProcess
{
    internal static async Task<CommandOutput> RunAsync(string binary, string directory, IReadOnlyList<string> arguments,
        CancellationToken cancel, IReadOnlyDictionary<string, string?>? environment = null, byte[]? input = null,
        int limit = 16 * 1024 * 1024)
    {
        cancel.ThrowIfCancellationRequested();
        var info = new ProcessStartInfo(binary)
        {
            WorkingDirectory = directory,
            UseShellExecute = false,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            RedirectStandardInput = true,
            CreateNoWindow = true
        };
        foreach (var arg in arguments) info.ArgumentList.Add(arg);
        if (binary == "git")
        {
            info.Environment.Remove("GIT_DIR");
            info.Environment.Remove("GIT_WORK_TREE");
            info.Environment.Remove("GIT_INDEX_FILE");
            info.Environment["GIT_OPTIONAL_LOCKS"] = "0";
            info.Environment["GIT_TERMINAL_PROMPT"] = "0";
            info.Environment["LC_ALL"] = "C";
        }
        if (environment != null)
            foreach (var (name, value) in environment)
                if (value == null) info.Environment.Remove(name);
                else info.Environment[name] = value;
        using var process = new Process { StartInfo = info };
        try { process.Start(); }
        catch (Win32Exception ex) { throw new ProtocolException("process_unavailable", $"{binary}: {ex.Message}"); }

        using var registration = cancel.Register(() =>
        {
            try { process.Kill(entireProcessTree: true); }
            catch (Exception ex) when (ex is InvalidOperationException or Win32Exception) { }
        });
        var output = DrainAsync(process.StandardOutput.BaseStream, limit, cancel);
        var errors = DrainAsync(process.StandardError.BaseStream, 64 * 1024, cancel);
        var write = SendInputAsync(process.StandardInput, input, cancel);
        await Task.WhenAll(output, errors, write, process.WaitForExitAsync(cancel));
        cancel.ThrowIfCancellationRequested();
        var (bytes, truncated) = await output;
        return new(process.ExitCode, bytes, Encoding.UTF8.GetString((await errors).Data).Trim(), truncated);
    }

    private static async Task SendInputAsync(StreamWriter writer, byte[]? bytes, CancellationToken cancel)
    {
        await using (writer)
            if (bytes != null) await writer.BaseStream.WriteAsync(bytes, cancel);
    }

    private static async Task<(byte[] Data, bool Truncated)> DrainAsync(Stream stream, int limit, CancellationToken cancel)
    {
        using var buffer = new MemoryStream();
        var chunk = new byte[16384];
        var truncated = false;
        while (await stream.ReadAsync(chunk, cancel) is var count && count != 0)
        {
            var keep = Math.Min(count, limit - (int)buffer.Length);
            if (keep < count) truncated = true;
            buffer.Write(chunk, 0, keep);
        }
        return (buffer.ToArray(), truncated);
    }
}

internal sealed class GitProcess(string directory, CancellationToken cancel, IReadOnlyDictionary<string, string?>? environment = null)
{
    internal string Directory { get; } = directory;
    internal CancellationToken Cancel => cancel;

    internal Task<CommandOutput> TryAsync(params string[] args) => RunAsync(args);

    internal Task<CommandOutput> RunAsync(string[] args, int limit = 16 * 1024 * 1024, byte[]? input = null)
        => SourceProcess.RunAsync("git", Directory, args, cancel, environment, input, limit);

    internal async Task<string> ReadAsync(params string[] args)
    {
        var result = (await TryAsync(args)).RequireSuccess("git " + args[0]);
        if (result.Truncated) throw new ProtocolException("git_output_too_large", $"git {args[0]} produced too much output.");
        return result.Line;
    }

    internal async Task<string?> OptionalAsync(params string[] args)
    {
        var result = await TryAsync(args);
        return result.ExitCode == 0 && !result.Truncated ? result.Line : null;
    }

    internal async Task<string?> RootAsync()
    {
        var result = await TryAsync("rev-parse", "--show-toplevel");
        if (result.ExitCode == 0) return Path.GetFullPath(result.Line);
        if (result.Error.Contains("not a git repository", StringComparison.Ordinal) ||
            result.Error.Contains("must be run in a work tree", StringComparison.Ordinal)) return null;
        throw new ProtocolException("git_failed", result.Error);
    }

    internal async Task<string> ResolveAsync(string revision)
    {
        if (string.IsNullOrWhiteSpace(revision) || revision.StartsWith('-') || revision.IndexOf('\0') >= 0)
            throw new ProtocolException("invalid_revision", "Invalid Git revision.");
        return await ReadAsync("rev-parse", "--verify", "--end-of-options", $"{revision}^{{commit}}");
    }

    internal Task<string?> CurrentBranchAsync() => OptionalAsync("symbolic-ref", "-q", "--short", "HEAD");

    internal async Task<string[]> BranchesAsync() =>
        (await ReadAsync("for-each-ref", "--format=%(refname:strip=2)", "refs/heads"))
            .Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
}
