#if TCODE_DESKTOP
using System.Diagnostics;

namespace Tcode;

internal static class LoginShell
{
    private const string Marker = "__TCODE_LOGIN_SHELL_ENV__";
    internal static string? Failure { get; private set; }

    internal static async Task ImportAsync()
    {
        if (OperatingSystem.IsWindows() || Environment.GetEnvironmentVariable("TERM") != null ||
            Environment.GetEnvironmentVariable("TCODE_DISABLE_STARTUP_CHECKS") == "1") return;
        var shell = Environment.GetEnvironmentVariable("SHELL") ?? (OperatingSystem.IsMacOS() ? "/bin/zsh" : "/bin/sh");
        try
        {
            if (!Path.IsPathFullyQualified(shell)) throw new IOException("Expected an absolute login shell path.");
            var start = new ProcessStartInfo(shell)
            {
                UseShellExecute = false, RedirectStandardInput = true, RedirectStandardOutput = true, RedirectStandardError = true,
                ArgumentList = { "-l", "-i", "-c", $"echo {Marker}; command env -0" }
            };
            using var process = Process.Start(start) ?? throw new IOException("Could not start the login shell.");
            process.StandardInput.Close();
            using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(10));
            try
            {
                var text = process.StandardOutput.ReadToEndAsync(timeout.Token);
                var drain = process.StandardError.BaseStream.CopyToAsync(Stream.Null, timeout.Token);
                await Task.WhenAll(text, drain, process.WaitForExitAsync(timeout.Token)).ConfigureAwait(false);
                if (process.ExitCode != 0) throw new IOException($"Login shell exited with {process.ExitCode}.");
                foreach (var (name, value) in Read(await text.ConfigureAwait(false)))
                    if (name == "PATH" || Environment.GetEnvironmentVariable(name) == null)
                        Environment.SetEnvironmentVariable(name, value);
            }
            catch (OperationCanceledException)
            {
                if (!process.HasExited) process.Kill(entireProcessTree: true);
                throw new IOException("Login shell timed out.");
            }
        }
        catch (Exception error) { Failure = error.Message; }
    }

    internal static IEnumerable<(string Name, string Value)> Read(string text)
    {
        int start = text.IndexOf(Marker, StringComparison.Ordinal);
        if (start < 0) throw new InvalidDataException("The login shell returned no environment.");
        foreach (var item in text[(start + Marker.Length)..].TrimStart('\n', '\r').Split('\0'))
        {
            int split = item.IndexOf('=');
            if (split < 1) continue;
            var key = item[..split];
            if (key is "PWD" or "OLDPWD" or "SHLVL" or "_" or "PS1" or "PROMPT" or "TCODE_PASSWORD") continue;
            yield return (key, item[(split + 1)..]);
        }
    }
}
#endif
