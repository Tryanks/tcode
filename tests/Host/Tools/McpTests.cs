using System.Net;
using System.Net.Http.Headers;
using System.Text;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.ToolProfile;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

internal sealed class ToolClient(McpEndpoint endpoint) : IDisposable
{
    private readonly HttpClient http = new(new HttpClientHandler { UseProxy = false })
        { Timeout = TimeSpan.FromSeconds(15) };

    public async Task<HttpResponseMessage> Post(string method, JsonObject? parameters = null,
        long? id = 1, string? token = null, string? origin = null, string? path = null)
    {
        var body = new JsonObject { ["jsonrpc"] = "2.0", ["method"] = method, ["params"] = parameters?.DeepClone() ?? new JsonObject() };
        if (id is not null) body["id"] = id.Value;
        using var request = new HttpRequestMessage(HttpMethod.Post,
            path is null ? endpoint.Url : new Uri(endpoint.Url, path));
        request.Headers.Authorization = new AuthenticationHeaderValue("Bearer", token ?? endpoint.Bearer);
        request.Headers.Accept.ParseAdd("application/json, text/event-stream");
        if (origin is not null) request.Headers.Add("Origin", origin);
        request.Content = new StringContent(body.ToJsonString(), Encoding.UTF8, "application/json");
        return await http.SendAsync(request);
    }

    public async Task<JsonObject> Rpc(string method, JsonObject? parameters = null, long id = 1)
    {
        using var response = await Post(method, parameters, id);
        response.EnsureSuccessStatusCode();
        var payload = JsonNode.Parse(await response.Content.ReadAsStringAsync())!.AsObject();
        Assert.AreEqual("2.0", Text(payload["jsonrpc"]));
        Assert.AreEqual(id, Number(payload["id"]));
        Assert.IsNull(payload["error"], payload["error"]?.ToJsonString());
        return payload["result"]!.AsObject();
    }

    public Task<JsonObject> Call(string tool, JsonObject? arguments = null, long id = 1)
        => Rpc("tools/call", new() { ["name"] = tool, ["arguments"] = arguments?.DeepClone() ?? new JsonObject() }, id);

    public async Task<JsonObject> Data(string tool, JsonObject? arguments = null, long id = 1)
    {
        var result = await Call(tool, arguments, id);
        var block = Objects(result["content"]).Single();
        Assert.IsFalse(Flag(result["isError"]), Text(block["text"]));
        Assert.AreEqual("text", Text(block["type"]));
        return JsonNode.Parse(block.Required("text"))!.AsObject();
    }

    public void Dispose() => http.Dispose();
}

[TestClass]
public sealed class McpTests
{
    [TestMethod]
    public async Task ScopedMcpListenerNegotiatesAndRevokesTools()
    {
        await using var profile = new ToolProfile();
        var session = profile.Add();
        await profile.Host.StartAsync();
        var offer = McpOffer.For(profile.Host, session);
        await using var gateway = new McpGateway(profile.Host, async (caller, _, args, cancel) =>
            McpReply.Data(await StaticVisual.ShowAsync(profile.Host, caller, args, cancel)));
        var registered = await profile.Host.OnHostAsync(() => gateway.RegisterAsync(session,
            [offer.Servers.Single(s => s.Name == McpServer.Visualize)], default));
        var endpoint = registered.Single();
        Assert.AreEqual("127.0.0.1", endpoint.Url.Host);
        using var client = new ToolClient(endpoint);
        using var unauthorized = await client.Post("ping", token: "other");
        Assert.AreEqual(HttpStatusCode.Unauthorized, unauthorized.StatusCode);
        using var wrongServer = await client.Post("ping", path: "/preview");
        Assert.AreEqual(HttpStatusCode.Unauthorized, wrongServer.StatusCode);
        using var otherOrigin = await client.Post("ping", origin: "https://other.invalid");
        Assert.AreEqual(HttpStatusCode.Forbidden, otherOrigin.StatusCode);
        var hello = await client.Rpc("initialize", new() { ["protocolVersion"] = "2025-06-18" });
        Assert.AreEqual("2025-06-18", Text(hello["protocolVersion"]));
        Assert.AreEqual("tcode_visualize", Text(hello["serverInfo"]?["name"]));
        Assert.IsNotNull(hello["capabilities"]?["tools"]);
        using var notification = await client.Post("notifications/initialized", id: null);
        Assert.AreEqual(HttpStatusCode.Accepted, notification.StatusCode);
        var tools = await client.Rpc("tools/list");
        var visual = Objects(tools["tools"]).Single();
        Assert.AreEqual("visualize", Text(visual["name"]));
        Assert.AreEqual("title", Strings(visual["inputSchema"]?["required"]).Single());
        var result = await client.Data("visualize", new()
        {
            ["title"] = "  Daily totals  ", ["html"] = "<svg></svg><ScRiPt src='missing'></ScRiPt>", ["path"] = "ignored"
        });
        Assert.IsTrue(Flag(result["rendered"]));
        Assert.AreEqual("Daily totals", Text(result["title"]));
        Assert.IsNotNull(result["note"]);
        Assert.IsFalse(result.ContainsKey("html"));
        Assert.IsTrue(Flag((await client.Call("visualize", new() { ["html"] = "x" }))["isError"]));
        await profile.Host.OnHostAsync(() =>
        {
            profile.Host.Settings["visualize"] = new JsonObject { ["enabled"] = false };
            profile.Host.NotifySettingsChanged();
        });
        using var suspended = await client.Post("ping");
        Assert.AreEqual(HttpStatusCode.Forbidden, suspended.StatusCode);
        await profile.Host.OnHostAsync(() => gateway.Revoke(session.Id));
        using var gone = await client.Post("ping");
        Assert.AreEqual(HttpStatusCode.Unauthorized, gone.StatusCode);
    }

    [TestMethod]
    public async Task VisualFilesAreBoundedUtf8AndInlineWins()
    {
        await using var profile = new ToolProfile();
        var session = profile.Add();
        await profile.Host.StartAsync();
        var file = Path.Combine(profile.Root, "chart.html");
        Task<JsonObject> Render(string? inline = null) =>
            profile.Host.OnHostAsync(() => StaticVisual.ShowAsync(profile.Host, session,
                new() { ["title"] = "Example", ["html"] = inline, ["path"] = file }, default));
        await File.WriteAllTextAsync(file, "<p>private</p><scriptable>none</scriptable>");
        var result = await Render(" ");
        Assert.IsTrue(Flag(result["rendered"]));
        Assert.IsNull(result["note"]);
        Assert.DoesNotContain("private", result.ToJsonString());
        await File.WriteAllBytesAsync(file, [0xff, 0xff]);
        await Rejected("invalid_argument", () => Render());
        await File.WriteAllBytesAsync(file, new byte[StaticVisual.Limit + 1]);
        await Rejected("too_large", () => Render());
        Assert.IsTrue(Flag((await Render("<strong>inline</strong>"))["rendered"]));
        await Rejected("too_large", () => Render(new string('界', StaticVisual.Limit / 3 + 1)));
    }

    [TestMethod]
    public async Task RoleProviderAndSettingsShapeTheRegisteredAndDisclosedTools()
    {
        await using var profile = new ToolProfile();
        var codex = profile.Add();
        var pi = profile.Add("pi", provider: "pi");
        pi.Meta["parent_session_id"] = codex.Id;
        pi.Meta["guide_for"] = new JsonObject();
        profile.Host.Settings["computer_use"] = new JsonObject { ["enabled"] = true };
        profile.Host.Settings["source_control"] = new JsonObject
        {
            ["hosts"] = new JsonObject { ["git.example"] = new JsonObject { ["kind"] = "gitlab" } }
        };
        var native = McpOffer.For(profile.Host, codex);
        Assert.IsFalse(native.Servers.Any(s => s.Name == McpServer.ComputerUse));
        var normal = native.Servers.Single(s => s.Name == McpServer.Control);
        Assert.IsFalse(normal.Tools.Any(t => t.Name is "report_result" or "set_model_guide" or "list_machines"));
        Assert.IsNull(normal.Tools.First(t => t.Name == "get_thread").Input["properties"]?["machine"]);
        Assert.IsTrue(Objects(native.Disclosure(true, null, false)!["instructions"])
            .Any(i => Text(i["channel"]) == "developer_instructions"));
        var offer = McpOffer.For(profile.Host, pi);
        Assert.AreEqual(5, offer.Servers.Count);
        var names = offer.Servers.SelectMany(s => s.Tools).Select(t => t.Name).ToHashSet();
        Assert.AreEqual(59, names.Count);
        Assert.IsTrue(names.Contains("report_result") && names.Contains("set_model_guide"));
        var launch = offer.Instructions("brief")!;
        Assert.Contains("glab", launch);
        Assert.Contains("brief<mcp_server_instructions>", launch);
        var shown = offer.Disclosure(true, "brief", true)!;
        Assert.AreEqual(names.Count, shown["tools"]!.AsArray().Count);
        Assert.AreEqual(7, shown["instructions"]!.AsArray().Count);
        Assert.AreEqual(0, offer.Disclosure(false, "brief", true)!["instructions"]!.AsArray().Count);
        Assert.IsTrue(offer.Servers.SelectMany(s => s.Tools)
            .Any(t => t.Name == "list_thread_pull_requests" && t.Description.Contains("GitHub or GitLab")));
        var report = McpControl.Tools.Single(t => t.Name == "control_thread");
        var request = JsonNode.Parse("""{"changes":[{"thread_id":"self","op":{"set_model":{"model":"o4"}}}]}""")!.AsObject();
        report.Validate(request);
        request["changes"]![0]!["op"] = new JsonObject { ["set_model"] = new JsonObject() };
        Assert.ThrowsExactly<ProtocolException>(() => report.Validate(request));
    }
}
