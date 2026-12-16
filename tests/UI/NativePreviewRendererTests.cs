#if TCODE_TEST_WEBKIT
using System.Diagnostics;
using System.Net;
using System.Net.Sockets;
using System.Text.Json.Nodes;
using Tcode.Host;
using Tcode.Host.Tests;

namespace Tcode.Tests;

public sealed partial class NativePreviewTests
{
    [TestMethod]
    public async Task TheDesktopAcceptsAgentNavigationAndRestoresTabsWhenAnotherRendererLeaves()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-renderer-");
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(60));
        var stop = timeout.Token;
        using var site = new TcpListener(IPAddress.Loopback, 0);
        site.Start();
        var server = Serve(site, stop);
        try
        {
            var root = new JsonObject
            {
                ["projects"] = new JsonArray(),
                ["sessions"] = new JsonArray(new JsonObject
                {
                    ["id"] = "timetable", ["provider"] = "codex", ["title"] = "Last train",
                    ["cwd"] = profile.FullName, ["created_at"] = 100, ["updated_at"] = 101
                })
            };
            File.WriteAllText(Path.Join(profile.FullName, "sessions.json"), root.ToJsonString());
            await using var host = await ApplicationHost.OpenAsync(profile.FullName,
                options: new(WebEnabled: false, RemoteEnabled: false, StartChecks: false), cancel: stop);
            await using var endpoint = new LocalEndpoint(host);
            var tools = await host.OnHostAsync(() => host.Tools!.AttachAsync(host.Session("timetable"), stop));
            using var client = new ToolClient(tools.Single(e => e.Name == "tcode_preview"));

            using var app = Process.Start(new ProcessStartInfo(Path.Join(AppContext.BaseDirectory, "Tcode"))
            {
                UseShellExecute = false,
                ArgumentList = { "--data-dir", profile.FullName, "--open-latest" },
                Environment = { ["TCODE_DISABLE_STARTUP_CHECKS"] = "1" }
            })!;
            try
            {
                while (!await host.OnHostAsync(() => host.Subscribers("preview").Any() &&
                    host.Subscribers("session_events").Any(c => c.SessionId == "timetable")))
                {
                    Assert.IsFalse(app.HasExited);
                    await Task.Delay(25, stop);
                }
                await client.Data("preview_open", new() { ["url"] = site.LocalEndpoint.ToString() });
                string origin = $"http://{site.LocalEndpoint}/";
                await CheckDocument(client, origin, null);

                Assert.IsTrue(await host.OnHostAsync(() =>
                    host.Subscribers("preview_session").Any(c => c.SessionId == "timetable")));
                Assert.IsFalse(await host.OnHostAsync(() => host.Subscribers("dev_servers").Any()));
                var next = origin + "changed";
                var peer = new HostPeer("second");
                var args = new JsonObject { ["client"] = new JsonObject { ["id"] = peer.Id, ["name"] = "Tablet" } };
                await host.OnHostAsync(() => host.Subscribe(new(peer, "preview", args, stop), _ => { }));
                await host.InvokeAsync(peer, "subscribe", "preview", args, stop);
                await host.InvokeAsync(peer, "command", "show_preview_here", new()
                {
                    ["session_id"] = "timetable", ["client_id"] = peer.Id, ["take_over"] = true
                }, stop);
                await host.InvokeAsync(peer, "command", "report_preview_tabs", new()
                {
                    ["session_id"] = "timetable", ["client_id"] = peer.Id,
                    ["tabs"] = new JsonArray(new JsonObject { ["url"] = next, ["canvas"] = new JsonArray(314, 302) },
                        new JsonObject { ["url"] = origin })
                }, stop);
                await host.OnHostAsync(() => host.Disconnect(peer));
                await CheckDocument(client, next, (314, 302));
                await client.Data("preview_resize", new() { ["mode"] = "fill" });
                var snapshot = await host.InvokeAsync(HostPeer.Local, "subscribe", "preview_session",
                    new() { ["session_id"] = "timetable" }, stop);
                var tabs = snapshot["content"]!["tabs"]!.AsArray();
                Assert.HasCount(2, tabs);
                Assert.IsNull(tabs[0]!["canvas"]);
                Assert.AreEqual(origin, (string?)tabs[1]!["url"]);
                await CheckFailedLoad(client, origin);
            }
            finally
            {
                if (!app.HasExited) app.Kill(entireProcessTree: true);
                await app.WaitForExitAsync(CancellationToken.None);
            }
        }
        finally
        {
            await timeout.CancelAsync();
            await server;
            profile.Delete(recursive: true);
        }
    }

    private static async Task CheckFailedLoad(ToolClient client, string origin)
    {
        using var closed = new Socket(AddressFamily.InterNetwork, SocketType.Stream, ProtocolType.Tcp);
        closed.Bind(new IPEndPoint(IPAddress.Loopback, 0));
        string url = $"http://{closed.LocalEndPoint}/closed";
        await client.Data("preview_navigate", new() { ["url"] = url });
        var failure = await client.Call("preview_wait_for", new() { ["selector"] = "#missing" });
        Assert.IsTrue((bool?)failure["isError"]);
        var status = await client.Data("preview_status");
        var reason = (string?)status["load_error"];
        Assert.IsFalse(string.IsNullOrWhiteSpace(reason), status.ToJsonString());
        Assert.Contains(reason, (string)failure["content"]![0]!["text"]!);
        Assert.AreEqual(false, (bool?)status["loading"]);
        Assert.AreEqual(url, (string?)status["url"]);
        await client.Data("preview_navigate", new() { ["url"] = origin });
        await CheckDocument(client, origin, null);
    }

    private static async Task CheckDocument(ToolClient client, string url, (int Width, int Height)? canvas)
    {
        var loaded = await client.Data("preview_wait_for", new() { ["selector"] = "#field", ["urlIncludes"] = url });
        Assert.IsTrue((bool?)loaded["matched"], loaded.ToJsonString());
        var status = await client.Data("preview_status");
        Assert.AreEqual(url, (string?)status["url"]);
        Assert.AreEqual("Preview test", (string?)status["title"]);
        Assert.IsNull(status["load_error"]);
        if (canvas is not { } size) return;
        Assert.AreEqual("fixed", (string?)status["canvas"]?["mode"]);
        Assert.AreEqual(size.Width, (int?)status["width"]);
        Assert.AreEqual(size.Height, (int?)status["height"]);
    }
}
#endif
