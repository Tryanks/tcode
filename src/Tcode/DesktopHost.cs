#if TCODE_DESKTOP
using System.Runtime.InteropServices;
using System.Text.Json.Nodes;
using Tcode.Host;

namespace Tcode;

internal static class DesktopHost
{
    internal static async Task<int> RunAsync(DesktopOptions args, string? password)
    {
        var child = args.Command == "--gui-host";
        using var exit = new CancellationTokenSource();
        void Quit(object? sender, ConsoleCancelEventArgs e)
        {
            e.Cancel = true;
            exit.Cancel();
        }
        void Progress(JsonObject value)
        {
            if (!child) return;
            Console.WriteLine(Wire.Tag("startup", value).ToJsonString());
            Console.Out.Flush();
        }
        using var terminate = OperatingSystem.IsWindows() ? null :
            PosixSignalRegistration.Create(PosixSignal.SIGTERM, signal =>
            {
                signal.Cancel = true;
                exit.Cancel();
            });
        IDisposable? lastWindow = null;
        Console.CancelKeyPress += Quit;
        try
        {
            var root = ProfilePaths.DataDirectory;
            var disconnected = child || args.Has("--exit-on-stdin-close") ? Task.Run(() => WatchParentAsync(exit)) : null;
            var options = args.Hosting();
            await using var host = await ApplicationHost.OpenAsync(root, Progress, exit.Token, options, password);
            if (args.Command == "serve" && args.Directory is { } rootFolder)
                await host.InvokeAsync(HostPeer.Local, "command", "create_project", new() { ["root"] = rootFolder }, exit.Token);
            if (args.Command == "--stdio")
            {
                await host.ServeStdioAsync(Console.OpenStandardInput(), Console.OpenStandardOutput(), exit.Token);
                return 0;
            }
            await using var endpoint = new LocalEndpoint(host);
            if (options.WebEnabled == true || args.Command == "serve")
            {
                var browser = (await host.InvokeAsync(HostPeer.Local, "query", "browser_access", new(), exit.Token))["content"];
                if ((bool?)browser?["enabled"] == true)
                {
                    Console.Error.WriteLine($"Browser access {browser["address"]}");
                    Console.Error.WriteLine($"TLS SHA-256 {browser["fingerprint"]}");
                }
            }
            if (options.RemoteEnabled == true)
            {
                var state = await host.InvokeAsync(HostPeer.Local, "query", "hosting",
                    new() { ["action"] = Wire.Tag("state") }, exit.Token);
                if ((bool?)state["content"]?["enabled"] == true)
                {
                    if (state["content"]?["invite"] == null)
                        await host.InvokeAsync(HostPeer.Local, "query", "hosting",
                            new() { ["action"] = Wire.Tag("new_invitation") }, exit.Token);
                    Console.Error.WriteLine("Remote access is running. Use Tcode pair on this machine to show the invitation.");
                }
                else Console.Error.WriteLine("Remote access is running. Pairing is disabled.");
            }
            Progress(new() { ["state"] = "ready", ["protocol_version"] = Wire.Version });
            if (child)
            {
                await disconnected!;
                var idle = endpoint.WhenUnused(keepLastPipeUntilShutdown: true);
                if (!idle.IsCompleted) Progress(new() { ["state"] = "detached" });
                lastWindow = await idle;
            }
            else if (disconnected != null) await Task.WhenAny(disconnected, endpoint.Completion).Unwrap().WaitAsync(exit.Token);
            else await endpoint.Completion.WaitAsync(exit.Token);
            return 0;
        }
        catch (OperationCanceledException) when (exit.IsCancellationRequested)
        {
            Progress(new() { ["state"] = "cancelled" });
            return 0;
        }
        catch (Exception error)
        {
            Progress(new() { ["state"] = "failed", ["reason"] = error.Message });
            Console.Error.WriteLine("Tcode: " + error.Message);
            return 1;
        }
        finally
        {
            lastWindow?.Dispose();
            Console.CancelKeyPress -= Quit;
        }
    }

    private static async Task WatchParentAsync(CancellationTokenSource exit)
    {
        var buffer = new byte[1];
        using var parent = Console.OpenStandardInput();
        while (await parent.ReadAsync(buffer, exit.Token).ConfigureAwait(false) != 0) { }
        await exit.CancelAsync().ConfigureAwait(false);
    }
}
#endif
