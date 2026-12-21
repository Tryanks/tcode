using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

[TestClass]
public sealed partial class ControlTests
{
    private sealed class Connection(HostRuntime host)
    {
        private readonly HostRuntime registered = host.Register(new ToolsModule());

        public async Task<ToolClient> Open(SessionState caller)
        {
            var endpoints = await registered.OnHostAsync(() => registered.Tools!.AttachAsync(caller, registered.Stopping));
            return new(endpoints.Single(server => server.Name == McpServer.Control));
        }
    }

    [TestMethod]
    public async Task SearchAndReadAgreeOnAnchorsAndNeverIndexCommandOutput()
    {
        await using var profile = new SessionFixture();
        var root = profile.Add("root");
        var target = profile.Add("log");
        string marker = "sk-" + new string('z', 30);
        AddTurn(target, 1, "Find Bananas " + marker + " " + new string('語', 2400));
        target.Records.Add(new()
        {
            ["ts"] = Wire.Now, ["event"] = Data("""
                {"type":"item_completed","id":"c","content":{"kind":"command_execution","command":"build",
                    "output":"first\nprivate output\nlast\n","status":"completed","exit_code":0}}
                """)
        });
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(root);
        var self = await client.Data("get_thread", new() { ["thread_id"] = "self" });
        Assert.AreEqual(root.Id, Text(self["id"]));
        var search = await client.Data("search", new() { ["query"] = "bananas" });
        Assert.AreEqual(1L, Number(search["total"]));
        var hit = Objects(search["hits"]).Single();
        Assert.AreEqual("log#0", Text(hit["anchor"]));
        Assert.DoesNotContain(marker, search.ToJsonString());
        Assert.Contains("[redacted]", hit.Required("snippet"));
        var outline = await client.Data("outline", new() { ["thread_id"] = "log", ["level"] = "segments" });
        Assert.AreEqual(1, Objects(outline["turns"]).Count());
        Assert.DoesNotContain(marker, outline.ToJsonString());
        var read = await client.Data("read", new() { ["anchors"] = new JsonArray("log#0"), ["max_bytes"] = 1400 });
        var first = Objects(read["entries"]).Single();
        Assert.DoesNotContain(marker, first.Required("text"));
        Assert.Contains("begin quoted data", first.Required("text"));
        var cursor = first["truncated"]!.AsObject().Required("cursor");
        var rest = await client.Data("read", new() { ["cursor"] = cursor, ["max_bytes"] = 1400 });
        var next = Objects(rest["entries"]).Single();
        Assert.IsTrue(Number(next["truncated"]?["offset"]) > 0);
        Assert.DoesNotContain("�", next.Required("text"));
        var matches = await client.Data("search", new() { ["query"] = "private output" });
        Assert.AreEqual(0L, Number(matches["total"]));
        var output = await client.Data("search_in_item", new() { ["query"] = "PRIVATE OUTPUT", ["anchor"] = "log#5" });
        Assert.AreEqual(2L, Number(Objects(output["hits"]).Single()["line_no"]));
    }

    [TestMethod]
    public async Task OrganizationDryRunProtectsChangedThreadsAndRecordsOnlyAppliedEdits()
    {
        await using var profile = new SessionFixture();
        var caller = profile.Add("lead");
        var work = profile.Add("work");
        AddTurn(work, 1);
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(caller);
        var input = Data("""
            {"changes":[{"thread_id":"work","op":{"rename":{"title":"After"}},"expect":{"max_position":4}},
                        {"thread_id":"missing","op":"pin"}],"dry_run":true}
            """);
        var dry = await client.Data("update_threads", input);
        Assert.AreEqual("would_apply", Text(dry["results"]?[0]?["outcome"]));
        Assert.AreEqual("skipped", Text(dry["results"]?[1]?["outcome"]));
        Assert.AreEqual("Review work", Text(work.Meta["title"]));
        input["dry_run"] = false;
        var applied = await client.Data("update_threads", input);
        Assert.AreEqual("applied", Text(applied["results"]?[0]?["outcome"]));
        Assert.AreEqual("After", Text(work.Meta["title"]));
        var stale = await client.Data("update_threads", input);
        Assert.AreEqual("changed_since_preview", Text(stale["results"]?[0]?["reason"]));
        var log = await profile.Query("control_activity", """{"filter":{"action":"rename"}}""");
        var record = Objects(log["entries"]).Single();
        Assert.AreEqual("work", Text(record["target_thread_id"]));
        Assert.AreEqual("lead", Text(record["action"]?["actor_thread_id"]));
        var deletion = await client.Data("delete_threads", new() { ["thread_ids"] = new JsonArray("self") });
        Assert.AreEqual("skipped", Text(deletion["results"]?[0]?["outcome"]));
        Assert.IsTrue(profile.Host.Sessions.ContainsKey(caller.Id));
    }

    [TestMethod]
    public async Task ScheduledSendsAreIdempotentAndApprovalSettingsStayWithTheUser()
    {
        await using var profile = new SessionFixture();
        var lead = profile.Add("lead");
        var child = profile.Add("child");
        child.Meta["parent_session_id"] = lead.Id;
        child.Meta["expectation"] = new JsonObject { ["state"] = "reported" };
        profile.Host.Settings["profiles"] = Data("""{"office":{"env":[{"name":"TEAM","value":"private value"}]}}""");
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(lead);
        var scheduled = new JsonObject
        {
            ["thread_ids"] = new JsonArray("child", "absent"), ["request_id"] = "send-once", ["text"] = "Check notes",
            ["mode"] = new JsonObject { ["schedule"] = new JsonObject { ["at"] = Wire.Now / 1000 + 3600 } }
        };
        var first = await client.Data("send_message", scheduled);
        Assert.AreEqual("scheduled", Text(first["results"]?[0]?["reason"]), first.ToJsonString());
        Assert.AreEqual("skipped", Text(first["results"]?[1]?["outcome"]));
        Assert.IsTrue(JsonNode.DeepEquals(first, await client.Data("send_message", scheduled)));
        var detail = await client.Data("get_thread", new() { ["thread_id"] = child.Id });
        Assert.AreEqual(1L, Number(detail["queue"]?["scheduled"]));
        Assert.AreEqual("reported", Text(child.Meta["expectation"]?["state"]));
        var refused = await client.Data("control_thread", Data("""
            {"changes":[{"thread_id":"child","op":{"set_option":{"id":"permissions","value":"allow"}}}]}
            """));
        Assert.AreEqual("skipped", Text(refused["results"]?[0]?["outcome"]));
        var settings = await client.Data("get_settings", new() { ["keys"] = new JsonArray("profiles") });
        Assert.DoesNotContain("private value", settings.ToJsonString());
        Assert.Contains("TEAM", settings.ToJsonString());
        var deny = await client.Call("patch_settings", Data("""{"patch":{"type":"computer_use","content":{"enabled":true}}}"""));
        Assert.IsTrue(Flag(deny["isError"]));
        Assert.IsNull(profile.Host.Settings["computer_use"]);
        using var agent = await connection.Open(child);
        string report = "验证完成 🟢\nNo further steps.";
        await agent.Data("report_result", new() { ["text"] = "Initial draft" });
        var reply = await agent.Data("report_result", new() { ["text"] = report });
        Assert.AreEqual("turn_ends", Text(reply["delivered_when"]));
        Assert.AreEqual(report, Text(child.Extras["report_result"]));
        var offered = await client.Rpc("tools/list");
        Assert.IsFalse(Objects(offered["tools"]).Any(tool => Text(tool["name"]) == "report_result"));
    }

    [TestMethod]
    public async Task ApprovalOwnerChangesLiveAndResearchReplacesOnlyTheAssignedModelGuide()
    {
        await using var profile = new SessionFixture();
        profile.Host.Register(new PreferencesModule());
        var lead = profile.Add("lead");
        var child = profile.Add("child");
        child.Meta["parent_session_id"] = lead.Id;
        var researcher = profile.Add("researcher");
        researcher.Meta["guide_for"] = Data("""{"provider":"codex","profile_id":"work","model":"beta"}""");
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(lead);
        Task<JsonObject> Set(string key, JsonNode value) => profile.Command("patch_settings",
            new JsonObject { ["patch"] = Wire.Tag(key, value) });
        async Task<string> Refusal()
        {
            var response = await client.Call("respond_approval", new() { ["thread_id"] = child.Id, ["cancel"] = true });
            Assert.IsTrue(Flag(response["isError"]));
            return Objects(response["content"]).Single().Required("text");
        }
        await Set("orchestrate_child_approval", "manual");
        Assert.Contains("reserved for the user", await Refusal());
        await Set("orchestrate_child_approval", "orchestrator");
        Assert.Contains("no longer pending", await Refusal());

        await Set("model_guide", Data("""{"provider":"codex","model":"beta","text":"Unrelated"}"""));
        using var research = await connection.Open(researcher);
        foreach (string draft in new[] { "Initial guide", "  Revised guide  " })
        {
            var answer = await research.Data("set_model_guide", new() { ["guide"] = draft });
            Assert.AreEqual("beta", Text(answer["stored"]));
        }
        var snapshot = await profile.Topic("settings");
        var guides = Objects(snapshot["model_guides"]).ToArray();
        Assert.HasCount(2, guides);
        var saved = guides.Single(g => Text(g["profile_id"]) == "work");
        Assert.AreEqual("Revised guide", Text(saved["text"]));
        Assert.AreEqual(researcher.Id, Text(saved["thread_id"]));
        Assert.AreEqual("beta", Text(saved["model"]));
        Assert.IsTrue(Number(saved["researched_at"]) > 0);
        Assert.AreEqual("Unrelated", Text(guides.Single(g => g["profile_id"] == null)["text"]));
    }

    [TestMethod]
    public async Task OneShotWatchesFirePerTargetAndNeverWakeEachOtherInALoop()
    {
        await using var profile = new SessionFixture();
        var lead = profile.Add("lead");
        var one = profile.Add("one");
        var two = profile.Add("two");
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(lead);
        var args = Data("""{"thread_ids":["two","one","two","missing"],"events":["turn_completed","idle"],"request_id":"wake"}""");
        var watch = await client.Data("notify_when", args);
        Assert.AreEqual(2, Strings(watch["thread_ids"]).Count());
        Assert.AreEqual("missing", Text(watch["skipped"]?[0]?["target"]));
        await client.Data("notify_when", args);
        Assert.AreEqual(1, Objects(lead.Meta["control_watches"]).Count());
        await profile.Host.OnHostAsync(() =>
        {
            two.Extras["turn_woken_by_control"] = true;
            var complete = new AgentEvent(AgentKind.TurnCompleted, new() { ["status"] = "completed" });
            profile.Host.Append(two, complete);
            profile.Host.Append(one, complete);
        });
        await profile.WaitUntil(() => Strings(lead.Meta["control_watches"]?[0]?["thread_ids"]).Count() == 1);
        Assert.AreEqual(two.Id, Strings(lead.Meta["control_watches"]?[0]?["thread_ids"]).Single());
        var cancelled = await client.Data("cancel_notify", new() { ["ids"] = new JsonArray("wake", "other") });
        Assert.AreEqual("wake", Strings(cancelled["removed"]).Single());
        Assert.AreEqual("other", Strings(cancelled["unknown"]).Single());
        Assert.AreEqual(0, Objects(lead.Meta["control_watches"]).Count());
    }

    [TestMethod]
    public async Task ChildCreationAndProjectMoveHonorPolicyAndRetryIdentity()
    {
        await using var profile = new SessionFixture();
        var lead = profile.Add("lead");
        profile.Host.Settings["control"] = Data("""
            {"enabled":true,"agents":{"type":"only","content":[{"profile_id":"codex","models":{"type":"only","content":["model-a"]}}]}}
            """);
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(lead);
        var offered = await client.Data("list_providers");
        var allowed = Objects(offered["providers"]).Single();
        Assert.AreEqual("codex", Text(allowed["kind"]));
        var args = Data("""
            {"request_id":"one-child","title":"New","message":"Review the notes","provider":"codex","model":"other","subagent":true}
            """);
        Assert.IsTrue(Flag((await client.Call("start_thread", args))["isError"]));
        Assert.AreEqual(1, profile.Host.Sessions.Count);
        args["model"] = "model-a";
        var child = await client.Data("start_thread", args);
        Assert.IsTrue(Flag(child["created"]));
        var retry = await client.Data("start_thread", args);
        Assert.AreEqual(Text(child["thread_id"]), Text(retry["thread_id"]));
        Assert.IsFalse(Flag(retry["created"]));
        Assert.AreEqual(2, profile.Host.Sessions.Count);
        var folder = Directory.CreateDirectory(Path.Join(profile.Project, "linked")).FullName;
        Directory.CreateDirectory(Path.Join(folder, "child"));
        var project = await client.Data("create_project", new() { ["root"] = folder });
        Assert.IsTrue(Flag(project["created"]));
        var move = new JsonObject { ["thread_id"] = "self", ["project_id"] = project.Required("project_id"), ["cwd"] = ".." };
        Assert.IsTrue(Flag((await client.Call("move_thread", move))["isError"]));
        Assert.AreEqual(profile.ProjectId, lead.ProjectId);
        move["cwd"] = "child";
        var moved = await client.Data("move_thread", move);
        Assert.AreEqual(Path.Combine(folder, "child"), Text(moved["cwd"]));
        Assert.AreEqual(lead.Cwd, Text(moved["cwd"]));
        var list = await client.Data("list_projects");
        Assert.AreEqual(2, Objects(list["projects"]).Count());
    }

    [TestMethod]
    public async Task TheTerminalPanelAndControlShareLiveShellOwnership()
    {
        await using var profile = new SessionFixture();
        var lead = profile.Add("lead");
        var target = profile.Add("target");
        var connection = new Connection(profile.Host);
        await profile.Host.StartAsync();
        using var client = await connection.Open(lead);
        var created = await client.Data("terminal", new() { ["thread_id"] = target.Id, ["op"] = "open" });
        Assert.AreEqual("opening", Text(created["status"]));
        await profile.WaitUntil(() => target.Status["active_terminal_id"] != null);
        long id = Number(target.Status["active_terminal_id"]);
        var close = new JsonObject { ["op"] = new JsonObject { ["close"] = new JsonObject { ["terminal_id"] = id } },
            ["thread_id"] = lead.Id };
        Assert.IsTrue(Flag((await client.Call("terminal", close))["isError"]));
        string marker = "sk-" + new string('z', 30);
        var write = new JsonObject
        {
            ["op"] = new JsonObject
            {
                ["input"] = new JsonObject { ["terminal_id"] = id, ["text"] = $"echo MCP-SHELL {marker}\rexit 4\r" }
            },
            ["thread_id"] = target.Id
        };
        var result = await client.Data("terminal", write);
        Assert.AreEqual("written", Text(result["status"]));
        await profile.WaitUntil(() => Objects(target.Status["terminals"]).Any(t => Flag(t["exited"])));
        var screen = await client.Data("read_terminal", new() { ["terminal_id"] = id });
        Assert.Contains("quoted data", screen.Required("text"));
        Assert.Contains("MCP-SHELL", screen.Required("text"));
        Assert.DoesNotContain(marker, screen.Required("text"));
        Assert.IsTrue(Number(screen["redacted"]) >= 1);
        Assert.IsTrue(Flag(screen["exited"]));
        Assert.AreEqual(4L, Number(screen["exit_code"]));
        Assert.IsTrue(Flag((await client.Call("terminal", write))["isError"]));
        close["thread_id"] = target.Id;
        var closed = await client.Data("terminal", close);
        Assert.AreEqual("closed", Text(closed["status"]));
        Assert.IsTrue(Flag((await client.Call("read_terminal", new() { ["terminal_id"] = id }))["isError"]));
    }

    [TestMethod]
    public async Task ActiveSpaceFencesSiblingProjectsAndDeniesMachineAndTerminalControl()
    {
        await using var profile = new SessionFixture();
        var host = profile.Host;
        host.Settings = Data("""{"remote_hosting_enabled":true,"traverse":{"mode":"off"}}""");
        host.Register(new HistoryModule()).Register(new RemoteModule(port: 0, advertise: false));
        var caller = profile.Add("shared");
        var hidden = profile.Add("hidden");
        hidden.Meta["project_id"] = "private";
        host.Projects.Add("private", new JsonObject { ["root"] = profile.Project, ["name"] = "Private", ["id"] = "private" });
        caller.Meta["fork_origin"] = new JsonObject { ["thread_id"] = hidden.Id };
        var connection = new Connection(host);
        await host.StartAsync();
        async Task<JsonObject> Space(string action, JsonObject input)
        {
            var reply = await host.InvokeAsync(HostPeer.Local, "query", "hosting",
                new() { ["action"] = Wire.Tag("spaces", Wire.Tag(action, input)) });
            return reply["content"]!.AsObject();
        }
        var created = await Space("create", new() { ["name"] = "Shared" });
        string space = Objects(created["spaces"]).Single().Required("id");
        await Space("set_projects", new() { ["id"] = space, ["project_ids"] = new JsonArray(profile.ProjectId) });
        await host.OnHostAsync(() => caller.Extras["turn_space"] = space);
        using var client = await connection.Open(caller);
        using var other = await connection.Open(hidden);
        var projects = await client.Data("list_projects");
        Assert.AreEqual(profile.ProjectId, Text(Objects(projects["projects"]).Single()["id"]));
        var threads = await client.Data("list_threads", new() { ["scope"] = "host" });
        Assert.AreEqual(caller.Id, Text(Objects(threads["threads"]).Single()["id"]));
        var detail = await client.Data("get_thread", new() { ["thread_id"] = "self" });
        Assert.IsNull(detail["lineage"]?["forked_from"]);
        Assert.IsTrue(Flag((await client.Call("get_thread", new() { ["thread_id"] = hidden.Id }))["isError"]));
        Assert.IsTrue(Flag((await client.Call("get_settings"))["isError"]));
        Assert.IsTrue(Flag((await client.Call("terminal", new() { ["thread_id"] = "self", ["op"] = "open" }))["isError"]));
        var changes = Data("""{"changes":[{"thread_id":"hidden","op":{"rename":{"title":"Changed"}}}]}""");
        var result = await client.Data("update_threads", changes);
        Assert.AreEqual("skipped", Text(result["results"]?[0]?["outcome"]));
        Assert.AreEqual("Review hidden", Text(hidden.Meta["title"]));
        await Space("set_projects", new() { ["id"] = space, ["project_ids"] = new JsonArray() });
        using var denied = await client.Post("ping");
        Assert.AreEqual(System.Net.HttpStatusCode.Forbidden, denied.StatusCode);
        await other.Rpc("ping");
        await Space("set_projects", new() { ["id"] = space, ["project_ids"] = new JsonArray(profile.ProjectId) });
        await client.Rpc("ping");
        await host.OnHostAsync(() => host.Tools!.DetachAsync(caller.Id));
        using var ended = await client.Post("ping");
        Assert.AreEqual(System.Net.HttpStatusCode.Unauthorized, ended.StatusCode);
        Assert.AreEqual(hidden.Id, Text((await other.Data("get_thread", new() { ["thread_id"] = "self" }))["id"]));
    }

    [TestMethod]
    public async Task GroupedControlUsesMachineScopedChildIdentityAndCancelsWatchesOnBothHosts()
    {
        using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(30));
        static Connection Register(HostRuntime host, string name)
        {
            host.Settings = new JsonObject
            {
                ["remote_hosting_enabled"] = true, ["remote_host_name"] = name,
                ["traverse"] = new JsonObject { ["mode"] = "off" }
            };
            host.Register(new HistoryModule()).Register(new RemoteModule(port: 0, advertise: false));
            return new(host);
        }

        async Task<JsonObject> Hosting(HostRuntime host, JsonObject action)
        {
            var reply = await host.InvokeAsync(HostPeer.Local, "query", "hosting", new() { ["action"] = action }, deadline.Token);
            return reply["content"]!.AsObject();
        }

        await using var office = new SessionFixture();
        await using var lab = new SessionFixture();
        var lead = office.Add("lead");
        var hidden = lab.Add("private");
        var connection = Register(office.Host, "Office");
        Register(lab.Host, "Lab");
        await office.Host.StartAsync();
        await lab.Host.StartAsync();
        await Hosting(office.Host, Wire.Tag("group", Wire.Tag("create", new JsonObject { ["name"] = "Team" })));
        var invitation = await Hosting(office.Host, Wire.Tag("new_invitation"));
        await Hosting(lab.Host, Wire.Tag("group", Wire.Tag("join", new JsonObject
        {
            ["link"] = invitation.Required("invite"), ["address"] = "127.0.0.1"
        })));
        await Hosting(lab.Host, Wire.Tag("group", Wire.Tag("set_accept_threads", true)));
        using var client = await connection.Open(lead);
        var machines = await client.Data("list_machines");
        var remote = Objects(machines["machines"]).Single(m => !Flag(m["this_machine"]));
        Assert.IsTrue(Flag(remote["reachable"]));
        string machine = remote.Required("id");
        var projects = await client.Data("list_projects", new() { ["machine"] = machine });
        Assert.AreEqual(lab.ProjectId, Objects(projects["projects"]).Single().Required("id"));
        var args = new JsonObject
        {
            ["machine"] = machine, ["project_id"] = lab.ProjectId, ["provider"] = "codex", ["request_id"] = "new-lab",
            ["message"] = "Review the project", ["title"] = "Lab review", ["subagent"] = true
        };
        var started = await client.Data("start_thread_on_machine", args);
        string child = started.Required("thread_id");
        Assert.AreEqual($"tcode-thread://{child}@{machine}", Text(started["link"]));
        Assert.AreEqual(child, Objects(lead.Meta["remote_children"]).Single().Required("thread_id"));
        var again = await client.Data("start_thread_on_machine", args);
        Assert.AreEqual(child, Text(again["thread_id"]));
        Assert.IsFalse(Flag(again["created"]));
        var thread = new JsonObject { ["machine"] = machine, ["thread_id"] = child };
        Assert.AreEqual(child, Text((await client.Data("get_thread", thread))["id"]));
        thread["thread_id"] = hidden.Id;
        Assert.IsTrue(Flag((await client.Call("get_thread", thread))["isError"]));
        var watch = await client.Data("notify_when", new()
        {
            ["thread_ids"] = new JsonArray(child), ["events"] = new JsonArray("pr_changed"),
            ["machine"] = machine, ["request_id"] = "lab-watch"
        });
        Assert.AreEqual("lab-watch", Text(watch["id"]));
        Assert.AreEqual(machine, Text(lead.Meta["control_watches"]?[0]?["machine"]));
        Assert.AreEqual(lead.Id, Text(lab.Host.Session(child).Meta["remote_watches"]?[0]?["thread_id"]));
        var result = await client.Data("cancel_notify", new() { ["machine"] = machine, ["ids"] = new JsonArray("lab-watch") });
        Assert.AreEqual("lab-watch", Strings(result["removed"]).Single());
        Assert.AreEqual(0, Objects(lead.Meta["control_watches"]).Count());
        Assert.AreEqual(0, Objects(lab.Host.Session(child).Meta["remote_watches"]).Count());
        await Hosting(lab.Host, Wire.Tag("group", Wire.Tag("set_accept_threads", false)));
        Assert.IsTrue(Flag((await client.Call("list_projects", new() { ["machine"] = machine }))["isError"]));
    }

    [TestMethod]
    public async Task GitReadsAndSelectedCommitUseTheThreadsCheckoutAndReturnItsTranscript()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        repo.Session.Meta["provider"] = "codex";
        var connection = new Connection(repo.Host);
        await repo.Host.StartAsync();
        using var client = await connection.Open(repo.Session);
        await File.WriteAllTextAsync(repo.FilePath("file.txt"), "edited\n");
        await File.WriteAllTextAsync(repo.FilePath("extra.txt"), "exclude me\n");
        var facts = await client.Data("get_git", new() { ["thread_id"] = "self", ["what"] = "status" });
        Assert.IsTrue(Flag(facts["status"]?["has_working_tree_changes"]));
        var branches = await client.Data("get_git", new() { ["project_id"] = "project", ["what"] = "branches" });
        Assert.AreEqual("main", Text(branches["current_branch"]));
        var diff = await client.Data("get_git", new() { ["thread_id"] = "self", ["what"] = "diff" });
        Assert.Contains("+edited", diff.Required("diff"));
        var result = await client.Data("git", Data("""
            {"thread_id":"self","op":{"commit":{"included":["file.txt"],"message":"Chosen via Control"}}}
            """));
        Assert.AreEqual("applied", Text(result["outcome"]), result.ToJsonString());
        Assert.Contains("Chosen via Control", result.Required("output"));
        Assert.AreEqual("Chosen via Control", await repo.Git("log", "-1", "--format=%s"));
        Assert.AreEqual("?? extra.txt", await repo.Git("status", "--porcelain"));
    }
}
