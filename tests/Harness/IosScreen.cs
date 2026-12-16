using System.Diagnostics;
using System.Net.Http.Json;
using System.Text.Json.Nodes;
using System.Xml.Linq;

internal static class IosScreen
{
    private const string App = "com.tryanks.tcode";
    private const string Link = "tcode://pair?v=1";

    internal static async Task Check(string device, string trace)
    {
        using var lifetime = new CancellationTokenSource(TimeSpan.FromMinutes(5));
        var cancel = lifetime.Token;
        using var client = new HttpClient(new HttpClientHandler { UseProxy = false })
        {
            BaseAddress = new Uri("http://127.0.0.1:8123/"), Timeout = TimeSpan.FromSeconds(45)
        };
        async Task<JsonNode?> Request(string path, object? body = null)
        {
            using var response = body == null ? await client.GetAsync(path, cancel) : await client.PostAsJsonAsync(path, body, cancel);
            var value = JsonNode.Parse(await response.Content.ReadAsStringAsync(cancel))?["value"];
            if (!response.IsSuccessStatusCode)
                throw new IOException($"{path} failed with {response.StatusCode} ({value?["error"]}).");
            return value;
        }
        var session = await Request("session", new { capabilities = new { alwaysMatch = new
        {
            shouldWaitForQuiescence = false, shouldTerminateApp = false, waitForIdleTimeout = 0.5
        } } });
        string prefix = "session/" + ((string?)session?["sessionId"] ?? throw new IOException("No simulator session.")) + "/";
        async Task Sim(string command, params string[] args)
        {
            var start = new ProcessStartInfo("xcrun") { UseShellExecute = false };
            foreach (var part in new[] { "simctl", command, device }.Concat(args)) start.ArgumentList.Add(part);
            using var process = Process.Start(start)!;
            await process.WaitForExitAsync(cancel);
            if (process.ExitCode != 0) throw new IOException($"simctl {command} failed.");
        }
        Task Save(string tag) => Sim("io", "screenshot", "artifacts/ios-" + tag + ".png");
        int Count(string stage) => File.ReadLines(trace).Count(line => line == stage);
        async Task WaitFor(string stage, int target)
        {
            long start = Environment.TickCount64;
            while (Count(stage) < target)
            {
                if (Environment.TickCount64 - start > 30000)
                    throw new TimeoutException($"Waiting for {stage}. Received {string.Join(", ", File.ReadLines(trace))}.");
                await Task.Delay(250, cancel);
            }
        }
        async Task<XElement> Tree() => XElement.Parse((string)(await Request(prefix + "source"))!);
        static IEnumerable<XElement> Controls(XElement root) => root.Descendants()
            .Where(n => (string?)n.Attribute("visible") != "false" && (string?)n.Attribute("enabled") != "false");
        static string Name(XElement n) => (string?)n.Attribute("label") ?? (string?)n.Attribute("name") ?? "";
        async Task<XElement> Find(params string[] labels)
        {
            var timer = Stopwatch.StartNew();
            while (true)
            {
                var nodes = Controls(await Tree()).ToArray();
                if (nodes.FirstOrDefault(n => labels.Contains(Name(n))) is { } found) return found;
                if (timer.Elapsed.TotalSeconds > 15)
                    throw new IOException($"Missing {labels.First()}. Visible controls " +
                        string.Join(", ", nodes.Select(Name).Where(s => s.Length is > 0 and < 40).Distinct().Take(25)));
                await Task.Delay(250, cancel);
            }
        }
        async Task Tap(XElement node) => await Request(prefix + "wda/tap", new
        {
            x = (int)node.Attribute("x")! + (int)node.Attribute("width")! / 2,
            y = (int)node.Attribute("y")! + (int)node.Attribute("height")! / 2
        });
        async Task Choose(string entry)
        {
            await Tap(await Find("Add"));
            await Tap(await Find(entry));
        }
        try
        {
            await Sim("launch", App);
            await Find("Add");
            await Request(prefix + "wda/dragfromtoforduration", new { fromX = 6, fromY = 265, toX = 48, toY = 265, duration = 0.15 });
            await Find("Add");
            await Save("partial-back");
            foreach (var (label, tag) in new[] { ("Attach files", "document"), ("Photo library", "photos") })
            {
                int before = Count("picker-empty");
                await Choose(label);
                var dismiss = await Find("Cancel", "Close");
                await Save(tag);
                await Tap(dismiss);
                await WaitFor("picker-empty", before + 1);
            }
            string png = Convert.ToBase64String(await File.ReadAllBytesAsync("assets/icons/app/tcode.png", cancel));
            await Request(prefix + "wda/setPasteboard", new { content = png, contentType = "image" });
            int uploaded = Count("attachment-ready");
            await Choose("Paste files or image");
            await Task.Delay(800, cancel);
            if (Controls(await Tree()).FirstOrDefault(n => Name(n) == "Allow Paste") is { } paste) await Tap(paste);
            await WaitFor("attachment-ready", uploaded + 1);
            await Save("pasted");
            int opened = Count("link-open");
            await Sim("openurl", Link);
            var open = await Find("Open");
            await Save("system-open");
            await Tap(open);
            await WaitFor("link-open", opened + 1);
            await Find("Scan a QR code", "Invitation link");
            await Save("warm-link");
            await Sim("terminate", App);
            await Request(prefix + "url", new { url = Link, bundleId = App });
            await WaitFor("link-open", opened + 2);
            await Find("Scan a QR code", "Invitation link");
            await Save("cold-link");
        }
        catch
        {
            await Save("interaction-error");
            throw;
        }
        finally { using var closed = await client.DeleteAsync(prefix.TrimEnd('/'), cancel); }
    }
}
