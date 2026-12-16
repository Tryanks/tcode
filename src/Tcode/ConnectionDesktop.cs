#if TCODE_DESKTOP
using System.Diagnostics;
using System.IO.Pipes;
using System.Text;
using System.Text.Json.Nodes;
using Tcode.Host;

namespace Tcode;

internal sealed partial class Connection
{
    private Process? hostProcess;
    private NamedPipeClientStream? pipe;
    private string? lastDiagnostic;
    internal Action<JsonNode>? StartupChanged { get; set; }

    private static Process Launch(params string[] args)
    {
        string executable = System.IO.Path.Combine(AppContext.BaseDirectory, OperatingSystem.IsWindows() ? "Tcode.exe" : "Tcode");
        if (!File.Exists(executable) && Environment.ProcessPath is { } running &&
            string.Equals(System.IO.Path.GetFileNameWithoutExtension(running), "Tcode", StringComparison.OrdinalIgnoreCase))
            executable = running;
        var start = new ProcessStartInfo(executable)
        {
            CreateNoWindow = true,
            UseShellExecute = false,
            RedirectStandardInput = true,
            RedirectStandardError = true,
            RedirectStandardOutput = true,
            StandardInputEncoding = new UTF8Encoding(false),
            StandardOutputEncoding = Encoding.UTF8,
            StandardErrorEncoding = Encoding.UTF8
        };
        foreach (var arg in args) start.ArgumentList.Add(arg);
        return Process.Start(start) ?? throw new IOException($"Could not start {executable}.");
    }

    private Task<NamedPipeClientStream> AttachDesktopAsync(CancellationToken cancel) =>
        LocalEndpoint.ConnectOrStartAsync(ProfilePaths.DataDirectory, StartHostAsync, cancel);

    private async Task<NamedPipeClientStream> StartHostAsync(string root, CancellationToken cancel)
    {
        var child = hostProcess = Launch(DesktopMain.Options.Forward.ToArray());
        child.ErrorDataReceived += (_, e) =>
        {
            if (e.Data is { Length: > 0 } line) lastDiagnostic = line;
        };
        child.BeginErrorReadLine();
        try
        {
            while (await child.StandardOutput.ReadLineAsync(cancel).ConfigureAwait(false) is { } line)
            {
                var packet = JsonNode.Parse(line);
                if ((string?)packet?["type"] != "startup" || packet["content"] is not JsonObject state)
                    throw new IOException("Invalid Tcode startup response.");
                if ((string?)state["state"] == "failed")
                {
                    var winner = await LocalEndpoint.ConnectAsync(root, 500, cancel).ConfigureAwait(false);
                    if (winner != null)
                    {
                        await StopChildAsync().ConfigureAwait(false);
                        return winner;
                    }
                    StartupChanged?.Invoke(state);
                    throw new IOException((string?)state["reason"]);
                }
                StartupChanged?.Invoke(state);
                if ((string?)state["state"] == "cancelled") throw new OperationCanceledException(cancel);
                if ((string?)state["state"] != "ready") continue;
                if ((int?)state["protocol_version"] != Wire.Version) throw new IOException("ProtocolMismatch");
                return await LocalEndpoint.ConnectAsync(root, 5000, cancel).ConfigureAwait(false)
                    ?? throw new IOException("The local Tcode host did not accept a client.");
            }
            await child.WaitForExitAsync(cancel).ConfigureAwait(false);
            throw new IOException(lastDiagnostic ?? "The Tcode host closed during startup.");
        }
        catch
        {
            await StopChildAsync().ConfigureAwait(false);
            throw;
        }
    }

    private async Task StopChildAsync()
    {
        if (hostProcess is not { } child) return;
        hostProcess = null;
        try
        {
            child.StandardInput.Close();
            while (await child.StandardOutput.ReadLineAsync().ConfigureAwait(false) is { } line)
            {
                if ((string?)JsonNode.Parse(line)?["content"]?["state"] == "detached") return;
            }
            await child.WaitForExitAsync().ConfigureAwait(false);
        }
        finally { child.Dispose(); }
    }
}
#endif
