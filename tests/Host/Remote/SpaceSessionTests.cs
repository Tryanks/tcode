using System.Text;
using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SpaceSessionTests
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory("tcode-policies-");
    private readonly CancellationTokenSource timeout = new(TimeSpan.FromSeconds(40));
    private CancellationToken Cancel => timeout.Token;
    private string Folder(string name) => root.CreateSubdirectory(name).FullName;
    private HostRuntime host = null!;
    private RemoteClient tablet = null!;
    private RemoteClient phone = null!;
    private string space = "", project = "", machine = "", checkout = "";

    private async Task<JsonNode> Change(string type, JsonObject args)
    {
        if (type != "create") args["id"] = space;
        var action = Wire.Tag("spaces", Wire.Tag(type, args));
        return (await host.InvokeAsync(HostPeer.Local, "query", "hosting", new() { ["action"] = action }, Cancel))["content"]!;
    }

    private Task<JsonNode> Grant(JsonObject policy) => Change("set_policy", new() { ["policy"] = policy.DeepClone() });
    private Task<RemoteConnection> Open(RemoteClient device) => device.ConnectAsync(machine, Cancel);

    [TestInitialize]
    public async Task Pair()
    {
        host = await ApplicationHost.OpenAsync(Folder("server"),
            options: new(Port: 0, RemoteEnabled: true, Advertise: false, Traverse: []));
        await host.OnHostAsync(() =>
        {
            var agent = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            host.Settings["computer_use"] = new JsonObject { ["enabled"] = true };
            host.Settings["providers"] = new JsonObject
            {
                ["claude"] = new JsonObject
                {
                    ["binary_path"] = agent, ["home_path"] = Folder("claude"), ["custom_models"] = new JsonArray("local")
                },
                ["codex"] = new JsonObject
                {
                    ["binary_path"] = agent, ["home_path"] = Folder("codex"), ["custom_models"] = new JsonArray("local", "other")
                }
            };
            host.Settings["profiles"] = new JsonObject
            {
                ["office"] = new JsonObject
                {
                    ["kind"] = "codex", ["display_name"] = "Office", ["custom_models"] = new JsonArray("local")
                }
            };
        });
        checkout = Folder("Notebook");
        project = (string)(await host.InvokeAsync(HostPeer.Local, "command", "create_project", new() { ["root"] = checkout }, Cancel))["content"]!;
        space = (await Change("create", new() { ["name"] = "Team" })).AsObject().Required("created_space_id");
        var state = await Change("set_projects", new() { ["project_ids"] = new JsonArray(project) });
        var link = (string)state["spaces"]![0]!["link"]!;
        tablet = new RemoteClient(Folder("tablet"), "Tablet");
        phone = new RemoteClient(Folder("phone"), "Phone");
        machine = (await tablet.PairAsync(link, "127.0.0.1", Cancel)).Required("host_id");
        await phone.PairAsync(link, "127.0.0.1", Cancel);
    }

    [TestCleanup]
    public async Task Close()
    {
        foreach (var reader in readers.Values) reader.Dispose();
        if (tablet != null) await tablet.DisposeAsync();
        if (phone != null) await phone.DisposeAsync();
        if (host != null) await host.DisposeAsync();
        timeout.Dispose();
        TemporaryCheckout.Delete(root);
    }

    private int next;
    private readonly Dictionary<RemoteConnection, StreamReader> readers = [];
    private async Task<JsonNode?> Call(RemoteConnection device, string type, JsonObject args, string? error = null, string kind = "command")
    {
        int id = ++next;
        var call = Wire.Tag(type, args);
        var payload = kind == "subscribe" ? new JsonObject { ["topic"] = call } : call;
        var line = new JsonObject { ["id"] = id, ["payload"] = Wire.Tag(kind, payload) };
        await device.Output.WriteAsync(Encoding.UTF8.GetBytes(line.ToJsonString() + "\n"), Cancel);
        await device.Output.FlushAsync(Cancel);
        if (!readers.TryGetValue(device, out var reader))
            readers[device] = reader = new StreamReader(device.Input, leaveOpen: true);
        while (await reader.ReadLineAsync(Cancel) is { } text)
        {
            var reply = JsonNode.Parse(text)!["content"]!;
            if ((int?)reply["request_id"] == id)
            {
                Assert.IsNull(error, type);
                return reply["event"]?["content"];
            }
            if ((int?)reply["id"] != id) continue;
            var result = reply["result"]!;
            Assert.AreEqual(error, (string?)result["Err"]?["code"], $"{type}: {result}");
            return result["Ok"]?["content"];
        }
        throw new EndOfStreamException(type);
    }

    private async Task<string> Draft(RemoteConnection device) =>
        (string)(await Call(device, "start_draft", new() { ["project_id"] = project, ["cwd"] = checkout }))!;

    private async Task ExpectClosed(RemoteConnection link)
    {
        string? line;
        try { line = await readers[link].ReadLineAsync(Cancel); }
        catch (IOException) { return; }
        Assert.IsNull(line);
    }

    private async Task Wait(string id, Func<SessionState, bool> ready)
    {
        using var wait = CancellationTokenSource.CreateLinkedTokenSource(Cancel);
        wait.CancelAfter(TimeSpan.FromSeconds(10));
        while (!await host.OnHostAsync(() => ready(host.Sessions[id])))
        {
            if (wait.IsCancellationRequested)
                Assert.Fail(await host.OnHostAsync(() => host.Sessions[id].Status + " " + string.Join(",",host.Sessions[id].Records.TakeLast(3))));
            await Task.Delay(20, Cancel);
        }
    }

    private static JsonObject Accounts(params string[] ids)
    {
        var policy = SpacePolicy.New();
        policy["agents"] = Wire.Tag("only", new JsonArray(ids.Select(id => new JsonObject
        {
            ["profile_id"] = id, ["models"] = Wire.Tag("only", new JsonArray("local"))
        }).ToArray()));
        return policy;
    }

    [TestMethod]
    public async Task AnUploadCanBePreviewedAndSentFromItsOwnSharedDraft()
    {
        await Grant(Accounts("claude"));
        await using var author = await Open(tablet);
        await using var reader = await Open(phone);
        var id = await Draft(author);
        var other = await Draft(reader);
        const string bytes = "dHJhaW4=";
        var path = (string)(await Call(author, "begin_upload", new()
        {
            ["session_id"] = id, ["name"] = "itinerary.txt", ["size"] = 5
        }, kind: "query"))!;
        try
        {
            await Call(author, "write_upload", new()
            {
                ["session_id"] = id, ["path"] = path, ["offset"] = 0, ["bytes"] = bytes
            }, kind: "query");
            JsonObject Send(string thread) => new()
            {
                ["session_id"] = thread, ["text"] = "Hold open", ["attachment_paths"] = new JsonArray(path)
            };
            JsonObject Read() => new() { ["path"] = path, ["max_bytes"] = 10 };
            await Call(reader, "read_file_bytes", Read(), "out_of_scope", "query");
            await Call(reader, "send_turn", Send(other), "upload_refused");
            Assert.AreEqual(bytes, (string?)await Call(author, "read_file_bytes", Read(), kind: "query"));
            await Call(author, "send_turn", Send(id));
            await Wait(id, s => s.Records.Any(r => (string?)r["event"]?["type"] == "turn_started"));
            Assert.AreEqual(bytes, (string?)await Call(reader, "read_file_bytes", Read(), kind: "query"));
            await Call(author, "interrupt", new() { ["session_id"] = id });
        }
        finally
        {
            await host.InvokeAsync(HostPeer.Local, "query", "discard_upload",
                new() { ["session_id"] = id, ["path"] = path }, Cancel);
        }
    }

    [TestMethod]
    public async Task RevokingTheActiveAccountInterruptsItEvenWhenTheNextAccountUsesTheSameModel()
    {
        await Grant(Accounts("codex", "office"));
        await using var device = await Open(tablet);
        var id = await Draft(device);
        await Call(device, "send_turn", new() { ["session_id"] = id, ["text"] = "Hold open" });
        await Wait(id, s => s.Records.Any(x => (string?)x["event"]?["type"] == "turn_started"));
        await Call(device, "set_active_model", new()
        {
            ["session_id"] = id, ["provider"] = "codex", ["profile_id"] = "office", ["model"] = "local"
        });
        await Grant(Accounts("office"));
        Assert.IsFalse(await host.OnHostAsync(() => host.Remote!.AllowsTurn(host.Sessions[id], space)));
        await Wait(id, s => s.Records.Any(x => (string?)x["event"]?["type"] == "turn_completed"));
        await using var next = await Open(phone);
        await Call(next, "set_active_model", new() { ["session_id"] = id, ["provider"] = "codex", ["model"] = "local" }, "space_policy");
        await Call(next, "force_terminate", new() { ["session_id"] = id });
        Assert.IsTrue(await host.OnHostAsync(() => host.Remote!.AllowsTurn(host.Sessions[id], space)));
    }

    [TestMethod]
    public async Task SharedDiffRequiresNoRemoteGrantAndTerminalActionsRemainBoundToTheDraft()
    {
        var git = new GitProcess(checkout, Cancel);
        await git.ReadAsync("init", "--quiet", "--initial-branch=main");
        await git.ReadAsync("-c", "user.name=Tester", "-c", "user.email=tests@example.invalid", "-c", "commit.gpgsign=false",
            "commit", "--quiet", "--allow-empty", "-m", "First");
        await File.WriteAllTextAsync(Path.Join(checkout, "notes.txt"), "Review the itinerary", Cancel);
        var policy = Accounts("codex");
        await Grant(policy);
        await using var first = await Open(tablet);
        var id = await Draft(first);
        await Call(first, "set_draft_text", new() { ["session_id"] = id, ["text"] = "A chat" });
        var other = await Draft(first);
        var diff = await Call(first, "load_git_diff", new() { ["cwd"] = checkout, ["scope"] = "working_tree" }, kind: "query");
        Assert.IsNull(diff!["error"], diff.ToJsonString());
        StringAssert.Contains(diff.ToJsonString(), "Review the itinerary");
        await Call(first, "run_git_action", new() { ["session_id"] = id, ["action"] = "push" }, "space_policy");
        await Call(first, "pull_request", new() { ["session_id"] = id }, "space_policy", "query");
        await Call(first, "new_terminal", new() { ["session_id"] = id }, "space_policy");
        policy["terminals"] = true;
        await Grant(policy);
        await using var owner = await Open(tablet);
        await using var guest = await Open(phone);
        await Call(owner, "new_terminal", new() { ["session_id"] = id });
        await Wait(id, s => (long?)s.Status["active_terminal_id"] > 0);
        var tab = await host.OnHostAsync(() => (long)host.Sessions[id].Status["active_terminal_id"]!);
        await Call(owner, "close_terminal", new() { ["session_id"] = other, ["terminal_id"] = tab }, "out_of_scope");
        await Call(guest, "terminal", new() { ["terminal_id"] = tab }, "out_of_scope", "subscribe");
        var frame = await Call(owner, "terminal", new() { ["terminal_id"] = tab }, kind: "subscribe");
        Assert.IsNotNull(frame);
        var marker = Path.Join(checkout, "from-shell.txt");
        await Call(owner, "terminal_input", new() { ["terminal_id"] = tab,
            ["bytes"] = Convert.ToBase64String(Encoding.UTF8.GetBytes("echo notebook > from-shell.txt\r")) });
        while (!File.Exists(marker)) await Task.Delay(20, Cancel);
        policy["terminals"] = false;
        await Grant(policy);
        await using var restricted = await Open(tablet);
        await Call(restricted, "terminal", new() { ["terminal_id"] = tab }, "space_policy", "subscribe");
    }

    [TestMethod]
    public async Task AGroupMemberRequiresAdmissionAndAViewDowngradeDoesNotAffectSpaceGuests()
    {
        async Task<JsonObject> Host(HostRuntime server, JsonObject action) =>
            (await server.InvokeAsync(HostPeer.Local, "query", "hosting", new() { ["action"] = action }, Cancel))["content"]!.AsObject();
        Task<JsonObject> Group(string operation, JsonNode value) => Host(host, Wire.Tag("group", Wire.Tag(operation, value)));
        await using var studio = await ApplicationHost.OpenAsync(Folder("studio"),
            options: new(Port: 0, Name: "Studio", RemoteEnabled: true, Advertise: false, Traverse: []));
        await Host(studio, Wire.Tag("group", Wire.Tag("create", new JsonObject { ["name"] = "Office" })));
        var state = await Group("join", new JsonObject
        {
            ["link"] = (await Host(studio, Wire.Tag("new_invitation"))).Required("invite"), ["address"] = "127.0.0.1"
        });
        Assert.AreEqual(true, (bool?)state["group"]?["accept_threads"]);
        Assert.AreEqual(false, (bool?)state["group"]?["accept_projects"]);
        await Host(host, Wire.Tag("set_enabled", false));
        await using var reader = new RemoteClient(Folder("reader"), "Reader");
        await reader.PairAsync((await Host(studio, Wire.Tag("new_invitation"))).Required("invite"), "127.0.0.1", Cancel);
        do
        {
            state = await Host(host, Wire.Tag("state"));
            if (state["group"]!["declined"]!.AsArray().Count > 0) break;
            await Task.Delay(30, Cancel);
        } while (true);
        var guest = (string)state["group"]!["declined"]!.AsArray().Single()!["id"]!;
        await Host(host, Wire.Tag("set_enabled", true));
        var refusal = await Assert.ThrowsAsync<IOException>(() => Open(reader));
        Assert.AreEqual("AuthenticationRejected", refusal.Message);
        await Group("admit", guest);
        await Grant(Accounts("codex"));
        await using var member = await Open(phone);
        var id = await Draft(member);
        await Call(member, "send_turn", new() { ["session_id"] = id, ["text"] = "Public outline" });
        await Wait(id, s => s.Records.Any(x => (string?)x["event"]?["type"] == "turn_started"));
        await using var operatorLink = await Open(reader);
        await Call(operatorLink, "rename_session", new() { ["session_id"] = id, ["title"] = "Review" });
        await Group("set_accept_projects", true);
        state = await Group("set_device_access", "view");
        await ExpectClosed(operatorLink);
        Assert.AreEqual(false, (bool?)state["group"]?["accept_threads"]);
        Assert.AreEqual(false, (bool?)state["group"]?["accept_projects"]);
        await using var viewer = await Open(reader);
        var scope = await Call(viewer, "scope", new(), kind: "subscribe");
        Assert.AreEqual(true, (bool?)scope?["view_only"]);
        var history = await Call(viewer, "session_history_page", new() { ["session_id"] = id }, kind: "query");
        StringAssert.Contains(history!.ToJsonString(), "Public outline");
        await Call(viewer, "rename_session", new() { ["session_id"] = id, ["title"] = "Edited" }, "view_only");
        await Call(viewer, "terminal", new() { ["terminal_id"] = 1 }, "out_of_scope", "subscribe");
        await Call(viewer, "begin_upload", new() { ["session_id"] = id }, "out_of_scope", "query");
        await Call(viewer, "hosting", new() { ["action"] = Wire.Tag("state") }, "out_of_scope", "query");
        await Group("set_device_access", "none");
        await ExpectClosed(viewer);
        var closed = await Assert.ThrowsAsync<IOException>(() => Open(reader));
        Assert.AreEqual("AccessClosed", closed.Message);
        await Call(member, "rename_session", new() { ["session_id"] = id, ["title"] = "Finished" });
        await using var current = await Open(tablet);
        Assert.AreEqual("space", (string?)(await Call(current, "scope", new(), kind: "subscribe"))?["scope"]?["type"]);
    }

    [TestMethod]
    public async Task PlanReviewSurvivesSpaceEditsWhileEachToolFollowsItsOwnSwitch()
    {
        var policy = Accounts("claude");
        policy["approval"] = "reviewed_only";
        await Grant(policy);
        await using var author = await Open(phone);
        var id = await Draft(author);
        await Call(author, "send_turn", new() { ["session_id"] = id, ["text"] = "Plan an outline" });
        await Wait(id, s => s.Status["pending_approvals"] is JsonArray { Count: 1 });
        var endpoints = await host.OnHostAsync(() => host.Sessions[id].ActiveLaunch!.Servers!.ToDictionary(s => s.Name));
        async Task Tools(bool preview, bool computer, bool review)
        {
            foreach (var (name, enabled) in new[] { (McpServer.Preview, preview), (McpServer.ComputerUse, computer), (McpServer.PullRequests, review) })
            {
                using var client = new ToolClient(endpoints[name]);
                using var result = await client.Post("tools/list");
                Assert.AreEqual(enabled ? 200 : 403, (int)result.StatusCode, name);
            }
        }
        await Tools(false, false, false);
        policy["preview"] = true;
        await Grant(policy);
        await Tools(true, false, false);
        policy["preview"] = false;
        policy["computer_use"] = true;
        await Grant(policy);
        await Tools(false, true, false);
        policy["computer_use"] = false;
        policy["git_remote"] = true;
        await Grant(policy);
        await Tools(false, false, true);
        await using var reviewer = await Open(tablet);
        var plan = await host.OnHostAsync(() => host.Sessions[id].Status["pending_approvals"]!.AsArray().Single()!.DeepClone());
        Assert.AreEqual("plan", (string?)plan["kind"]?["kind"]);
        await Call(reviewer, "respond_approval", new()
        {
            ["session_id"] = id, ["request_id"] = (string?)plan["id"], ["decision"] = new JsonObject { ["option"] = "allow" }
        });
        await Wait(id, s => s.Records.Any(x => (string?)x["event"]?["type"] == "turn_completed"));
        CollectionAssert.AreEqual(new[] { "allow" }, File.ReadAllLines(Path.Join(checkout, "approval.log")));
    }

    [TestMethod]
    public async Task AQueuedTurnWaitsForTheGrantAndRetainsItsSecondAuthor()
    {
        string first;
        await using (var device = await Open(tablet))
        {
            first = await Draft(device);
            await Call(device, "send_turn", new() { ["session_id"] = first, ["text"] = "Not yet" }, "space_policy");
        }
        var policy = Accounts("codex");
        policy["approval"] = "reviewed_only";
        await Grant(policy);
        await using (var a = await Open(tablet))
        await using (var b = await Open(phone))
        {
            Assert.AreEqual(first, await Draft(a));
            Assert.AreEqual("local", await host.OnHostAsync(() => (string?)host.Sessions[first].Meta["model"]));
            var second = await Draft(b);
            Assert.AreNotEqual(first, second);
            await Call(b, "set_draft_text", new() { ["session_id"] = second, ["text"] = "Private notes" });
            await Call(a, "set_draft_text", new() { ["session_id"] = second, ["text"] = "Other notes" }, "out_of_scope");
            await Call(a, "set_active_model", new() { ["session_id"] = first, ["provider"] = "codex", ["model"] = "other" }, "space_policy");
            await Call(a, "set_active_option", new() { ["session_id"] = first, ["id"] = "permissions", ["value"] = "ask" }, "space_policy");
            await Call(a, "send_turn", new() { ["session_id"] = first, ["text"] = "Hold open" });
            await Wait(first, s => s.Records.Any(x => (string?)x["event"]?["type"] == "turn_started"));
            await Call(b, "send_turn", new() { ["session_id"] = first, ["text"] = "Check the notebook" });
            await Grant(SpacePolicy.New());
        }
        await Wait(first, s => s.Records.Any(x => (string?)x["event"]?["type"] == "turn_completed"));
        await host.OnHostAsync(() =>
        {
            var queued = host.Sessions[first].Extras["queue"]!.AsArray().Single()!;
            Assert.AreEqual("Check the notebook", (string?)queued["text"]);
            Assert.AreEqual("Phone", (string?)queued["author"]?["name"]);
        });
        await Grant(policy);
        await Wait(first, s => s.Records.Count(x => (string?)x["event"]?["type"] == "turn_completed") == 2);
        CollectionAssert.AreEqual(new[] { "Hold open", "Check the notebook" }, File.ReadAllLines(Path.Join(checkout, "turns.log")));
        CollectionAssert.AreEqual(new[] { "decline" }, File.ReadAllLines(Path.Join(checkout, "approval.log")));
        await host.OnHostAsync(() =>
        {
            var users = host.Sessions[first].Records.Where(x => (string?)x["event"]?["content"]?["kind"] == "user_message");
            CollectionAssert.AreEqual(new[] { "Tablet", "Phone" }, users.Select(x => (string?)x["author"]?["name"]).ToArray());
        });
        await using var resumed = await Open(phone);
        var hits = await Call(resumed, "search_session_content", new() { ["query"] = "notebook", ["limit"] = 1 }, kind: "query");
        Assert.AreEqual(first, (string?)hits!["hits"]![0]!["session_id"]);
    }
}
