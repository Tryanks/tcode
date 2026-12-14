using System.Text;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.ToolProfile;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class TerminalTests
{
    private static JsonObject Id(long id) => new() { ["terminal_id"] = id };

    private static JsonObject Input(long id, string text)
        => new() { ["terminal_id"] = id, ["bytes"] = Convert.ToBase64String(Encoding.UTF8.GetBytes(text)) };

    private static async Task<long> Open(ToolProfile profile, SessionState session)
    {
        await profile.Command("toggle_terminal_panel", new() { ["session_id"] = session.Id });
        await profile.WaitUntil(() => Number(session.Status["active_terminal_id"]) > 0);
        return await profile.Host.OnHostAsync(() => Number(session.Status["active_terminal_id"]));
    }

    [TestMethod]
    public async Task TwoClientsObserveOneShellAndRetainFinalOutputWhileRejectingLateInput()
    {
        await using var profile = new ToolProfile();
        var session = profile.Add();
        await profile.Host.StartAsync();
        var id = await Open(profile, session);
        var events = await profile.Listen("terminal", Id(id));
        var initial = await profile.Snapshot("terminal", Id(id));
        Assert.AreEqual("terminal_frame", Text(initial["type"]));
        await profile.Command("resize_terminal", new()
        {
            ["terminal_id"] = id, ["cols"] = 72, ["rows"] = 20, ["cell_width"] = 9, ["cell_height"] = 16
        }, profile.Second);
        await profile.Next(events, e => Number(e["content"]?["delta"]?["cols"]) == 72);
        await profile.Command("terminal_input", Input(id, OperatingSystem.IsWindows()
            ? "echo TCODE-%CD%\rexit 7\r" : "stty size\rprintf 'TCODE-%s\\n' DONE\rexit 7\r"), profile.Second);
        var final = await profile.Next(events, e => Flag(e["content"]?["delta"]?["exit"]?["exited"]));
        Assert.AreEqual(7L, Number(final["content"]?["delta"]?["exit"]?["code"]));
        await profile.Host.OnHostAsync(() => profile.Host.Disconnect(profile.First));
        var frame = (await profile.Snapshot("terminal", Id(id), profile.Second))["content"]!["frame"]!;
        var output = Rows(frame["visible"]);
        Assert.Contains(OperatingSystem.IsWindows() ? "TCODE-" : "TCODE-DONE", output);
        if (!OperatingSystem.IsWindows()) Assert.Contains("20 72", output);
        Assert.IsTrue(Flag(frame["exited"]));
        await Rejected("terminal_exited", () => profile.Command("terminal_input", Input(id, "late")));
    }

    [TestMethod]
    public async Task DrawerIsThreadScopedAndTabCommandsStayBoundToTheClickedShell()
    {
        await using var profile = new ToolProfile();
        var a = profile.Add("a");
        var b = profile.Add("b", "other");
        await profile.Host.StartAsync();
        var first = await Open(profile, a);
        var other = await Open(profile, b);
        var visitor = new HostPeer("guest", SpaceId: "limited", ProjectIds: new HashSet<string> { "project" },
            Policy: new() { ["terminals"] = true });
        await Rejected("out_of_scope", () => profile.Snapshot("terminal", Id(other), visitor));
        await Rejected("unknown_terminal", () => profile.Command("activate_terminal",
            new() { ["session_id"] = "a", ["terminal_id"] = other }));
        await profile.Command("new_terminal", new() { ["session_id"] = "a" });
        await profile.WaitUntil(() => Objects(a.Status["terminals"]).Count() == 2);
        var second = await profile.Host.OnHostAsync(() => Number(a.Status["active_terminal_id"]));
        Assert.AreNotEqual(first, second);
        await profile.Command("activate_terminal", new() { ["session_id"] = "a", ["terminal_id"] = second }, profile.Second);
        await profile.Command("split_terminal", new()
        {
            ["session_id"] = "a", ["terminal_id"] = first, ["direction"] = "horizontal"
        });
        await profile.WaitUntil(() => Objects(a.Status["terminal_splits"]).Any());
        var split = await profile.Host.OnHostAsync(() => Objects(a.Status["terminal_splits"]).Single());
        Assert.AreEqual(first, Number(split["first"]));
        await profile.Command("close_terminal_panel", new() { ["session_id"] = "a" });
        Assert.AreEqual(Number(split["second"]), await Open(profile, a));
        await profile.Command("capture_terminal_selection", new()
        {
            ["session_id"] = "a", ["terminal_id"] = first,
            ["selection"] = new JsonObject { ["line_start"] = 1, ["line_end"] = 2, ["text"] = "one\ntwo" }
        });
        var context = await profile.Host.OnHostAsync(() => Objects(a.Status["terminal_contexts"]).Single());
        Assert.AreEqual("one\ntwo", Text(context["text"]));
        await profile.Command("remove_terminal_context", new()
        {
            ["session_id"] = "a", ["context_id"] = Number(context["id"])
        }, profile.Second);
        Assert.IsFalse(await profile.Host.OnHostAsync(() => Objects(a.Status["terminal_contexts"]).Any()));
        await profile.Command("close_terminal", new() { ["session_id"] = "a", ["terminal_id"] = first });
        Assert.IsFalse(await profile.Host.OnHostAsync(() => Objects(a.Status["terminal_splits"]).Any()));
        await Rejected("unknown_terminal", () => profile.Snapshot("terminal", Id(first)));
    }


    [TestMethod]
    public async Task AWidthChangeAndBurstReachLateSubscribersAndRestartKeepsTheTabIdentity()
    {
        await using var profile = new ToolProfile();
        var session = profile.Add();
        await profile.Host.StartAsync();
        var id = await Open(profile, session);
        var events = await profile.Listen("terminal", Id(id));
        await profile.Snapshot("terminal", Id(id));
        await profile.Command("resize_terminal", new()
        {
            ["terminal_id"] = id, ["cols"] = 56, ["rows"] = 12, ["cell_width"] = 8, ["cell_height"] = 18
        });
        await profile.Next(events, item => Number(item["content"]?["delta"]?["rows"]) == 12);
        string lines = OperatingSystem.IsWindows() ? "for /l %i in (1,1,1300) do @echo %i"
            : OperatingSystem.IsMacOS() ? "jot 1300" : "seq 1 1300";
        await profile.Command("terminal_input", Input(id, lines + "\rexit 3\r"));
        await profile.Next(events, item => Flag(item["content"]?["delta"]?["exit"]?["exited"]));
        var final = (await profile.Snapshot("terminal", Id(id), profile.Second))["content"]!["frame"]!;
        Assert.AreEqual(1000, Objects(final["history"]).Count());
        Assert.IsTrue(Number(final["lines_evicted"]) >= 288);
        Assert.Contains("1300", Rows(final["visible"]));
        Assert.Contains("1100", Rows(final["history"]));
        await profile.Command("restart_terminal", new() { ["session_id"] = session.Id, ["terminal_id"] = id });
        var fresh = await profile.Next(events, item => Text(item["type"]) == "terminal_frame");
        Assert.AreEqual(id, Number(fresh["content"]?["terminal_id"]));
        Assert.IsFalse(Flag(fresh["content"]?["frame"]?["exited"]));
        Assert.IsFalse(Objects(fresh["content"]?["frame"]?["history"]).Any());
        await profile.Command("terminal_input", Input(id, "exit 8\r"));
        await profile.Next(events, item => Number(item["content"]?["delta"]?["exit"]?["code"]) == 8);
    }

    [TestMethod]
    public async Task CommandOutputReflowsTheStoredStreamPerWidthAndPublishesTheFinalDelta()
    {
        await using var profile = new ToolProfile();
        var session = profile.Add();
        await profile.Host.StartAsync();
        await profile.Host.OnHostAsync(() => profile.Host.Append(session, new(AgentKind.ItemStarted, new()
        {
            ["id"] = "step",
            ["content"] = new JsonObject
            {
                ["kind"] = "command_execution", ["status"] = "in_progress", ["command"] = "build",
                ["output"] = "\x1b[32mphase one wide line for a phone\x1b[0m\n进度 10%"
            }
        })));
        var narrow = new JsonObject { ["session_id"] = session.Id, ["item_id"] = "step", ["cols"] = 16 };
        var wide = (JsonObject)narrow.DeepClone();
        wide["cols"] = 100;
        var log = await profile.Listen("command_output", narrow);
        var small = (await profile.Snapshot("command_output", narrow))["content"]!;
        var large = (await profile.Snapshot("command_output", wide, profile.Second))["content"]!;
        Assert.IsTrue(Number(small["rows"]) > Number(large["rows"]));
        Assert.IsTrue(Objects(large["styles"]).Any(s => Number(s["fg"]?["content"]) == 2));
        Assert.Contains("进度 10%", Rows(large["visible"]));
        await profile.Host.OnHostAsync(() => profile.Host.Append(session, new(AgentKind.Delta, new()
        {
            ["kind"] = "command_output", ["item_id"] = "step", ["text"] = "\r进度 100%\nall done"
        })));
        var next = await profile.Next(log, e => Text(e["type"]) == "command_output_delta");
        Assert.AreEqual(16L, Number(next["content"]?["cols"]));
        var lines = Objects(next["content"]?["rows_replaced"]).Select(o => o["row"]!.DeepClone());
        Assert.Contains("进度 100%\nall done", Rows(new JsonArray(lines.ToArray())));
        var late = (await profile.Snapshot("command_output", wide, profile.Second))["content"]!;
        Assert.Contains("进度 100%\nall done", Rows(late["visible"]));
    }
}
