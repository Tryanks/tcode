using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class MachineDeliveryTests
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory("tcode-machine-");
    private readonly CancellationTokenSource deadline = new(TimeSpan.FromSeconds(100));
    private CancellationToken Cancel => deadline.Token;
    private HostRuntime office = null!, studio = null!;
    private string project = "", machine = "", lead = "";
    private ToolClient client = null!;

    private Task<JsonObject> Command(HostRuntime host, string name, JsonObject args) =>
        host.InvokeAsync(HostPeer.Local, "command", name, args, Cancel);

    private Task<JsonObject> Toggle(HostRuntime host, string name, bool enabled) =>
        Command(host, "patch_settings", new() { ["patch"] = Wire.Tag(name, enabled) });

    private async Task<JsonObject> Hosting(HostRuntime host, JsonObject action) =>
        (await host.InvokeAsync(HostPeer.Local, "query", "hosting", new() { ["action"] = action }, Cancel))["content"]!.AsObject();

    private async Task<HostRuntime> Start(string name)
    {
        var server = await ApplicationHost.OpenAsync(root.CreateSubdirectory(name).FullName,
            options: new(Port: 0, Name: name, Advertise: false, Traverse: []));
        await server.OnHostAsync(() =>
        {
            var path = Path.Join(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            server.Settings["providers"] = new JsonObject
            {
                ["codex"] = new JsonObject
                {
                    ["binary_path"] = path, ["home_path"] = root.CreateSubdirectory(name + "-codex").FullName,
                    ["custom_models"] = new JsonArray("local")
                }
            };
        });
        await Toggle(server, "remote_hosting_enabled", true);
        return server;
    }

    private async Task<string> Project(HostRuntime host, string name) =>
        (await Command(host, "create_project", new() { ["root"] = root.CreateSubdirectory(name).FullName })).Required("content");

    private async Task Until(HostRuntime host, Func<bool> check, string reason)
    {
        while (!await host.OnHostAsync(check))
        {
            if (Cancel.IsCancellationRequested) Assert.Fail(reason);
            await Task.Delay(50);
        }
    }

    private async Task<ToolClient> Control(HostRuntime host, string thread)
    {
        await Until(host, () => host.Session(thread).ActiveLaunch?.Servers is { Count: > 0 }, "Attach Control");
        return new(await host.OnHostAsync(() => host.Session(thread).ActiveLaunch!.Servers!.Single(e => e.Name == McpServer.Control)));
    }

    private static bool HasEvent(SessionState state, string type) => state.Records.Any(x => (string?)x["event"]?["type"] == type);

    private IEnumerable<string> Messages() => office.Session(lead).Records.Select(x => x["event"]!).Where(e =>
        (string?)e["type"] is "item_completed" or "steer_requested").Select(e =>
        (string?)(e["content"] as JsonObject)?["text"] ?? (string?)e["text"] ?? "");

    [TestInitialize]
    public async Task Join()
    {
        office = await Start("Office");
        studio = await Start("Studio");
        await Hosting(office, Wire.Tag("group", Wire.Tag("create", new JsonObject { ["name"] = "Team" })));
        var invite = await Hosting(office, Wire.Tag("new_invitation"));
        var joined = await Hosting(studio, Wire.Tag("group", Wire.Tag("join", new JsonObject
        {
            ["link"] = invite.Required("invite"), ["address"] = "127.0.0.1"
        })));
        machine = joined.Required("host_id");
        project = await Project(studio, "Field notes");
        var here = await Project(office, "Index");
        lead = (await Command(office, "start_draft", new() { ["project_id"] = here })).Required("content");
        await Command(office, "set_active_model", new() { ["session_id"] = lead, ["provider"] = "codex", ["model"] = "local" });
        await Command(office, "send_turn", new() { ["session_id"] = lead, ["text"] = "Prepare an index" });
        await Until(office, () => HasEvent(office.Session(lead), "turn_started"), "Lead started");
        client = await Control(office, lead);
        await Command(office, "interrupt", new() { ["session_id"] = lead });
        await Until(office, () => HasEvent(office.Session(lead), "turn_completed"), "Lead idle");
    }

    [TestCleanup]
    public async Task Cleanup()
    {
        client?.Dispose();
        if (office != null) await office.DisposeAsync();
        if (studio != null) await studio.DisposeAsync();
        deadline.Dispose();
        root.Delete(true);
    }

    private async Task<string> Spawn(string key, string text)
    {
        var args = new JsonObject
        {
            ["machine"] = machine, ["project_id"] = project, ["provider"] = "codex", ["model"] = "local",
            ["request_id"] = key, ["title"] = "Notes review", ["message"] = text, ["subagent"] = true
        };
        var result = await client.Data("start_thread_on_machine", args);
        var id = result.Required("thread_id");
        Assert.AreEqual($"tcode-thread://{id}@{machine}", (string?)result["link"]);
        await Until(studio, () => HasEvent(studio.Session(id), "turn_started"), "Child started");
        return id;
    }

    private JsonObject Child(string id) =>
        Objects(office.Session(lead).Meta["remote_children"]).Single(r => (string?)r["thread_id"] == id);

    private Task<JsonObject> Operation(string thread, string op) => Command(office, "control_remote_child",
        new() { ["machine"] = machine, ["thread_id"] = thread, ["session_id"] = lead, ["op"] = op });

    [TestMethod]
    public async Task RemoteControlReadsOutputRoutesInputAndSteersOnlyTheSelectedQueueEntry()
    {
        await Toggle(office, "control_machines", false);
        Assert.IsTrue(Flag((await client.Call("list_machines"))["isError"]));
        await Toggle(office, "control_machines", true);
        await Toggle(studio, "control_enabled", false);
        Assert.IsTrue(Flag((await client.Call("list_projects", new() { ["machine"] = machine }))["isError"]));
        await Toggle(studio, "control_enabled", true);
        await Hosting(office, Wire.Tag("group", Wire.Tag("set_label", new JsonObject { ["machine"] = machine, ["label"] = "Lab" })));
        var list = await client.Data("list_machines");
        var remote = Objects(list["machines"]).Single(r => (string?)r["id"] == machine);
        Assert.AreEqual("Lab", (string?)remote["name"]);
        Assert.AreEqual("Studio", (string?)remote["host_name"]);
        Assert.IsTrue(Flag(remote["reachable"]) && Flag(remote["same_version"]));
        var id = await Spawn("survey", "Ask about the notebook");
        await Until(studio, () => studio.Session(id).Status["pending_user_input"] != null, "Question received");
        var reference = new JsonObject { ["machine"] = machine, ["thread_id"] = id };
        var detail = await client.Data("get_thread", reference);
        var request = (string)detail["pending_input"]!["request_id"]!;
        var outline = await client.Data("outline", reference);
        Assert.AreEqual(id, (string?)outline["thread_id"]);
        var output = await studio.OnHostAsync(() => studio.Session(id).Records.Select((row, index) => (row, index))
            .Single(pair => (string?)pair.row["event"]?["content"]?["kind"] == "command_execution").index);
        var read = await client.Data("read", new()
        {
            ["machine"] = machine, ["anchors"] = new JsonArray($"{id}#{output}")
        });
        StringAssert.Contains(read.ToJsonString(), "Notebook entries");
        var search = await client.Data("search_in_item", new()
        {
            ["machine"] = machine, ["anchor"] = $"{id}#{output}", ["query"] = "notebook"
        });
        Assert.AreEqual(2L, Number(Objects(search["hits"]).Single()["line_no"]));
        await client.Data("respond_input", new()
        {
            ["machine"] = machine, ["thread_id"] = id, ["question_id"] = request,
            ["answers"] = new JsonObject { ["format"] = new JsonArray("Markdown") }
        });
        await Until(studio, () => Objects(studio.Session(id).Status["pending_approvals"]).Any(), "Approval offered");
        Assert.AreEqual("Markdown", File.ReadAllText(Path.Join(root.FullName, "Field notes", "format.txt")));
        var message = new JsonObject
        {
            ["machine"] = machine, ["thread_ids"] = new JsonArray(id), ["request_id"] = "footnote",
            ["text"] = "Include dates", ["mode"] = "queue"
        };
        await client.Data("send_message", message);
        await client.Data("send_message", message);
        Assert.AreEqual(1L, Number((await client.Data("get_thread", reference))["queue"]!["agent"]));
        long queued = await studio.OnHostAsync(() => Number(Objects(studio.Session(id).Status["queued_messages"]).Single()["id"]));
        var apply = await client.Data("control_thread", new()
        {
            ["machine"] = machine, ["request_id"] = "move-forward", ["changes"] = new JsonArray(new JsonObject
            {
                ["thread_id"] = id, ["op"] = new JsonObject { ["steer_queued"] = new JsonObject { ["id"] = queued } }
            })
        });
        Assert.AreEqual("applied", Text(apply["results"]?[0]?["outcome"]), apply.ToJsonString());
        await Until(studio, () => HasEvent(studio.Session(id), "steer_accepted"), "Steer accepted");
        using var reporter = await Control(studio, id);
        await reporter.Data("report_result", new() { ["text"] = "Survey complete" });
        await client.Data("respond_approval", new() { ["machine"] = machine, ["thread_id"] = id, ["option"] = "decline" });
        await Until(office, () => Child(id)["report_taken"] != null, "Survey received");
        Assert.AreEqual("decline", File.ReadAllText(Path.Join(root.FullName, "Field notes", "approval.log")).Trim());
        await studio.OnHostAsync(() => Assert.AreEqual(1, studio.Session(id).Records.Count(e => Text(e["event"]?["type"]) == "steer_accepted")));
    }

    [TestMethod]
    public async Task CancellationWinsOverAnInterruptWhileTheChildMachineIsOffline()
    {
        var child = await Spawn("review", "Hold open");
        await Toggle(studio, "remote_hosting_enabled", false);
        await Until(studio, () => !studio.Remote!.HasMachineLink, "Peer offline");
        var status = await client.Data("list_machines");
        Assert.IsFalse(Flag(Objects(status["machines"]).Single(m => Text(m["id"]) == machine)["reachable"]));
        var deferred = await client.Data("control_thread", new()
        {
            ["machine"] = machine, ["request_id"] = "pending", ["changes"] = new JsonArray(
                new JsonObject { ["thread_id"] = child, ["op"] = "interrupt" },
                new JsonObject { ["thread_id"] = child, ["op"] = new JsonObject { ["drop_queued"] = new JsonObject { ["id"] = 3 } } })
        });
        Assert.AreEqual("applied", (string?)deferred["results"]?[0]?["outcome"]);
        Assert.AreEqual("failed", (string?)deferred["results"]?[1]?["outcome"]);
        Assert.AreEqual("interrupt", await office.OnHostAsync(() => (string?)Child(child)["pending"]));
        var cancel = Operation(child, "cancel");
        await Until(office, () => Text(Child(child)["pending"]) == "cancel", "Cancellation queued");
        await Operation(child, "interrupt");
        Assert.AreEqual("cancel", await office.OnHostAsync(() => (string?)Child(child)["pending"]));
        await Toggle(studio, "remote_hosting_enabled", true);
        await cancel;
        await Until(studio, () => studio.Session(child).Meta["cancelled_at"] != null, "Child cancelled");
        await Until(office, () => Text(Child(child)["state"]) == "cancelled" && Child(child)["pending"] == null, "Receipt delivered");
    }

    [TestMethod]
    public async Task AReportAndWatchReturnToTheLeadAfterAnOutageEvenWhenNewWorkIsOff()
    {
        var child = await Spawn("review", "Check the notebook");
        await Until(studio, () => Objects(studio.Session(child).Status["pending_approvals"]).Any(), "Waiting for review");
        var prefix = $"[orchestrate] thread {child}@{machine}";
        await Until(office, () => Messages().Any(t => t.StartsWith(prefix) && t.Contains("approval_id")), "Approval routed to lead");
        using var reporter = await Control(studio, child);
        await client.Data("notify_when", new()
        {
            ["thread_ids"] = new JsonArray(child), ["events"] = new JsonArray("turn_completed"),
            ["machine"] = machine, ["request_id"] = "finished"
        });
        await Hosting(studio, Wire.Tag("group", Wire.Tag("set_accept_threads", false)));
        Assert.IsTrue(Flag((await client.Call("list_projects", new() { ["machine"] = machine }))["isError"]));
        await Toggle(office, "remote_hosting_enabled", false);
        await Until(office, () => !office.Remote!.HasMachineLink, "Offline");
        await reporter.Data("report_result", new() { ["text"] = "The index contains two entries" });
        var approval = await studio.OnHostAsync(() => Objects(studio.Session(child).Status["pending_approvals"]).Single().Required("id"));
        await Command(studio, "respond_approval", new()
        {
            ["session_id"] = child, ["request_id"] = approval, ["decision"] = new JsonObject { ["option"] = "decline" }
        });
        await Until(studio, () => studio.Session(child).Meta["expectation"]?["undelivered"] != null, "Report pending");
        Assert.AreEqual("running", await office.OnHostAsync(() => (string?)Child(child)["state"]));
        await Toggle(office, "remote_hosting_enabled", true);
        await Until(office, () => office.Remote!.HasMachineLink, "Lead back");
        await Until(office, () => Child(child)["report_taken"] != null, "Report accepted");
        await Until(studio, () => studio.Session(child).Meta["expectation"]?["undelivered"] == null &&
            !Objects(studio.Session(child).Meta["remote_watches"]).Any(), "Receipt and watch cleared");
        await Until(office, () => !Objects(office.Session(lead).Meta["control_watches"]).Any(), "Watch received");
        await office.OnHostAsync(() =>
        {
            var messages = Messages().ToList();
            Assert.AreEqual(1, messages.Count(t => t.StartsWith(prefix) && t.Contains("The index contains two entries")));
            Assert.AreEqual(1, messages.Count(t => t.StartsWith($"[control] thread {child}@{machine}")));
            Assert.AreEqual(1, messages.Count(t => t.StartsWith(prefix) && t.Contains("approval_id")));
        });
        await Hosting(studio, Wire.Tag("group", Wire.Tag("set_accept_threads", true)));
        await Operation(child, "settle");
        Assert.AreEqual("settled", await office.OnHostAsync(() => (string?)Child(child)["state"]));
    }
}
