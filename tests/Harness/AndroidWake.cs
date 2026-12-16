using System.Diagnostics;
using System.Net.NetworkInformation;
using System.Net.Sockets;
using System.Xml.Linq;

internal static class AndroidWake
{
    private const string Package = "com.tryanks.tcode";

    private delegate Task<string> AdbCommand(params string[] args);

    internal static async Task Check(string? activity, int rounds, string? desktop = null)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromMinutes(10));
        var token = timeout.Token;
        Task<string> Adb(params string[] args) => Run("adb", null, args);

        async Task<string> Run(string name, string? input, params string[] args)
        {
            var command = new ProcessStartInfo(name)
            {
                UseShellExecute = false, RedirectStandardOutput = true, RedirectStandardError = true,
                RedirectStandardInput = input != null
            };
            foreach (var arg in args) command.ArgumentList.Add(arg);
            using var process = Process.Start(command)!;
            try
            {
                var output = process.StandardOutput.ReadToEndAsync(token);
                var errors = process.StandardError.ReadToEndAsync(token);
                if (input != null)
                {
                    await process.StandardInput.WriteAsync(input.AsMemory(), token);
                    process.StandardInput.Close();
                }
                await process.WaitForExitAsync(token);
                if (process.ExitCode != 0) throw new IOException(await errors);
                return (await output).Trim();
            }
            finally
            {
                if (!process.HasExited) process.Kill(true);
            }
        }

        async Task<string[]> WaitFor(string stage, int seconds)
        {
            var start = Stopwatch.StartNew();
            string[] lines;
            do
            {
                lines = (await Adb("exec-out", "run-as", Package, "cat", "files/connection.log"))
                    .Split('\n', StringSplitOptions.RemoveEmptyEntries | StringSplitOptions.TrimEntries);
                if (lines.Any(line => line.StartsWith("pairing-failed", StringComparison.Ordinal)))
                    throw new IOException($"Pairing failed. Received {string.Join(", ", lines)}.");
                if (lines.Contains(stage)) return lines;
                await Task.Delay(250, token);
            } while (start.Elapsed.TotalSeconds < seconds);
            throw new TimeoutException($"Waiting for {stage}. Received {string.Join(", ", lines)}.");
        }

        if (activity == null)
        {
            await CheckDisplay(Adb, WaitFor, token);
            return;
        }
        if (desktop != null)
        {
            var lan = NetworkInterface.GetAllNetworkInterfaces()
                .Where(adapter => adapter.OperationalStatus == OperationalStatus.Up && adapter.NetworkInterfaceType != NetworkInterfaceType.Loopback)
                .Select(adapter => adapter.GetIPProperties())
                .Where(info => info.GatewayAddresses.Any(g => g.Address.AddressFamily == AddressFamily.InterNetwork))
                .SelectMany(info => info.UnicastAddresses)
                .First(info => info.Address.AddressFamily == AddressFamily.InterNetwork).Address;
            await Adb("shell", "run-as", Package, "touch", "files/diagnostics.enabled");
            for (int round = 1; round <= rounds; round++)
            {
                await Adb("shell", "am", "force-stop", Package);
                await Adb("shell", "run-as", Package, "truncate", "-s", "0", "files/connection.log");
                var command = round == 1 ? new[] { desktop, "pair" } : [desktop, "pair", "--new"];
                var invitation = (await Run("dotnet", null, command)).Split('\n').Last().Trim();
                if (!invitation.StartsWith("tcode://", StringComparison.Ordinal)) throw new IOException("Missing invitation.");
                var payload = $"{invitation}\n{lan}\n";
                var stored = await Run("adb", payload, "shell", "-T", "run-as", Package, "tee", "files/pair-once");
                if (stored != payload.TrimEnd()) throw new IOException("The emulator did not receive the complete invitation.");
                await Adb("shell", "am", "start", "-W", "-n", Package + "/" + activity,
                    "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER");
                var events = await WaitFor("threads", 90);
                Console.WriteLine($"Android pairing {round}/{rounds} | {string.Join(", ", events)}");
                string[] expected = ["paired", "paired-endpoint", "connected", "route-lan", "threads"];
                if (!events.Where(expected.Contains).SequenceEqual(expected))
                    throw new IOException("The paired LAN endpoint must carry the initial thread index.");
            }
            return;
        }

        for (int round = 1; round <= rounds; round++)
        {
            await Adb("shell", "am", "force-stop", Package);
            await Adb("shell", "run-as", Package, "truncate", "-s", "0", "files/connection.log");
            await Adb("shell", "am", "start", "-W", "-n", Package + "/" + activity,
                "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER");
            var events = await WaitFor("history", 90);
            Console.WriteLine($"Android cold start {round}/{rounds} | {string.Join(", ", events)}");
            var expected = new[] { "connecting", "connected", "route-lan" };
            if (!events.Where(expected.Contains).SequenceEqual(expected))
                throw new IOException("Cold start must restore history over a single LAN connection.");
        }

        var pid = await Adb("shell", "pidof", Package);
        if (pid.Length == 0) throw new IOException("The Android client is not running.");
        for (int round = 1; round <= rounds; round++)
        {
            await Adb("shell", "run-as", Package, "truncate", "-s", "0", "files/connection.log");
            await Adb("shell", "input", "keyevent", "KEYCODE_HOME");
            await WaitFor(round % 2 == 0 ? "transport-closed" : "parked", 20);
            await Adb("shell", "am", "start", "-W", "--activity-single-top", "-n", Package + "/" + activity,
                "-a", "android.intent.action.MAIN", "-c", "android.intent.category.LAUNCHER");
            var events = await WaitFor("restored-scope", 60);
            Console.WriteLine($"Android foreground {round}/{rounds} | {string.Join(", ", events)}");
            if (await Adb("shell", "pidof", Package) != pid) throw new IOException("Android relaunched the process.");
            var expected = new[] { "parked", "resuming", "connected", "route-lan", "restored-scope" };
            if (!events.Where(expected.Contains).SequenceEqual(expected))
                throw new IOException("Each foreground transition must reconnect on the LAN and restore scope exactly once.");
            if (events.Count(e => e == "transport-closed") != 1 ||
                Array.IndexOf(events, "transport-closed") > Array.IndexOf(events, "connecting"))
                throw new IOException("The previous endpoint must close before dialing its replacement.");
        }
    }

    private static async Task CheckDisplay(AdbCommand adb, Func<string, int, Task<string[]>> wait, CancellationToken token)
    {
        await adb("shell", "run-as", Package, "truncate", "-s", "0", "files/connection.log");
        try
        {
            await adb("shell", "cmd", "thermalservice", "override-status", "3");
            await wait("reduced-motion", 15);
        }
        finally { await adb("shell", "cmd", "thermalservice", "reset"); }
        await wait("system-motion", 15);
        const string duration = "accessibility_interactive_ui_timeout_ms";
        var original = await adb("shell", "settings", "get", "secure", duration);
        try
        {
            await adb("shell", "settings", "put", "secure", duration, "30000");
            await adb("shell", "input", "keyevent", "KEYCODE_SYSRQ");
            await wait("capture-search", 15);
            var timer = Stopwatch.StartNew();
            while (true)
            {
                var result = await adb("exec-out", "uiautomator", "dump", "/dev/tty");
                int start = result.IndexOf("<hierarchy", StringComparison.Ordinal);
                int end = result.IndexOf("</hierarchy>", StringComparison.Ordinal);
                if (start >= 0 && end > start)
                {
                    var root = XElement.Parse(result[start..(end + "</hierarchy>".Length)]);
                    var controls = root.Descendants("node").Where(node => (string?)node.Attribute("package") == "com.android.systemui");
                    var action = controls.FirstOrDefault(node => (string?)node.Attribute("resource-id") == "com.android.systemui:id/screenshot_scroll_chip" ||
                        (string?)node.Attribute("text") == "Capture more" || (string?)node.Attribute("content-desc") == "Capture more");
                    if (action?.Attribute("bounds")?.Value.Split(['[', ']', ','], StringSplitOptions.RemoveEmptyEntries)
                        is [var left, var top, var right, var bottom])
                    {
                        int x = (int.Parse(left) + int.Parse(right)) / 2;
                        int y = (int.Parse(top) + int.Parse(bottom)) / 2;
                        await adb("shell", "input", "tap", x.ToString(), y.ToString());
                        break;
                    }
                    if (timer.Elapsed.TotalSeconds > 15)
                        throw new IOException("Missing Android capture action. System controls " +
                            string.Join(", ", controls.Select(node => (string?)node.Attribute("resource-id"))));
                }
                if (timer.Elapsed.TotalSeconds > 15) throw new TimeoutException("Waiting for the Android screenshot controls.");
                await Task.Delay(250, token);
            }
            var events = await wait("capture-end", 30);
            int tiles = events.Count(stage => stage == "capture-tile");
            Console.WriteLine($"Android long screenshot delivered {tiles} tiles.");
            if (tiles < 2) throw new IOException("Expected more than one tile from the long conversation.");
        }
        finally
        {
            if (original == "null") await adb("shell", "settings", "delete", "secure", duration);
            else await adb("shell", "settings", "put", "secure", duration, original);
        }
    }
}
