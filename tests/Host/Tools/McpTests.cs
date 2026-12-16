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
    public async Task WrappedVisualCallsAppearOnceEvenWhenDirectEventsArriveLate()
    {
        await using var profile = new ToolProfile();
        var host = profile.Host;
        var session = profile.Add(provider: "open_code");
        await host.StartAsync();
        var endpoints = await host.OnHostAsync(() => host.Tools!.AttachAsync(session, default));
        using var client = new ToolClient(endpoints.Single(e => e.Name == "tcode_visualize"));
        var input = new JsonObject { ["title"] = "Transit", ["html"] = "<p>Gate 5</p>" };
        Task Emit(AgentKind kind, string id, string name) => host.OnHostAsync(() => host.Append(session,
            new AgentEvent(kind, new JsonObject
            {
                ["id"] = id, ["content"] = new JsonObject
                {
                    ["kind"] = "tool_call", ["name"] = name,
                    ["input"] = name == "execute" ? new JsonObject() : input.DeepClone(),
                    ["status"] = kind == AgentKind.ItemStarted ? "in_progress" : "completed"
                }
            })));
        Task<JsonObject> Render() => client.Data("visualize", (JsonObject)input.DeepClone());
        SessionTimeline History() => SessionTimeline.Fold(session.Records);
        await Emit(AgentKind.ItemStarted, "task", "execute");
        var receipt = await Render();
        Assert.IsTrue(Flag(receipt["rendered"]));
        Assert.IsFalse(receipt.ContainsKey("html"));
        await Emit(AgentKind.ItemCompleted, "task", "execute");
        var wrapped = History().Entries.Single(entry => entry.Id != "task");
        Assert.AreEqual("tcode_visualize/visualize", Text(wrapped.Content["name"]));
        Assert.AreEqual("<p>Gate 5</p>", Text(wrapped.Content["input"]?["html"]));
        await Emit(AgentKind.ItemStarted, "direct", "mcp__tcode_visualize__visualize");
        int count = session.Records.Count;
        await Render();
        Assert.AreEqual(count, session.Records.Count);
        await Emit(AgentKind.ItemCompleted, "direct", "mcp__tcode_visualize__visualize");
        Assert.AreEqual(3, History().Entries.Count);
        input["title"] = "Another departure";
        await Render();
        await Emit(AgentKind.ItemCompleted, "late", "tcode_visualize/visualize");
        Assert.AreEqual(4, History().Entries.Count);
        Assert.AreEqual("late", History().Entries.Last().Id);
        input["title"] = "Platform";
        await host.OnHostAsync(() => host.Append(session, new AgentEvent(AgentKind.ItemStarted, new JsonObject
        {
            ["id"] = "partial", ["content"] = new JsonObject
            {
                ["kind"] = "tool_call", ["name"] = "tcode_visualize/visualize", ["status"] = "in_progress", ["input"] = new JsonObject()
            }
        })));
        await Render();
        await Emit(AgentKind.ItemUpdated, "partial", "tcode_visualize/visualize");
        await Emit(AgentKind.ItemCompleted, "partial", "tcode_visualize/visualize");
        Assert.AreEqual(5, History().Entries.Count);
        Assert.AreEqual("partial", History().Entries.Last().Id);
        Assert.IsTrue(Flag((await client.Call("visualize", new() { ["title"] = " ", ["html"] = "No" }))["isError"]));
        Assert.AreEqual(5, History().Entries.Count);
    }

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
    public async Task WhichToolListsTheHarnessRequestedIsSpecificToTheRunningThreadAndLaunch()
    {
        await using var profile = new ToolProfile();
        var session = profile.Add("journey");
        var other = profile.Add("review");
        var host = profile.Host;
        await host.StartAsync();
        Task<IReadOnlyList<McpEndpoint>> Register(SessionState target) =>
            host.OnHostAsync(() => host.Tools!.AttachAsync(target, default));
        Task<bool> Seen(SessionState target, string name) => host.OnHostAsync(() =>
            (bool)Objects(target.Status["injected_tools"]!["servers"]).Single(row => Text(row["name"]) == name)["listing_requested"]!);
        var launch = await Register(session);
        await Register(other);
        using var client = new ToolClient(launch.Single(server => server.Name == McpServer.Control));
        await client.Rpc("initialize");
        Assert.IsFalse(await Seen(session, McpServer.Control));
        await client.Rpc("tools/list");
        Assert.IsTrue(await Seen(session, McpServer.Control));
        Assert.IsFalse(await Seen(session, McpServer.Preview));
        Assert.IsFalse(await Seen(other, McpServer.Control));
        await Register(session);
        Assert.IsFalse(await Seen(session, McpServer.Control));
    }

    [TestMethod]
    public async Task RejectedAttachmentRevokesOnlyThatLaunchAndAReplacementGetsFreshEndpoints()
    {
        await using var profile = new ToolProfile();
        var first = profile.Add("first", provider: "pi");
        var second = profile.Add("second");
        var host = profile.Host;
        host.Settings["computer_use"] = new JsonObject { ["enabled"] = true };
        await host.StartAsync();
        Task<IReadOnlyList<McpEndpoint>> Register(SessionState session) =>
            host.OnHostAsync(() => host.Tools!.AttachAsync(session, default));
        var initial = await Register(first);
        var other = await Register(second);
        Assert.HasCount(5, initial);
        Assert.HasCount(4, other);
        var endpoints = initial.Concat(other).ToArray();
        Assert.AreEqual(1, endpoints.Select(server => server.Url.Authority).Distinct().Count());
        Assert.AreEqual(endpoints.Length, endpoints.Select(server => server.Bearer).Distinct().Count());
        var disclosure = first.Status["injected_tools"]!;
        Assert.IsTrue(Flag(disclosure["attached"]));
        foreach (var server in initial)
        {
            var listed = Objects(disclosure["servers"]).Single(row => Text(row["name"]) == server.Name);
            using var rpc = new ToolClient(server);
            var tools = Objects((await rpc.Rpc("tools/list"))["tools"]).ToArray();
            Assert.AreEqual(Number(listed["tools"]), tools.LongLength);
        }
        await host.OnHostAsync(() =>
        {
            first.Extras["mcp_servers_attached"] = false;
            host.Tools!.RefreshDisclosure(first);
        });
        Assert.IsFalse(Flag(first.Status["injected_tools"]?["attached"]));
        Assert.IsEmpty(Objects(first.Status["injected_tools"]?["instructions"]));
        using var peer = new ToolClient(other.Single(server => server.Name == McpServer.Control));
        await peer.Rpc("ping");
        var replacement = await Register(first);
        Assert.IsTrue(Flag(first.Status["injected_tools"]?["attached"]));
        foreach (var obsolete in initial)
        {
            using var stale = new ToolClient(obsolete);
            using var response = await stale.Post("ping");
            Assert.AreEqual(HttpStatusCode.Unauthorized, response.StatusCode);
            using var active = new ToolClient(replacement.Single(server => server.Name == obsolete.Name));
            await active.Rpc("ping");
        }
        await peer.Rpc("ping");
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
        var projected = SessionTimeline.Fold(session.Records).Entries.Single().Content;
        Assert.AreEqual(file, Text(projected["input"]?["path"]));
        Assert.IsNull(projected["input"]?["html"]);
        Assert.DoesNotContain("private", projected.ToJsonString());
        await File.WriteAllBytesAsync(file, [0xff, 0xff]);
        await Rejected("invalid_argument", () => Render());
        await File.WriteAllBytesAsync(file, new byte[StaticVisual.Limit + 1]);
        await Rejected("too_large", () => Render());
        Assert.IsTrue(Flag((await Render("<strong>inline</strong>"))["rendered"]));
        await Rejected("too_large", () => Render(new string('界', StaticVisual.Limit / 3 + 1)));
        var inline = SessionTimeline.Fold(session.Records).Entries;
        Assert.HasCount(2, inline);
        Assert.IsNull(inline[^1].Content["input"]?["path"]);
    }

    [TestMethod]
    public async Task ThreadReviewToolsShareStoredStacksAndWatchesWithControlOffline()
    {
        await using var repo = new TemporaryCheckout();
        repo.Host.Register(new ToolsModule());
        repo.Session.Meta["provider"] = "codex";
        var endpoints = await repo.Host.OnHostAsync(() => repo.Host.Tools!.AttachAsync(repo.Session, default));
        using var client = new ToolClient(endpoints.Single(e => e.Name == McpServer.PullRequests));
        using var control = new ToolClient(endpoints.Single(e => e.Name == McpServer.Control));
        Assert.AreEqual(5, Objects((await client.Rpc("tools/list"))["tools"]).Count());
        JsonObject Url(int number) => new() { ["url"] = $"https://github.com/Example/Project/pull/{number}" };
        var second = new JsonObject { ["host"] = "github.com", ["repository"] = "example/project", ["number"] = 2 };
        Assert.IsFalse(Flag((await client.Data("link_pull_request", Url(1)))["alreadyLinked"]));
        Assert.IsFalse(Flag((await client.Data("link_pull_request", second))["alreadyLinked"]));
        Assert.IsTrue(Flag((await client.Data("link_pull_request", Url(2)))["alreadyLinked"]));
        var key = new PullKey("github.com", "example/project", 1);
        await repo.Host.OnHostAsync(() =>
        {
            var first = PullRequestLinks.Find(repo.Session, key)!;
            first["snapshot"] = new JsonObject
            {
                ["state"] = "open", ["title"] = "Base layer", ["head_branch"] = "foundation",
                ["base_branch"] = "main", ["checks"] = new JsonArray(new JsonObject { ["name"] = "build" })
            };
            first["stack"] = new JsonObject
            {
                ["status"] = "native", ["stack"] = new JsonObject
                {
                    ["id"] = "native-stack", ["number"] = 3, ["base"] = "main",
                    ["layers"] = new JsonArray(new JsonObject { ["number"] = 1 }, new JsonObject { ["number"] = 2 })
                }
            };
        });
        var listing = await client.Data("list_thread_pull_requests");
        Assert.AreEqual("native", Text(listing["chains"]?[0]?["kind"]));
        Assert.AreEqual("agent", Text(listing["pullRequests"]?[0]?["source"]));
        Assert.AreEqual("foundation", Text(listing["pullRequests"]?[0]?["headBranch"]));
        Assert.AreEqual(2L, Number(listing["pullRequests"]?[1]?["stack"]?["position"]));
        var cached = await control.Data("get_pull_request", new() { ["thread_id"] = "self", ["key"] = "example/project#1" });
        Assert.AreEqual("build", Text(cached["pull_request"]?["snapshot"]?["checks"]?[0]?["name"]));
        Assert.IsTrue(Flag((await client.Data("unlink_pull_request", second))["wasLinked"]));
        Assert.IsFalse(await repo.Host.OnHostAsync(() => PullRequestLinks.Add(repo.Session, key with { Number = 2 },
            "https://github.com/example/project/pull/2", "stack", false)));
        Assert.AreEqual(1, Objects((await client.Data("list_thread_pull_requests"))["pullRequests"]).Count());
        Assert.IsFalse(Flag((await client.Data("link_pull_request", Url(2)))["alreadyLinked"]));
        Assert.IsTrue(Flag((await client.Data("watch_pull_request", Url(1)))["watching"]));
        await repo.Command("set_pull_request_watches_paused", new() { ["paused"] = true });
        var stopped = await client.Data("unwatch_pull_request", Url(1));
        Assert.IsTrue(Flag(stopped["paused"]) && Flag(stopped["wasWatching"]) && !Flag(stopped["watching"]));
        Assert.AreEqual(2, Objects((await client.Data("list_thread_pull_requests"))["pullRequests"]).Count());
        await repo.Host.OnHostAsync(() => repo.Session.Meta["parent_session_id"] = "lead");
        Assert.IsTrue(Flag((await client.Call("watch_pull_request", Url(1)))["isError"]));
    }

    [TestMethod]
    public async Task ControlReadsPublicPreferencesAndCanOnlyApplyDisplayChanges()
    {
        await using var profile = new ToolProfile();
        var session = profile.Add();
        profile.Host.Register(new PreferencesModule());
        profile.Host.Settings["profiles"] = JsonNode.Parse("""
            {"development":{"name":"Work","env":[{"key":"FIRST","value":"private-value"},["SECOND","other-value"]]}}
            """);
        profile.Host.Settings["future_setting"] = "future-value";
        await profile.Host.StartAsync();
        var endpoints = await profile.Host.OnHostAsync(() => profile.Host.Tools!.AttachAsync(session, default));
        using var client = new ToolClient(endpoints.Single(e => e.Name == McpServer.Control));
        var answer = await client.Data("get_settings");
        Assert.IsNotNull(answer["settings"]?["orchestrate"]);
        var settings = answer["settings"]!.ToJsonString();
        Assert.Contains("FIRST", settings);
        Assert.Contains("SECOND", settings);
        foreach (var secret in new[] { "private-value", "other-value", "future-value" }) Assert.DoesNotContain(secret, settings);
        Assert.IsTrue(Flag((await client.Call("get_settings", new() { ["keys"] = new JsonArray("future_setting") }))["isError"]));
        Assert.IsTrue(Flag((await client.Call("patch_settings", new() { ["patch"] = Wire.Tag("remote_hosting_enabled", true) }))["isError"]));
        Assert.AreEqual("theme_mode", Text((await client.Data("patch_settings",
            new() { ["patch"] = Wire.Tag("theme_mode", "dark") }))["applied"]));
        var snapshot = (await profile.Snapshot("settings", new()))["content"];
        Assert.AreEqual("dark", Text(snapshot?["theme_mode"]));
        Assert.IsFalse(Flag(snapshot?["remote_hosting_enabled"]));
        Assert.AreEqual("private-value", Text(snapshot?["profiles"]?["development"]?["env"]?[0]?["value"]));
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
