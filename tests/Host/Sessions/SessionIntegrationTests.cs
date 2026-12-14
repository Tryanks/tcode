using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SessionIntegrationTests
{
    [TestMethod]
    public async Task MissingExecutableLeavesTheFirstMessageInTheNewWorktree()
    {
        await using var repo = new TemporaryCheckout();
        await repo.InitializeAsync();
        var host = repo.Host;
        host.Sessions.Clear();
        host.Settings["providers"] = new JsonObject
        {
            ["claude"] = new JsonObject { ["binary_path"] = Path.Combine(repo.Home.FullName, "absent-agent") }
        };
        host.Register(new ProviderModule()).Register(new SessionModule(Path.Combine(repo.Home.FullName, "scratch")));
        await host.StartAsync();
        Task<JsonObject> Command(string type, JsonObject fields) => host.InvokeAsync(HostPeer.Local, "command", type, fields);
        var draft = await Command("start_draft", new() { ["project_id"] = "project", ["cwd"] = repo.Root });
        string id = draft.Required("content");
        var state = host.Session(id);
        Assert.AreEqual("claude_code", (string?)state.Meta["provider"]);
        await Command("set_draft_workspace", new()
        {
            ["session_id"] = id, ["mode"] = Data("""{"kind":"new_worktree","base":"main"}""")
        });
        await Command("send_turn", new() { ["session_id"] = id, ["text"] = "Hold this", ["attachment_paths"] = new JsonArray() });
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(30));
        while (!await host.OnHostAsync(() => state.Records.Any(row => (string?)row["event"]?["type"] == "provider_start_failed")))
            await Task.Delay(30, timeout.Token);
        Assert.IsFalse(state.Meta.ContainsKey("draft_text"));
        Assert.AreNotEqual(repo.Root, state.Cwd);
        Assert.AreEqual(repo.Root, (string?)state.Meta["worktree"]?["root_project_path"]);
        Assert.AreEqual("initial\n", await File.ReadAllTextAsync(Path.Combine(state.Cwd, "file.txt")));
        Assert.AreEqual("Hold this", (string?)state.Extras["queue"]?[0]?["text"]);
        StringAssert.Contains(state.Records[^1]["event"]!["error"]!.ToString(), "executable");
        Assert.IsFalse(state.Records.Any(row => (string?)row["event"]?["type"] == "turn_started"));
        string created = state.Cwd;
        await Command("delete_session", new() { ["session_id"] = id, ["remove_worktree"] = true });
        Assert.IsFalse(Directory.Exists(created));
        Assert.IsTrue(File.Exists(repo.FilePath("file.txt")));
    }

    [TestMethod]
    public async Task ForkThroughAPromptRetainsOnlyEligibleRowsAndDistinctNativeCheckpoints()
    {
        await using var f = new SessionFixture();
        var source = f.Add("source");
        source.Meta["resume_cursor"] = Data("""{"thread_id":"native"}""");
        AddTurn(source, 1);
        AddTurn(source, 2);
        await f.Host.StartAsync();
        var tail = await f.Command("fork_thread", Data("""{"id":"source"}"""));
        var fork = f.Host.Session(tail.Required("content"));
        Assert.AreEqual("source", (string?)fork.Meta["fork_origin"]?["thread_id"]);
        Assert.AreEqual("tail", (string?)fork.Meta["pending_fork"]);
        Assert.AreEqual("native", (string?)fork.Meta["resume_cursor"]?["thread_id"]);
        Assert.AreEqual(source.Records.Count, fork.Records.Count);
        Assert.AreNotSame(source.Records[0], fork.Records[0]);
        var result = await f.Command("fork_thread", Data("""{"id":"source","at":{"turn":0,"checkpoint_id":"c1"}}"""));
        var clone = f.Host.Session(result.Required("content"));
        Assert.AreEqual("c2", (string?)clone.Meta["pending_fork"]?["before"]?["checkpoint_id"]);
        Assert.AreEqual(1, f.Sessions.Timeline(clone).Turns.Count);
        Assert.AreEqual(5, clone.Records.Count);
        await Assert.ThrowsAsync<ProtocolException>(() =>
            f.Command("fork_thread", Data("""{"id":"source","at":{"turn":0,"checkpoint_id":"changed"}}""")));
        var refused = await Assert.ThrowsAsync<ProtocolException>(() =>
            f.Command("rewind_turn", "source", """{"turn":0,"checkpoint_id":"changed","mode":"conversation"}"""));
        Assert.AreEqual("rewind_unavailable", refused.Code);
        var preview = await f.Command("preview_rewind", "source", """{"turn":0,"mode":"conversation"}""");
        Assert.AreEqual("unsupported", (string?)preview["content"]?["content"]?["reason"]);
    }

    [TestMethod]
    public async Task ModelHandoffIncludesTheEarlierConversationAndCanReturnWithoutReplayingARequest()
    {
        await using var f = new SessionFixture();
        var thread = f.Add("relay");
        thread.Meta["resume_cursor"] = Data("""{"thread_id":"native"}""");
        thread.Meta["model"] = "initial";
        AddTurn(thread, 1, "Original question");
        await f.Host.StartAsync();
        await f.Command("set_active_model", thread.Id, """{"provider":"claude_code","model":"new"}""");
        var first = await f.Topic("session_status", thread.Id);
        Assert.AreEqual("Codex", (string?)first["relay_confirmation"]?[0]);
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("send_turn", thread.Id, """{"text":"Continue"}"""));
        await f.Command("confirm_relay_and_send", thread.Id, """{"text":"Continue","attachment_paths":[]}""");
        await f.WaitUntil(() => thread.Records.Any(e => (string?)e["event"]?["type"] == "provider_start_failed"));
        var relay = thread.Records.Single(row => (string?)row["event"]?["type"] == "provider_relay")["event"]!;
        StringAssert.Contains(relay["prompt"]!.ToString(), "Original question");
        StringAssert.Contains(relay["prompt"]!.ToString(), "Result 1");
        StringAssert.Contains(relay["prompt"]!.ToString(), "<new-user-message>\nContinue\n</new-user-message>");
        Assert.AreEqual("native", (string?)relay["left"]?["resume"]?["thread_id"]);
        await f.Command("rewind_turn", new JsonObject
        {
            ["session_id"] = thread.Id, ["turn"] = 1, ["mode"] = "conversation",
            ["checkpoint_id"] = relay["left"]!["id"]!.DeepClone(), ["client_id"] = "test"
        });
        await f.WaitUntil(() => thread.Records.Any(e => (string?)e["event"]?["type"] == "relay_undone"));
        Assert.AreEqual("codex", (string?)thread.Meta["provider"]);
        Assert.AreEqual("initial", (string?)thread.Meta["model"]);
        Assert.AreEqual("native", (string?)thread.Meta["resume_cursor"]?["thread_id"]);
        Assert.AreEqual(true, (bool?)thread.Extras["queue_held"]);
        Assert.AreEqual(1, f.Sessions.Timeline(thread).Entries.Count(e => e.Kind == "user_message"));
    }

    [TestMethod]
    public async Task ConversationOnlyRewindForRelayedHistoryPreservesTheOriginalPromptForTheEditor()
    {
        await using var f = new SessionFixture();
        var thread = f.Add("relay", "antigravity");
        AddTurn(thread, 1, "Preserve me");
        AddTurn(thread, 2, "Edit me");
        await f.Host.StartAsync();
        await f.Command("rewind_turn", thread.Id, """{"turn":1,"checkpoint_id":"c2","mode":"conversation","client_id":"c"}""");
        Assert.AreEqual("rewind_completed", (string?)thread.Records[^1]["event"]?["type"]);
        Assert.AreEqual("Edit me", (string?)thread.Records[^1]["event"]?["prefill"]);
        Assert.AreEqual(true, (bool?)thread.Meta["handoff_due"]);
        Assert.IsNull(thread.Meta["resume_cursor"]);
        var timeline = f.Sessions.Timeline(thread);
        Assert.AreEqual(1, timeline.Entries.Count(e => e.Kind == "user_message"));
        Assert.AreEqual("Preserve me", (string?)timeline.Entries.First().Content["text"]);
        var result = await f.Command("fork_thread", Data("""{"id":"relay"}"""));
        var copy = f.Host.Session(result.Required("content"));
        Assert.AreEqual(true, (bool?)copy.Meta["handoff_due"]);
        Assert.IsNull(copy.Meta["pending_fork"]);
    }

    [TestMethod]
    public void TitleAndTranscriptTruncationRespectUnicodeAndExcludeReasoning()
    {
        var longTitle = string.Concat(Enumerable.Repeat("😺", 50));
        Assert.AreEqual(string.Concat(Enumerable.Repeat("😺", 40)) + "…", SessionModule.CleanTitle($"标题： “{longTitle}”"));
        var source = new SessionState("history");
        AddTurn(source, 0, "Original goal");
        source.Records.Insert(2, Data("""{"event":{"type":"item_completed","id":"internal","content":{"kind":"reasoning","text":"hidden reasoning"}}}"""));
        for (int i = 1; i <= 24; i++) AddTurn(source, i, "Continue " + new string('x', 50));
        var relay = SessionModule.RenderRelay(SessionTimeline.Fold(source.Records), "/project", "codex", null, 1000);
        StringAssert.Contains(relay, "## First user message\n\nOriginal goal");
        StringAssert.Contains(relay, "earlier turns elided");
        StringAssert.Contains(relay, "Result 24");
        Assert.IsFalse(relay.Contains("hidden reasoning", StringComparison.Ordinal));
        Assert.IsTrue(relay.Length <= 1000);
    }
}
