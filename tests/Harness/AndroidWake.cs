using System.Diagnostics;

internal static class AndroidWake
{
    private const string Package = "com.tryanks.tcode";

    internal static async Task Check(string activity, int rounds)
    {
        using var timeout = new CancellationTokenSource(TimeSpan.FromMinutes(10));
        var token = timeout.Token;
        async Task<string> Adb(params string[] args)
        {
            var command = new ProcessStartInfo("adb")
            {
                UseShellExecute = false, RedirectStandardOutput = true, RedirectStandardError = true
            };
            foreach (var arg in args) command.ArgumentList.Add(arg);
            using var process = Process.Start(command)!;
            try
            {
                var output = process.StandardOutput.ReadToEndAsync(token);
                var errors = process.StandardError.ReadToEndAsync(token);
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
                if (lines.Contains(stage)) return lines;
                await Task.Delay(250, token);
            } while (start.Elapsed.TotalSeconds < seconds);
            throw new TimeoutException($"Waiting for {stage}. Received {string.Join(", ", lines)}.");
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
