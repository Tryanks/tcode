using System.Diagnostics;
using System.Text;

namespace Tcode;

internal static class WorkspaceCommand
{
    public static async Task<string> Run(string directory, string executable, string[] arguments, CancellationToken token, string? input = null)
    {
        var start = new ProcessStartInfo(executable)
        {
            WorkingDirectory = Path.GetFullPath(directory),
            RedirectStandardInput = true,
            RedirectStandardOutput = true,
            RedirectStandardError = true,
            StandardInputEncoding = new UTF8Encoding(false),
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8,
            UseShellExecute = false,
            CreateNoWindow = true
        };
        start.Environment.Remove("GIT_DIR");
        start.Environment.Remove("GIT_WORK_TREE");
        start.Environment.Remove("GIT_INDEX_FILE");
        start.Environment["GIT_TERMINAL_PROMPT"] = "0";
        start.Environment["LC_ALL"] = "C";
        if (executable == "gh")
        {
            start.Environment.Remove("GH_REPO");
            start.Environment["GH_PROMPT_DISABLED"] = "1";
        }
        foreach (string arg in arguments) start.ArgumentList.Add(arg);
        token.ThrowIfCancellationRequested();
        using var process = Process.Start(start) ?? throw new IOException($"Could not start {executable}.");
        using var timeout = CancellationTokenSource.CreateLinkedTokenSource(token);
        timeout.CancelAfter(TimeSpan.FromSeconds(90));
        try
        {
            var output = Capture(process.StandardOutput, 2 * 1024 * 1024, timeout.Token);
            var error = Capture(process.StandardError, 8192, timeout.Token);
            if (input != null)
                await process.StandardInput.WriteAsync(input.AsMemory(), timeout.Token).ConfigureAwait(false);
            process.StandardInput.Close();
            await process.WaitForExitAsync(timeout.Token).ConfigureAwait(false);
            await Task.WhenAll(output, error).ConfigureAwait(false);
            if (process.ExitCode != 0)
                throw new IOException(string.IsNullOrWhiteSpace(error.Result) ? output.Result.Trim() : error.Result.Trim());
            return output.Result;
        }
        catch (OperationCanceledException)
        {
            if (!process.HasExited) process.Kill(entireProcessTree: true);
            token.ThrowIfCancellationRequested();
            throw new TimeoutException($"{executable} did not finish within 90 seconds.");
        }
    }

    private static async Task<string> Capture(StreamReader reader, int limit, CancellationToken token)
    {
        var buffer = new char[8192];
        var content = new StringBuilder();
        int count;
        while ((count = await reader.ReadAsync(buffer, token).ConfigureAwait(false)) > 0)
            if (content.Length <= limit) content.Append(buffer, 0, count);
        if (content.Length > limit) throw new IOException("The output is too large. Inspect it from the terminal.");
        return content.ToString();
    }
}
