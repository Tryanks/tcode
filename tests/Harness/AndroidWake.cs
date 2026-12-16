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
            await new Screen(Adb, WaitFor, token).Run();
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

    private sealed class Screen(AdbCommand adb, Func<string, int, Task<string[]>> wait, CancellationToken token)
    {
        private async Task Save(string state)
        {
            const string image = "/data/local/tmp/tcode-check.png";
            await adb("shell", "screencap", "-p", image);
            await adb("pull", image, $"artifacts/android-{state}.png");
        }

        private static string Text(XElement node) => (string?)node.Attribute("text") is { Length: > 0 } label ?
            label : (string?)node.Attribute("content-desc") ?? "";

        private static string Id(XElement node) => (string?)node.Attribute("resource-id") ?? "";

        private async Task<XElement> Find(string label, Func<XElement, bool>? match = null)
        {
            var timer = Stopwatch.StartNew();
            var controls = Array.Empty<XElement>();
            while (timer.Elapsed.TotalSeconds < 20)
            {
                var result = await adb("exec-out", "uiautomator", "dump", "/dev/tty");
                int start = result.IndexOf("<hierarchy", StringComparison.Ordinal);
                int end = result.IndexOf("</hierarchy>", StringComparison.Ordinal);
                if (start >= 0 && end > start)
                {
                    controls = XElement.Parse(result[start..(end + "</hierarchy>".Length)]).Descendants("node").ToArray();
                    if (controls.FirstOrDefault(n => (string?)n.Attribute("enabled") != "false" &&
                        (match?.Invoke(n) ?? Text(n) == label)) is { } found) return found;
                }
                await Task.Delay(250, token);
            }
            var names = controls.Select(n => Id(n).Length > 0 ? Id(n) : Text(n)).Where(s => s.Length is > 0 and < 64);
            throw new IOException($"Missing {label} on Android. Found " + string.Join(", ", names.Distinct().Take(40)));
        }

        private async Task Tap(XElement target)
        {
            if (target.Attribute("bounds")?.Value.Split(['[', ']', ','], StringSplitOptions.RemoveEmptyEntries)
                is not [var left, var top, var right, var bottom]) throw new IOException("No bounds for Android control.");
            int x = (int.Parse(left) + int.Parse(right)) / 2;
            int y = (int.Parse(top) + int.Parse(bottom)) / 2;
            await adb("shell", "input", "tap", x.ToString(), y.ToString());
        }

        private async Task Select(string label)
        {
            await Tap(await Find("Add"));
            await Tap(await Find(label));
        }

        private async Task PrepareFile(string path, string devicePath)
        {
            await adb("push", path, devicePath);
            await adb("shell", "touch", devicePath);
            await adb("shell", "am", "broadcast", "-a", "android.intent.action.MEDIA_SCANNER_SCAN_FILE", "-d", "file://" + devicePath);
        }

        private async Task Uploaded(string original)
        {
            var events = await wait("attachment-ready", 60);
            Console.WriteLine("Android transfer | " + string.Join(", ", events.Where(line =>
                line.StartsWith("attachment-", StringComparison.Ordinal) || line.StartsWith("heartbeat-", StringComparison.Ordinal))));
            if (events.SkipWhile(line => line != "attachment-begin").Contains("attachment-reconnecting"))
                throw new IOException("The local transfer stalled and needed a new connection.");
            if (Environment.GetEnvironmentVariable("TCODE_TEST_DOCUMENTS") is not { Length: > 0 } documents) return;
            var root = Path.Combine(documents, "Tcode");
            var expected = await File.ReadAllBytesAsync(original, token);
            foreach (var folder in Directory.GetDirectories(root))
            {
                var uploads = Path.Combine(folder, "uploads", "review");
                if (!Directory.Exists(uploads)) continue;
                foreach (var file in Directory.EnumerateFiles(uploads, "*", SearchOption.AllDirectories))
                {
                    if (new FileInfo(file).Length != expected.Length) continue;
                    var actual = await File.ReadAllBytesAsync(file, token);
                    if (!expected.AsSpan().SequenceEqual(actual)) continue;
                    Console.WriteLine($"Verified {expected.Length} bytes on the paired host.");
                    return;
                }
            }
            throw new IOException($"The paired host did not receive the original {original}.");
        }

        private async Task PickFiles()
        {
            await PrepareFile("README.md", "/sdcard/Download/Orchard.txt");
            await Select("Attach files");
            var document = await Find("Orchard.txt");
            await Save("document");
            await Tap(document);
            await Uploaded("README.md");
            await Save("file-attached");
            await adb("shell", "run-as", Package, "truncate", "-s", "0", "files/connection.log");
            await PrepareFile("assets/icons/app/tcode.png", "/sdcard/Pictures/Orchard.png");
            await Select("Photo library");
            var photo = await Find("image thumbnail", node => Id(node).EndsWith(":id/icon_thumbnail", StringComparison.Ordinal) ||
                Text(node).StartsWith("Photo taken", StringComparison.OrdinalIgnoreCase) ||
                Text(node).StartsWith("Photo, ", StringComparison.OrdinalIgnoreCase));
            await Save("photos");
            await Tap(photo);
            await Tap(await Find("Add selected photo", node => Text(node).StartsWith("Add", StringComparison.Ordinal) ||
                Text(node).StartsWith("Done", StringComparison.Ordinal)));
            await Uploaded("assets/icons/app/tcode.png");
            await Find("Add");
            await Save("photos-attached");
        }

        internal async Task Run()
        {
            if (await adb("shell", "getprop", "ro.kernel.qemu") != "1") throw new IOException("Expected the test emulator.");
            try
            {
                await CheckDisplay();
                await Task.Delay(3000, token);
                await Save("long");
                await adb("shell", "input", "keyevent", "KEYCODE_BACK");
                await Find("Add");
                await Save("returned");
                await PickFiles();
            }
            catch
            {
                await Save("interaction-error");
                throw;
            }
        }

        private async Task CheckDisplay()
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
                await Tap(await Find("Capture more", node => (string?)node.Attribute("package") == "com.android.systemui" &&
                    (Id(node) == "com.android.systemui:id/screenshot_scroll_chip" || Text(node) == "Capture more")));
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
}
