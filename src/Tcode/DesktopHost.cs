#if TCODE_DESKTOP
using System.Text.Json.Nodes;
using Tcode.Host;

namespace Tcode;

internal static class DesktopHost
{
    internal static async Task<int> RunAsync(string[] args)
    {
        var child = args.Contains("--gui-host");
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
        Console.CancelKeyPress += Quit;
        try
        {
            var root = ProfilePaths.DataDirectory;
            var disconnected = child ? Task.Run(() => WatchParentAsync(exit)) : null;
            await using var host = await ApplicationHost.OpenAsync(root, Progress, exit.Token);
            if (args.Contains("--stdio"))
            {
                await host.ServeStdioAsync(Console.OpenStandardInput(), Console.OpenStandardOutput(), exit.Token);
                return 0;
            }
            await using var endpoint = new LocalEndpoint(host);
            Progress(new() { ["state"] = "ready", ["protocol_version"] = Wire.Version });
            if (disconnected != null)
            {
                await disconnected;
                var idle = endpoint.WhenUnused();
                if (!idle.IsCompleted) Progress(new() { ["state"] = "detached" });
                await idle;
            }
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
        finally { Console.CancelKeyPress -= Quit; }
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
