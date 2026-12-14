using Microsoft.VisualStudio.TestTools.UnitTesting;
using System.Text.Json.Nodes;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ControlSessionTests
{
    [TestMethod]
    public async Task ChildModesFollowThePersistedOrchestratePolicy()
    {
        await using var f = new SessionFixture();
        var lead = f.Add("lead");
        lead.Extras["queue_held"] = true;
        await f.Host.StartAsync();
        foreach (var (mode, expected) in new[]
        {
            ("manual", "ask"), ("orchestrator", "ask"), ("auto", "auto_review"), ("always_allow", "full_access")
        })
        {
            var selected = await f.Host.OnHostAsync(async () =>
            {
                f.Host.Settings["orchestrate"] = new JsonObject { ["child_approval"] = mode };
                var child = await f.Sessions.StartAgentThreadAsync(lead, HostPeer.Local, new()
                {
                    ["provider"] = "codex", ["request_id"] = mode, ["message"] = "Inspect notes", ["subagent"] = true
                }, default);
                var permissions = child.Meta["option_selections"]!.AsArray().Single(option => (string?)option?["id"] == "permissions");
                return (string?)permissions?["value"];
            });
            Assert.AreEqual(expected, selected, mode);
        }
    }

    [TestMethod]
    public async Task ChildWorktreesRespectTheDefaultAndExplicitLocalSelection()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var host = repo.Host;
        var lead = repo.Session;
        lead.Meta["provider"] = "codex";
        lead.Meta["title"] = "Lead";
        lead.Extras["queue_held"] = true;
        host.Settings["orchestrate"] = Data("""{"child_worktrees":true}""");
        var sessions = new SessionModule(Path.Combine(repo.Home.FullName, "scratch"));
        host.Register(sessions);
        await host.StartAsync();
        Task<SessionState> Start(string? workspace) => host.OnHostAsync(() =>
            sessions.StartAgentThreadAsync(lead, HostPeer.Local, new()
            {
                ["provider"] = "codex", ["request_id"] = workspace ?? "default", ["message"] = "Inspect files",
                ["subagent"] = true, ["workspace"] = workspace
            }, default));
        var isolated = await Start(null);
        Assert.AreNotEqual(repo.Root, isolated.Cwd);
        Assert.AreEqual(Path.GetFullPath((await repo.Git("rev-parse", "--show-toplevel")).TrimEnd()), (string?)isolated.Meta["worktree"]?["root_project_path"]);
        Assert.AreEqual("initial\n", await File.ReadAllTextAsync(Path.Combine(isolated.Cwd, "file.txt")));
        var local = await Start("local");
        Assert.AreEqual(repo.Root, local.Cwd);
        Assert.IsNull(local.Meta["worktree"]);
        await host.InvokeAsync(HostPeer.Local, "command", "delete_session",
            new() { ["session_id"] = isolated.Id, ["remove_worktree"] = true });
        Assert.IsTrue(File.Exists(repo.FilePath("file.txt")));
    }

    [TestMethod]
    public async Task SelfSettlementRequiresConsentAndAuditsOnlyTheActiveGrant()
    {
        await using var f = new SessionFixture();
        var thread = f.Add("working");
        f.Host.Register(new ToolsModule());
        await f.Host.StartAsync();
        var endpoints = await f.Host.OnHostAsync(() => f.Host.Tools!.AttachAsync(thread, default));
        using var client = new ToolClient(endpoints.Single(server => server.Name == McpServer.Control));
        const string consent = "Settle this thread when it finishes";
        var args = new JsonObject { ["when"] = "end_of_turn", ["consent_quote"] = "" };
        var refused = await client.Call("settle_self", args);
        Assert.AreEqual(true, (bool?)refused["isError"]);
        Assert.IsNull(thread.Meta["self_settle"]);

        args["consent_quote"] = consent;
        Task Start(string id) => f.Host.OnHostAsync(() =>
            f.Sessions.Receive(thread, new(AgentKind.TurnStarted, new() { ["turn_id"] = id })));
        Task End(string id) => f.Host.OnHostAsync(() => f.Sessions.Receive(thread, new(AgentKind.TurnCompleted,
            new() { ["turn_id"] = id, ["status"] = "completed", ["usage"] = null })));
        await Start("revoked");
        Assert.AreEqual("armed", (await client.Data("settle_self", args)).Required("status"));
        await f.Command("revoke_self_settle", thread.Id);
        await End("revoked");
        Assert.IsNull(thread.Meta["settled_at"]);

        await Start("withdrawn");
        await client.Data("settle_self", args);
        await f.Command("schedule_turn", thread.Id, """{"text":"follow up","due":{"after_secs":480},"attachment_paths":[]}""");
        Assert.IsNull(thread.Meta["self_settle"]);
        await f.Command("drop_queued", thread.Id, """{"id":1}""");
        await End("withdrawn");
        Assert.IsNull(thread.Meta["settled_at"]);

        await Start("active");
        await client.Data("settle_self", args);
        Assert.AreEqual(consent, (string?)(await f.Topic("session_status", thread.Id))["control"]?["self_settle"]?["consent_quote"]);
        Assert.IsNull(thread.Meta["settled_at"]);
        await End("active");
        Assert.IsNotNull(thread.Meta["settled_at"]);
        Assert.IsNull(thread.Meta["self_settle"]);
        var audit = thread.Records.Select(row => row["event"]!).Single(e => (string?)e["action"] == "settled_itself");
        Assert.AreEqual(consent, (string?)audit["detail"]);
        Assert.AreEqual(thread.Id, (string?)audit["actor_thread_id"]);
        Assert.AreEqual("settled_itself", (string?)f.Host.Extras["control_activity"]?[0]?["action"]?["action"]);
    }

    [TestMethod]
    public async Task StartRequestsAreIdempotentAndConstrainedByTheCollaboration()
    {
        await using var f = new SessionFixture();
        var lead = f.Add("lead");
        lead.Extras["queue_held"] = true;
        f.Host.Settings["collaborations"] = JsonNode.Parse("""
            [{"id":"delivery","name":"Delivery","lead":{"provider":"codex","model":"review"},
              "members":[{"id":"a","provider":"codex","model":"build","efforts":["high"]}]}]
            """);
        await f.Host.StartAsync();
        await f.Command("set_active_collaboration", "lead", """{"collaboration_id":"delivery"}""");
        Assert.AreEqual("review", (string?)lead.Meta["model"]);
        Task<SessionState> Start(JsonObject request, HostPeer? peer = null) => f.Host.OnHostAsync(() =>
            f.Sessions.StartAgentThreadAsync(lead, peer ?? HostPeer.Local, request, default));
        var input = Data("""
            {"provider":"codex","model":"build","request_id":"request","message":"Publish status","subagent":true,"workspace":"local","cwd":"."}
            """);
        var invalid = (JsonObject)input.DeepClone();
        invalid["model"] = "other";
        var refused = await Assert.ThrowsAsync<ProtocolException>(() => Start(invalid));
        Assert.AreEqual("refused", refused.Code);
        invalid["model"] = "build";
        invalid["options"] = Data("""{"reasoningEffort":"low"}""");
        await Assert.ThrowsAsync<ProtocolException>(() => Start(invalid));
        invalid["options"] = Data("""{"permissionMode":"acceptEdits"}""");
        await Assert.ThrowsAsync<ProtocolException>(() => Start(invalid));
        var starts = await Task.WhenAll(Start(input), Start(input));
        var child = starts[0];
        Assert.AreSame(child, starts[1]);
        Assert.AreEqual(2, f.Host.Sessions.Count);
        Assert.AreEqual("lead", (string?)child.Meta["parent_session_id"]);
        Assert.AreEqual("request", (string?)child.Meta["started_by"]?["request_id"]);
        var options = child.Meta["option_selections"]!.AsArray();
        Assert.AreEqual("high", (string?)options.Single(o => (string?)o?["id"] == "reasoningEffort")?["value"]);
        var outside = new HostPeer("viewer", "device", "foreign", new HashSet<string>());
        await Assert.ThrowsAsync<ProtocolException>(() => Start(input, outside));
        await f.WaitUntil(() => (string?)child.Meta["expectation"]?["state"] == "failed");
        Assert.AreEqual("provider_start_failed", (string?)child.Records.Single()["event"]?["type"]);
        Assert.AreSame(child, await Start(input));
        Assert.AreEqual(1, lead.Extras["queue"]!.AsArray().Count);
        await f.Command("cancel_agent", child.Id);
        Assert.IsNotNull(child.Meta["cancelled_at"]);
        Assert.IsNull(child.Meta["expectation"]);
        Assert.IsEmpty(child.Extras["queue"]!.AsArray());
    }

    [TestMethod]
    public async Task ResearchDraftUsesTheSelectedLeadAndOnlyNewerCompatibleTemplates()
    {
        await using var f = new SessionFixture();
        var cache = Path.Combine(f.Host.DataDirectory, "collaboration-templates.json");
        await File.WriteAllTextAsync(cache, """{"version":1,"updatedAt":"9999-01-01","lead":"Review work","roles":[{"name":"Tests","mandate":"test"}]}""");
        await f.Host.StartAsync();
        var templates = await f.Query("collaboration_templates");
        Assert.AreEqual("Review work", templates.Required("lead"));
        var setup = Data("""{"model":{"provider":"codex","model":"target"},"lead":{"provider":"claude_code","model":"lead"}}""");
        var research = (await f.Command("research_model", setup)).Required("content");
        var session = f.Host.Session(research);
        Assert.AreEqual(f.Scratch, Path.GetDirectoryName(session.Cwd));
        Assert.AreEqual("lead", (string?)session.Meta["model"]);
        Assert.AreEqual("target", (string?)session.Meta["guide_for"]?["model"]);
        Assert.IsNull(session.Meta["collaboration_id"]);
        Assert.IsEmpty(session.Records);
        await f.Host.OnHostAsync(() => { f.Host.Settings["control"] = Data("""{"enabled":false}"""); });
        var disabled = await Assert.ThrowsAsync<ProtocolException>(() => f.Command("research_model", setup));
        Assert.AreEqual("collaboration_needs_control", disabled.Code);
        Assert.AreEqual(1, f.Host.Sessions.Count);
    }

    [TestMethod]
    public async Task AgentAttachmentsStayUnderAnOwnedThreadDirectory()
    {
        await using var f = new SessionFixture();
        var session = f.Add("sender");
        await f.Host.StartAsync();
        var dir = Directory.CreateDirectory(Path.Combine(f.Host.DataDirectory, "attachments", session.Id));
        var file = Path.Combine(dir.FullName, "hello.txt");
        await File.WriteAllTextAsync(file, "test");
        var peer = new HostPeer("viewer", "device", "sharing", new HashSet<string> { f.ProjectId });
        Task<JsonArray> Read(string path, HostPeer viewer) => f.Host.OnHostAsync(() =>
            f.Sessions.ReadAgentAttachmentsAsync(viewer, new JsonArray(path), default));
        var bytes = await Read(file, peer);
        Assert.AreEqual(file, (string?)bytes[0]?["source_path"]);
        Assert.AreEqual("dGVzdA==", (string?)bytes[0]?["data_base64"]);
        var privatePeer = peer with { ProjectIds = new HashSet<string>() };
        await Assert.ThrowsAsync<ProtocolException>(() => Read(file, privatePeer));
        await Assert.ThrowsAsync<ProtocolException>(() => Read(Path.Combine(f.Project, "hello.txt"), HostPeer.Local));
        await Assert.ThrowsAsync<ProtocolException>(() => Read(Path.Combine(f.Host.DataDirectory, "attachments", "gone", "test.txt"), HostPeer.Local));
    }

    [TestMethod]
    public async Task OnlyTheCurrentTurnCanMoveItselfWhileRunning()
    {
        await using var f = new SessionFixture();
        var thread = f.Add("busy", "pi");
        Directory.CreateDirectory(Path.Combine(f.Project, "src"));
        await f.Host.StartAsync();
        await f.Host.OnHostAsync(() => f.Sessions.Receive(thread, new(AgentKind.TurnStarted, Data("""{"turn_id":"move-me"}"""))));
        Task Move(string cwd, bool own) => f.Host.OnHostAsync(() => f.Sessions.MoveAgentThreadAsync(thread,
            HostPeer.Local, f.ProjectId, cwd, own, default));
        var busy = await Assert.ThrowsAsync<ProtocolException>(() => Move("src", false));
        Assert.AreEqual("thread_busy", busy.Code);
        var outside = await Assert.ThrowsAsync<ProtocolException>(() => Move("..", true));
        Assert.AreEqual("cwd_outside_project", outside.Code);
        await Move("src", true);
        Assert.AreEqual(f.Project, (string?)thread.Meta["moved_from"]);
        Assert.AreEqual(Path.Combine(f.Project, "src"), thread.Cwd);
        Assert.IsTrue(f.Sessions.Timeline(thread).Running);
        await f.Host.OnHostAsync(() => f.Sessions.Receive(thread, new(AgentKind.TurnCompleted,
            Data("""{"turn_id":"move-me","status":"completed"}"""))));
        Assert.IsFalse(f.Sessions.Timeline(thread).Running);
    }

    [TestMethod]
    public async Task AnUnavailableAcpSelectionCannotCommitADraft()
    {
        await using var f = new SessionFixture();
        f.Host.Settings["acp_agents"] = Data("""{"codex-acp":{"enabled":true},"unavailable":{"enabled":false},"editor":{"enabled":true}}""");
        await f.Host.StartAsync();
        var draft = await f.Draft();
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("set_active_acp_agent", draft, """{"id":"unavailable"}"""));
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("set_active_acp_agent", draft, """{"id":"codex-acp"}"""));
        await f.Command("set_active_acp_agent", draft, """{"id":"editor"}""");
        var state = f.Host.Session(draft);
        Assert.AreEqual("acp", (string?)state.Meta["provider"]);
        await f.Host.OnHostAsync(() => { f.Host.Settings["acp_agents"]!["editor"]!["enabled"] = false; });
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("send_turn", draft, """{"text":"Blocked","attachment_paths":[]}"""));
        Assert.IsNotNull(state.Meta["draft_text"]);
        Assert.IsEmpty(state.Records);
    }

    [TestMethod]
    public async Task ARescheduledMessageWakesOnceWhenDueAndRetriesOnlyOnAnExplicitSend()
    {
        await using var f = new SessionFixture();
        var state = f.Add("scheduled");
        await f.Host.StartAsync();
        await f.Command("schedule_turn", state.Id, """{"text":"Later","attachment_paths":[],"due":{"after_secs":1}}""");
        var queued = state.Extras["queue"]![0]!;
        Assert.IsNotNull(queued["due"]);
        await f.WaitUntil(() => state.Records.Any(r => (string?)r["event"]?["type"] == "provider_start_failed"));
        Assert.IsNull(queued["due"]);
        Assert.AreEqual(1, state.Records.Count);
        Assert.AreEqual("Later", (string?)queued["text"]);
        await f.Command("send_turn", state.Id, """{"text":"Resume","attachment_paths":[]}""");
        await f.WaitUntil(() => state.Records.Count == 2);
        Assert.IsTrue(state.Records.All(r => (string?)r["event"]?["type"] == "provider_start_failed"));
        Assert.AreEqual(2, state.Extras["queue"]!.AsArray().Count);
    }
}
