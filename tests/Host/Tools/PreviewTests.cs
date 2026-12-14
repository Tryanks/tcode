using System.Text.Json.Nodes;
using System.Threading.Channels;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.ToolProfile;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class PreviewTests
{
    private static JsonObject Session => new() { ["session_id"] = "a" };

    private static JsonObject Show(HostPeer peer, bool takeOver = false)
        => new() { ["session_id"] = "a", ["client_id"] = peer.Id, ["take_over"] = takeOver };

    private static JsonObject Reply(long id, JsonNode value) => new()
    {
        ["request_id"] = id,
        ["response"] = new JsonObject { ["Ok"] = new JsonObject { ["Json"] = value } }
    };

    private static Task<JsonObject> Invoke(ToolProfile profile, string tool, JsonObject? args = null,
        CancellationToken cancel = default) => profile.Host.OnHostAsync(() =>
            profile.Browser.InvokeAsync(profile.Host.Session("a"), tool, args ?? new(), cancel));

    private static async Task<ChannelReader<JsonObject>> Connect(ToolProfile profile, HostPeer peer)
    {
        var subscription = new JsonObject
        {
            ["client"] = new JsonObject { ["id"] = peer.Id, ["name"] = peer.Id, ["on_host"] = true }
        };
        var events = await profile.Listen("preview", subscription, peer);
        await profile.Snapshot("preview", subscription, peer);
        return events;
    }

    private static async Task<long> Request(ToolProfile profile, ChannelReader<JsonObject> events, string operation)
    {
        var request = await profile.Next(events, e => Text(e["type"]) == "preview_request");
        Assert.AreEqual(operation, Variant(request["content"]?["request"]).Name);
        return Number(request["content"]?["request_id"]);
    }

    [TestMethod]
    public async Task RendererMoveTransfersTabsAndCancelsInFlightRequest()
    {
        await using var profile = new ToolProfile();
        profile.Add();
        await profile.Host.StartAsync();
        await Rejected("preview_unavailable", () => Invoke(profile, "preview_status"));
        var first = await Connect(profile, profile.First);
        var second = await Connect(profile, profile.Second);
        var call = Invoke(profile, "preview_open");
        var opening = await Request(profile, first, "Open");
        await Rejected("out_of_scope", () => profile.Command("preview_reply", Reply(opening, "other"), profile.Second));
        var report = Show(profile.First);
        report["tabs"] = new JsonArray(new JsonObject
        {
            ["url"] = "http://localhost:3000", ["canvas"] = new JsonArray(1200, 900)
        });
        await profile.Command("report_preview_tabs", report);
        await profile.Command("show_preview_here", Show(profile.Second), profile.Second);
        var snapshot = await profile.Snapshot("preview_session", Session);
        Assert.AreEqual(profile.First.Id, Text(snapshot["content"]?["renderer"]?["id"]));
        await profile.Command("show_preview_here", Show(profile.Second, true), profile.Second);
        await Rejected("preview_unavailable", () => call);
        var cancel = await profile.Next(first, e => Text(e["type"]) == "preview_request_cancelled");
        Assert.AreEqual(opening, Number(cancel["content"]?["request_id"]));
        var moved = await profile.Next(second, e => Text(e["type"]) == "preview_rendering_replaced");
        Assert.IsTrue(JsonNode.DeepEquals(report["tabs"], moved["content"]?[0]?["tabs"]));
        Assert.IsFalse(Flag(moved["content"]?[0]?["renderer"]?["on_host"]));
        await profile.Command("preview_reply", Reply(opening, "late"));
        var pending = Invoke(profile, "preview_status");
        await Request(profile, second, "Status");
        await profile.Host.OnHostAsync(() => profile.Host.Disconnect(profile.Second));
        await Rejected("preview_unavailable", () => pending);
        var status = Invoke(profile, "preview_status");
        await profile.Command("preview_reply", Reply(await Request(profile, first, "Status"), new JsonObject()));
        Assert.AreEqual(profile.First.Id, Text((await status)["Json"]?["renderedOn"]));
    }

    [TestMethod]
    public async Task McpCancellationRetiresOnlyTheRequestedPreviewAndImagesSurviveTheWire()
    {
        await using var profile = new ToolProfile();
        var caller = profile.Add();
        await profile.Host.StartAsync();
        var endpoints = await profile.Host.OnHostAsync(() => profile.Host.Tools!.AttachAsync(caller, default));
        using var client = new ToolClient(endpoints.Single(e => e.Name == McpServer.Preview));
        var renderer = await Connect(profile, profile.First);
        var pending = client.Call("preview_wait_for", new() { ["selector"] = "#ready" }, id: 5);
        var wait = await Request(profile, renderer, "WaitFor");
        var capture = client.Call("preview_screenshot", new() { ["fullPage"] = true }, id: 6);
        var image = await Request(profile, renderer, "Screenshot");
        using var response = await client.Post("notifications/cancelled", new() { ["requestId"] = 5 }, id: null);
        Assert.AreEqual(System.Net.HttpStatusCode.Accepted, response.StatusCode);
        var cancellation = await profile.Next(renderer, e => Text(e["type"]) == "preview_request_cancelled");
        Assert.AreEqual(wait, Number(cancellation["content"]?["request_id"]));
        Assert.IsTrue(Flag((await pending)["isError"]));
        const string png = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAQAAAC1HAwCAAAAC0lEQVR42mNk+A8AAQUBAScY42YAAAAASUVORK5CYII=";
        await profile.Command("preview_reply", new()
        {
            ["request_id"] = image, ["response"] = new JsonObject
            {
                ["Ok"] = new JsonObject { ["Image"] = new JsonObject { ["mime"] = "image/png", ["data_base64"] = png } }
            }
        });
        var block = Objects((await capture)["content"]).Single();
        Assert.AreEqual("image", Text(block["type"]));
        Assert.AreEqual("image/png", Text(block["mimeType"]));
        Assert.AreEqual(png, Text(block["data"]));
        var retry = client.Data("preview_status", id: 5);
        await profile.Command("preview_reply", Reply(await Request(profile, renderer, "Status"), new JsonObject()));
        Assert.AreEqual(profile.First.Id, Text((await retry)["renderedOn"]));
    }

    [TestMethod]
    public async Task InputAfterSnapshotRequestStaysVisibleAndRevokedOperationsAreCancelled()
    {
        await using var profile = new ToolProfile();
        profile.Add();
        await profile.Host.StartAsync();
        var renderer = await Connect(profile, profile.First);
        await profile.Command("show_preview_here", Show(profile.First));
        await profile.Command("report_preview_input", Show(profile.First));
        var pending = Invoke(profile, "preview_snapshot");
        var id = await Request(profile, renderer, "Snapshot");
        await profile.Command("report_preview_input", Show(profile.First));
        await profile.Command("preview_reply", Reply(id, "outline"));
        await pending;
        var status = Invoke(profile, "preview_status");
        await profile.Command("preview_reply", Reply(await Request(profile, renderer, "Status"), new JsonObject()));
        Assert.IsTrue(Flag((await status)["Json"]?["userActedSinceSnapshot"]));
        var next = Invoke(profile, "preview_snapshot");
        await profile.Command("preview_reply", Reply(await Request(profile, renderer, "Snapshot"), "updated"));
        await next;
        Assert.IsFalse(Flag((await profile.Snapshot("preview_session", Session))["content"]?["user_acted_since_snapshot"]));

        var evaluating = Invoke(profile, "preview_evaluate", new() { ["js"] = "1+2" });
        var running = await Request(profile, renderer, "Evaluate");
        await profile.Host.OnHostAsync(() =>
        {
            profile.Host.Settings["browser"] = new JsonObject { ["allow_evaluate"] = false };
            profile.Host.NotifySettingsChanged();
        });
        await Rejected("preview_unavailable", () => evaluating);
        var cancel = await profile.Next(renderer, e => Text(e["type"]) == "preview_request_cancelled");
        Assert.AreEqual(running, Number(cancel["content"]?["request_id"]));
        await Rejected("preview_unavailable", () => Invoke(profile, "preview_evaluate", new() { ["js"] = "1+2" }));
        using var interrupted = new CancellationTokenSource();
        var waiting = Invoke(profile, "preview_wait_for", new() { ["selector"] = ".loading" }, interrupted.Token);
        var wait = await Request(profile, renderer, "WaitFor");
        await interrupted.CancelAsync();
        await Assert.ThrowsAsync<OperationCanceledException>(() => waiting);
        cancel = await profile.Next(renderer, e => Text(e["type"]) == "preview_request_cancelled");
        Assert.AreEqual(wait, Number(cancel["content"]?["request_id"]));
    }

    [TestMethod]
    public void PreviewArgumentsTranslateToVersion38Payloads()
    {
        Assert.AreEqual(10, PreviewRequests.Presets.Count);
        foreach (var (name, dimensions) in PreviewRequests.Presets)
        {
            var resize = PreviewRequests.Build("preview_resize",
                new() { ["mode"] = "fixed", ["preset"] = name, ["orientation"] = "landscape" });
            Assert.AreEqual((long)dimensions.Height, Number(resize["Resize"]?["width"]));
            Assert.AreEqual((long)dimensions.Width, Number(resize["Resize"]?["height"]));
        }
        Assert.ThrowsExactly<ProtocolException>(() => PreviewRequests.Build("preview_resize",
            new() { ["mode"] = "fixed", ["preset"] = "iphone-se", ["width"] = 400 }));
        Assert.ThrowsExactly<ProtocolException>(() => PreviewRequests.Build("preview_screenshot",
            new() { ["ref"] = "e1", ["fullPage"] = true }));
        Assert.ThrowsExactly<ProtocolException>(() => PreviewRequests.Build("preview_click", new()));
        var wait = PreviewRequests.Build("preview_wait_for", new() { ["urlIncludes"] = "next" });
        Assert.AreEqual(15000L, Number(wait["WaitFor"]?["timeout_ms"]));
        Assert.AreEqual("next", Text(wait["WaitFor"]?["url_includes"]));
        var scroll = PreviewRequests.Build("preview_scroll", new() { ["deltaX"] = -1.5 });
        Assert.AreEqual(-1.5, (double)scroll["Scroll"]!["delta_x"]!);
    }

    [TestMethod]
    public async Task PreviewAndDevelopmentServerSubscriptionsRequireAccess()
    {
        await using var profile = new ToolProfile();
        profile.Add();
        await profile.Host.StartAsync();
        var denied = new HostPeer("space", SpaceId: "team", ProjectIds: new HashSet<string> { "project" });
        await Rejected("out_of_scope", () => Connect(profile, denied));
        await Rejected("out_of_scope", () => profile.Snapshot("preview_session", Session, denied));
        await Rejected("out_of_scope", () => profile.Snapshot("dev_servers", Session, denied));
        var snapshot = await profile.Snapshot("dev_servers", Session);
        Assert.AreEqual("dev_servers_replaced", Text(snapshot["type"]));
        var servers = Objects(snapshot["content"]).ToArray();
        Assert.AreEqual(servers.Length, servers.DistinctBy(s => Number(s["port"])).Count());
        Assert.IsFalse(servers.Any(s => Number(s["pid"]) == Environment.ProcessId));
    }
}
