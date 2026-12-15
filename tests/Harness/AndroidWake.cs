using System.Diagnostics;
using System.Net.NetworkInformation;
using System.Net.Sockets;

internal static class AndroidWake
{
    private const string Package = "com.tryanks.tcode";

    internal static async Task Check(string activity, int rounds, string? desktop = null)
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
}
