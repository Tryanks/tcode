using System.Text;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.ToolProfile;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

[TestClass]
public sealed partial class TerminalTests
{
    private static bool Includes(JsonObject e, string marker)
        => Objects(e["content"]?["delta"]?["rows_replaced"]).Any(item =>
            Rows(new JsonArray(item["row"]!.DeepClone())).Contains(marker));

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
    public async Task ForegroundDirectoryFlowsToNewShellsAndBusyJobsSurviveSettlement()
    {
        if (!OperatingSystem.IsLinux() && !OperatingSystem.IsMacOS()) return;
        await using var profile = new ToolProfile();
        var session = profile.Add();
        Directory.CreateDirectory(Path.Join(profile.Root, "subdir"));
        await profile.Host.StartAsync();
        var first = await Open(profile, session);
        var events = await profile.Listen("terminal", Id(first));
        await profile.Command("terminal_input", Input(first, "cd subdir; pwd\r"));
        var changed = await profile.Next(events, e => Text(e["content"]?["delta"]?["working_directory"])?.EndsWith("/subdir") == true);
        var cwd = Text(changed["content"]?["delta"]?["working_directory"]);
        await profile.Command("new_terminal", new() { ["session_id"] = session.Id });
        await profile.WaitUntil(() => Number(session.Status["active_terminal_id"]) != first);
        var second = await profile.Host.OnHostAsync(() => Number(session.Status["active_terminal_id"]));
        var frame = (await profile.Snapshot("terminal", Id(second)))["content"]!["frame"]!;
        Assert.AreEqual(cwd, Text(frame["working_directory"]));
        var idle = await profile.Listen("terminal", Id(second));
        await profile.Command("terminal_input", Input(second, "printf 'IDLE-%s\\n' READY\r"));
        await profile.Next(idle, e => Includes(e, "IDLE-READY"));
        await profile.Command("terminal_input", Input(first, "sleep 2 & printf 'BUSY-%s\\n' JOB\r"));
        await profile.Next(events, e => Includes(e, "BUSY-JOB"));
        await profile.Host.OnHostAsync(() =>
        {
            session.Meta["settled_at"] = Wire.Now;
            profile.Host.Tools!.CloseSessionTerminals(session, false);
        });
        await profile.Next(idle, item => Flag(item["content"]?["delta"]?["exit"]?["exited"]));
        await profile.Command("terminal_input", Input(first, "wait; exit 6\r"));
        await profile.Next(events, e => Number(e["content"]?["delta"]?["exit"]?["code"]) == 6);
    }

    [TestMethod]
    public async Task FullScreenApplicationModesBellAndClipboardReachBothSubscribers()
    {
        if (OperatingSystem.IsWindows()) return;
        await using var profile = new ToolProfile();
        var session = profile.Add();
        await profile.Host.StartAsync();
        var id = await Open(profile, session);
        var first = await profile.Listen("terminal", Id(id));
        var second = await profile.Listen("terminal", Id(id), profile.Second);
        await profile.Command("terminal_input", Input(id,
            "printf '\\033[?1049h\\033[?1004h\\033[?1002h\\033[?1006h\\033[?2004h\\033[>1u\\033[>4;2m\\033]52;c;b2s=\\007\\007'; sleep 1\r"));
        foreach (var stream in new[] { first, second })
        {
            var update = await profile.Next(stream, e => Flag(e["content"]?["delta"]?["bell"]));
            var delta = update["content"]!["delta"]!;
            Assert.AreEqual("ok", Text(delta["clipboard"]?["text"]));
            var modes = delta["modes"]!;
            const int expected = 16 | 32 | 2048 | 4096 | 8192;
            Assert.AreEqual(expected, Number(modes["mode"]) & expected);
            Assert.AreEqual(1L, Number(modes["keyboard"]));
            Assert.AreEqual(2L, Number(modes["modify_other_keys"]));
        }
    }

    [TestMethod]
    public void SplitDeviceQueriesReportPixelsAndNeverReadTheClipboard()
    {
        TerminalInputModes input = new();
        input.Resize(42, 9, 10, 20);
        var replies = new List<string>();
        void Feed(string sequence)
        {
            foreach (var b in Encoding.UTF8.GetBytes(sequence)) input.Read([b], data => replies.Add(Encoding.UTF8.GetString(data)));
        }
        Feed("\x1b[14t\x1b[16t\x1b]52;p;b2s=\x1b\\");
        Assert.AreEqual(new TerminalClipboard("ok", true), input.TakeClipboard());
        Assert.IsNull(input.TakeClipboard());
        Feed("\x1b]52;c;?\a\x1b]52;s;?\x1b\\");
        CollectionAssert.AreEqual(new[] { "\x1b[4;180;420t", "\x1b[6;20;10t", "\x1b]52;c;\a", "\x1b]52;s;\x1b\\" }, replies);
        Feed("\x1b]52;c;not-base64\a\x1b]52;0;dGVzdA==\a\x1bP52;c;dGVzdA==\x1b\\");
        Assert.IsNull(input.TakeClipboard());
        Feed("\x1b]52;;5Lit5paH\a");
        Assert.AreEqual(new TerminalClipboard("中文", false), input.TakeClipboard());
    }

    [TestMethod]
    public async Task HostShutdownDrainsClosedShellAndUnsubscribedCommandFeed()
    {
        await using var profile = new ToolProfile();
        var session = profile.Add();
        await profile.Host.StartAsync();
        var shell = await Open(profile, session);
        var topic = new JsonObject { ["session_id"] = session.Id, ["item_id"] = "step", ["cols"] = 72 };
        await profile.Host.OnHostAsync(() => profile.Host.Append(session, new(AgentKind.ItemStarted, new()
        {
            ["id"] = "step",
            ["content"] = new JsonObject
            {
                ["kind"] = "command_execution", ["status"] = "in_progress", ["command"] = "build", ["output"] = ""
            }
        })));
        await profile.Listen("command_output", topic);
        await profile.Snapshot("command_output", topic);
        await profile.Host.OnHostAsync(() =>
        {
            profile.Host.Append(session, new(AgentKind.Delta, new()
            {
                ["kind"] = "command_output", ["item_id"] = "step", ["text"] = "still running"
            }));
            profile.Host.Disconnect(profile.First);
        });
        await profile.Command("close_terminal", new() { ["session_id"] = session.Id, ["terminal_id"] = shell }, profile.Second);
        await profile.Command("new_terminal", new() { ["session_id"] = session.Id }, profile.Second);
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
