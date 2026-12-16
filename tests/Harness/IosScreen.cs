using System.Diagnostics;
using System.Text;
using System.Text.Json;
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
            using var content = body == null ? null : new StringContent(JsonSerializer.Serialize(body), Encoding.UTF8, "application/json");
            using var response = content == null ? await client.GetAsync(path, cancel) : await client.PostAsync(path, content, cancel);
            var value = JsonNode.Parse(await response.Content.ReadAsStringAsync(cancel))?["value"];
            if (!response.IsSuccessStatusCode && path.EndsWith("/wda/alert/buttons", StringComparison.Ordinal) &&
                (string?)value?["error"] == "no such alert") return null;
            if (!response.IsSuccessStatusCode)
                throw new IOException($"{path} failed with {response.StatusCode} ({value?["error"]}). {value?["message"]}");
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
        async Task WaitFor(string stage, int target, string? prompt = null)
        {
            long start = Environment.TickCount64;
            while (Count(stage) < target)
            {
                if (Environment.TickCount64 - start > 30000)
                    throw new TimeoutException($"Waiting for {stage}. Received {string.Join(", ", File.ReadLines(trace))}.");
                if (prompt != null)
                {
                    if (await Request(prefix + "wda/alert/buttons") is JsonArray buttons && buttons.Any(b => (string?)b == prompt))
                    {
                        await Save(prompt == "Open" ? "system-open" : "allow-paste");
                        await Request(prefix + "alert/accept", new { name = prompt });
                        prompt = null;
                    }
                    else if (Controls(await Tree()).FirstOrDefault(n => Name(n) == prompt) is { } button)
                    {
                        await Save(prompt == "Open" ? "system-open" : "allow-paste");
                        await Tap(button);
                        prompt = null;
                    }
                }
                await Task.Delay(250, cancel);
            }
        }
        async Task<XElement> Tree() => XElement.Parse((string)(await Request(prefix + "source"))!);
        static IEnumerable<XElement> Controls(XElement root) => root.Descendants()
            .Where(n => (string?)n.Attribute("visible") != "false" && (string?)n.Attribute("enabled") != "false");
        static string Name(XElement n) => (string?)n.Attribute("label") is { Length: > 0 } label ? label :
            (string?)n.Attribute("name") ?? "";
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
            await Sim("launch", "com.facebook.WebDriverAgentRunner.xctrunner");
            await Request(prefix + "wda/setPasteboard", new { content = png, contentType = "image" });
            await Sim("launch", App);
            int read = Count("clipboard-images");
            int uploaded = Count("attachment-ready");
            await Choose("Paste files or image");
            await WaitFor("clipboard-images", read + 1, "Allow Paste");
            await WaitFor("attachment-ready", uploaded + 1);
            await Save("pasted");
            int opened = Count("link-open");
            await Sim("openurl", Link);
            await WaitFor("link-open", opened + 1, "Open");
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
