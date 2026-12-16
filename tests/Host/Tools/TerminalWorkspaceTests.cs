using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.ToolProfile;
using static Tcode.Host.ToolValues;

namespace Tcode.Host.Tests;

public sealed partial class TerminalTests
{
    [TestMethod]
    public async Task ClearingOneClientErasesScrollbackAndKeepsTheShellAndPromptLiveOnBoth()
    {
        if (OperatingSystem.IsWindows()) return;
        await using var profile = new ToolProfile();
        var session = profile.Add();
        await profile.Host.StartAsync();
        var id = await Open(profile, session);
        var updates = await profile.Listen("terminal", Id(id));
        await profile.Command("terminal_input", Input(id,
            "export VERIFY=AFTER; i=0; while [ $i -lt 40 ]; do echo before-$i; i=$((i+1)); done; printf 'done-%s\\n' READY\r"));
        await profile.Next(updates, item => Includes(item, "done-READY"));
        var before = (await profile.Snapshot("terminal", Id(id), profile.Second))["content"]!["frame"]!;
        Assert.Contains("before-", Rows(before["history"]));
        await profile.Command("clear_terminal", Id(id), profile.Second);
        await profile.Command("terminal_input", Input(id, "printf 'retained-%s\\n' \"$VERIFY\"\rexit 0\r"));
        await profile.Next(updates, item => Flag(item["content"]?["delta"]?["exit"]?["exited"]));
        foreach (var peer in new[] { profile.First, profile.Second })
        {
            var frame = (await profile.Snapshot("terminal", Id(id), peer))["content"]!["frame"]!;
            Assert.IsEmpty(Objects(frame["history"]));
            Assert.DoesNotContain("before-", Rows(frame["visible"]));
            Assert.Contains("retained-AFTER", Rows(frame["visible"]));
        }
    }

    [TestMethod]
    public async Task FailedStartsCanRetryAndFailedRestartsLeaveTheExistingShellRunning()
    {
        await using var profile = new ToolProfile();
        profile.Host.Register(new PreferencesModule());
        var session = profile.Add();
        var missing = Path.Join(profile.Root, "missing");
        session.Meta["cwd"] = missing;
        await profile.Host.StartAsync();
        var events = await profile.Listen("runtime_events", new());
        async Task ExpectFailure(string type)
        {
            var error = await profile.Next(events, e => Text(e["content"]?["type"]) == "error");
            Assert.AreEqual(type, Text(error["content"]?["content"]?["type"]));
        }
        await profile.Command("toggle_terminal_panel", new() { ["session_id"] = session.Id });
        await ExpectFailure("terminal_start");
        Assert.IsFalse(await profile.Host.OnHostAsync(() => Flag(session.Status["terminal_open"])));
        await profile.Host.OnHostAsync(() => session.Meta["cwd"] = profile.Root);
        var id = await Open(profile, session);
        await profile.Host.OnHostAsync(() => session.Meta["cwd"] = missing);
        await profile.Command("restart_terminal", new() { ["session_id"] = session.Id, ["terminal_id"] = id });
        await ExpectFailure("terminal_restart");
        var updates = await profile.Listen("terminal", Id(id));
        await profile.Command("terminal_input", Input(id, "exit 11\r"));
        var exit = await profile.Next(updates, e => Flag(e["content"]?["delta"]?["exit"]?["exited"]));
        Assert.AreEqual(11L, Number(exit["content"]?["delta"]?["exit"]?["code"]));
    }

    [TestMethod]
    public async Task StartingTabsCountTowardTheLimitAndClosingTheLastResetsHeightAndFocus()
    {
        await using var profile = new ToolProfile();
        var session = profile.Add();
        await profile.Host.StartAsync();
        JsonObject Args() => new() { ["session_id"] = session.Id };
        await profile.Command("set_terminal_height", new() { ["session_id"] = session.Id, ["height"] = 321.5 });
        await profile.Host.OnHostAsync(async () =>
        {
            for (var i = 0; i < 6; ++i) await profile.Command("new_terminal", Args());
            Assert.IsTrue(Flag(session.Status["terminal_limit_reached"]));
            await Rejected("terminal_limit", () => profile.Command("new_terminal", Args()));
        });
        await profile.WaitUntil(() => Objects(session.Status["terminals"]).Count() == 6);
        var tabs = await profile.Host.OnHostAsync(() => Objects(session.Status["terminals"]).Select(t => Number(t["id"])).ToArray());
        await profile.Command("close_terminal_panel", Args());
        var active = await Open(profile, session);
        Assert.Contains(active, tabs);
        Assert.AreEqual(321.5f, await profile.Host.OnHostAsync(() => (float)session.Status["terminal_height"]!));
        foreach (long id in tabs)
            await profile.Command("close_terminal", new() { ["session_id"] = session.Id, ["terminal_id"] = id }, profile.Second);
        await profile.Host.OnHostAsync(() =>
        {
            Assert.IsFalse(Flag(session.Status["terminal_limit_reached"]));
            Assert.IsFalse(Flag(session.Status["terminal_open"]));
            Assert.IsNull(session.Status["active_terminal_id"]);
            Assert.AreEqual(240f, (float)session.Status["terminal_height"]!);
        });
    }

    [TestMethod]
    public async Task TwoClientsAssembleTheSelectedTerminalAndReviewTextForExactlyOneScheduledTurn()
    {
        await using var profile = new SessionFixture();
        profile.Host.Register(new ToolsModule());
        await profile.Host.StartAsync();
        var draft = await profile.Draft();
        var session = profile.Host.Session(draft);
        var tablet = new HostPeer("tablet", DeviceId: "tablet");
        await profile.Command("toggle_terminal_panel", draft);
        await profile.WaitUntil(() => Number(session.Status["active_terminal_id"]) > 0);
        var id = await profile.Host.OnHostAsync(() => Number(session.Status["active_terminal_id"]));
        foreach (var text in new[] { "drop this", "error 404\r\n缺少文件" })
        {
            await profile.Command("capture_terminal_selection", new JsonObject
            {
                ["session_id"] = draft, ["terminal_id"] = id,
                ["selection"] = new JsonObject { ["line_start"] = 3, ["line_end"] = 4, ["text"] = text }
            });
        }
        var selections = Objects((await profile.Topic("session_status", draft, tablet))["terminal_contexts"]).ToArray();
        Assert.HasCount(2, selections);
        Assert.AreNotEqual(Number(selections[0]["id"]), Number(selections[1]["id"]));
        await profile.Command("remove_terminal_context", new JsonObject
        {
            ["session_id"] = draft, ["context_id"] = Number(selections[0]["id"])
        }, tablet);
        await profile.Command("add_review_comment", draft,
            """{"comment":{"file":"index.cs","section_id":"diff","section_title":"API","side":"new","line_start":1,"line_end":1,"start_index":0,"end_index":0,"code_excerpt":"Run();","text":"Check this."}}""");
        await profile.Command("schedule_turn", draft, """{"text":"Investigate","attachment_paths":[],"due":{"after_secs":3600}}""");
        await profile.Command("schedule_turn", draft, """{"text":"Unrelated","attachment_paths":[],"due":{"after_secs":7200}}""");
        var state = await profile.Topic("session_status", draft);
        var queue = Objects(state["queued_messages"]).ToArray();
        Assert.HasCount(2, queue);
        var prompt = queue[0].Required("text");
        Assert.DoesNotContain("drop this", prompt);
        Assert.Contains($"- {selections[1].Required("terminal_label")} lines 3-4:\n  3 | error 404\n  4 | 缺少文件", prompt);
        Assert.Contains("Check this.", prompt);
        Assert.AreEqual("Unrelated", queue[1].Required("text"));
        Assert.IsEmpty(Objects(state["terminal_contexts"]));
        Assert.IsEmpty(Objects(state["review_comment_drafts"]));
    }
}
