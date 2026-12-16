using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SessionIntegrationTests
{
    [TestMethod]
    public async Task FailedWorktreeDoesNotLeaveAnUnsentTurnForTheLocalCheckout()
    {
        await using var f = new SessionFixture();
        f.Host.Settings["providers"] = new JsonObject
        {
            ["claude"] = new JsonObject { ["binary_path"] = Path.Combine(f.Project, "absent-agent") }
        };
        f.Host.Register(new SourceControlModule()).Register(new ProviderModule());
        await f.Host.StartAsync();
        var id = await f.Draft();
        var state = f.Host.Session(id);
        await f.Command("set_draft_text", id, """{"text":"New worktree only"}""");
        await f.Command("set_draft_workspace", id, """{"mode":{"kind":"new_worktree","base":"main"}}""");
        var error = await Assert.ThrowsAsync<ProtocolException>(() =>
            f.Command("send_turn", id, """{"text":"New worktree only","attachment_paths":[]}"""));
        Assert.AreEqual("worktree_add", error.Code);
        Assert.AreEqual("New worktree only", (string?)state.Meta["draft_text"]);
        Assert.AreEqual("local_checkout", (string?)state.Status["draft_workspace"]?["kind"]);
        Assert.IsFalse((bool?)state.Status["preparing_worktree"] == true);
        Assert.IsEmpty(state.Records);
        await f.Command("send_turn", id, """{"text":"Only the local message","attachment_paths":[]}""");
        await f.WaitUntil(() => state.Records.Any(row => (string?)row["event"]?["type"] == "provider_start_failed"));
        Assert.AreEqual(f.Project, state.Cwd);
        Assert.AreEqual("Only the local message", (string?)state.Extras["queue"]!.AsArray().Single()?["text"]);
    }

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
        Assert.AreEqual(WorkspaceAccess.LocalPath(repo.Root), (string?)state.Meta["worktree"]?["root_project_path"]);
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
        Assert.AreEqual(source.Records.Count + 1, fork.Records.Count);
        Assert.AreEqual("checkpoints_cleared", (string?)fork.Records[^1]["event"]?["type"]);
        Assert.IsTrue(f.Sessions.Timeline(fork).Turns.All(turn => turn.Checkpoint == null));
        Assert.AreNotSame(source.Records[0], fork.Records[0]);
        var result = await f.Command("fork_thread", Data("""{"id":"source","at":{"turn":0,"checkpoint_id":"c1"}}"""));
        var clone = f.Host.Session(result.Required("content"));
        Assert.AreEqual("c2", (string?)clone.Meta["pending_fork"]?["before"]?["checkpoint_id"]);
        Assert.AreEqual(1, f.Sessions.Timeline(clone).Turns.Count);
        Assert.AreEqual(6, clone.Records.Count);
        foreach (var at in new JsonObject?[] { null, new() { ["turn"] = 0 } })
        {
            var nested = await f.Command("fork_thread", new JsonObject { ["id"] = clone.Id, ["at"] = at });
            var copy = f.Host.Session(nested.Required("content"));
            Assert.AreEqual("c2", (string?)copy.Meta["pending_fork"]?["before"]?["checkpoint_id"]);
            Assert.AreEqual(clone.Id, (string?)copy.Meta["fork_origin"]?["thread_id"]);
            Assert.IsNull(f.Sessions.Timeline(copy).Current?.Checkpoint);
        }
        Assert.AreEqual("c1", f.Sessions.Timeline(source).Turns[0].Checkpoint);
        await Assert.ThrowsAsync<ProtocolException>(() =>
            f.Command("fork_thread", Data("""{"id":"source","at":{"turn":0,"checkpoint_id":"changed"}}""")));
        var refused = await Assert.ThrowsAsync<ProtocolException>(() =>
            f.Command("rewind_turn", "source", """{"turn":0,"checkpoint_id":"changed","mode":"conversation"}"""));
        Assert.AreEqual("rewind_unavailable", refused.Code);
        var stale = await Assert.ThrowsAsync<ProtocolException>(() =>
            f.Command("rewind_turn", "source", """{"turn":0,"checkpoint_id":"c1","last_seen_checkpoint":"c1","mode":"conversation"}"""));
        Assert.AreEqual("rewind_unavailable", stale.Code);
        var preview = await f.Command("preview_rewind", "source", """{"turn":0,"mode":"conversation"}""");
        Assert.AreEqual("unsupported", (string?)preview["content"]?["content"]?["reason"]);
    }

    [TestMethod]
    public async Task AReopenedBranchKeepsItsCheckpointsWhileAnOrdinaryForkDropsBranchOwnership()
    {
        await using var f = new SessionFixture();
        var source = f.Add("source", "pi");
        source.Meta["resume_cursor"] = Data("""{"session_id":"native"}""");
        AddTurn(source, 1);
        AddTurn(source, 2);
        AddTurn(source, 3);
        source.Records.Add(Data("""
            {"event":{"type":"rewind_completed","checkpoint_id":"c2","mode":"conversation",
                       "prefill":"Prompt 2","undo_token":"earlier","later_history":"branch"}}
            """));
        const string open = """{"turn":1,"checkpoint_id":"c2"}""";
        await f.Host.StartAsync();
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("open_rewound_branch", "source", open));
        await f.Host.OnHostAsync(() =>
        {
            AddTurn(source, 4);
            f.Sessions.Restore(source);
        });
        var original = source.Records.Count;
        var result = await f.Command("open_rewound_branch", "source", open);
        var branch = f.Host.Session(result.Required("content"));
        Assert.AreEqual("earlier", (string?)branch.Meta["pending_fork"]?["branch"]?["token"]);
        Assert.AreEqual("earlier", (string?)branch.Meta["fork_origin"]?["branch"]);
        Assert.AreEqual("rewind_undo_closed", (string?)branch.Records[^1]["event"]?["type"]);
        var history = f.Sessions.Timeline(branch);
        Assert.AreEqual(3, history.Turns.Count);
        Assert.AreEqual("c2", history.Turns[1].Checkpoint);
        Assert.AreEqual("c3", history.Turns[2].Checkpoint);
        Assert.AreEqual(original, source.Records.Count);
        Assert.AreEqual(branch.Id, (await f.Command("open_rewound_branch", "source", open)).Required("content"));
        var fork = f.Host.Session((await f.Command("fork_thread", Data("""
            {"id":"source","at":{"turn":1,"checkpoint_id":"c4"}}
            """))).Required("content"));
        Assert.IsTrue(f.Sessions.Timeline(fork).Entries.All(entry => entry.Branch == null));
        await Assert.ThrowsAsync<ProtocolException>(() => f.Command("open_rewound_branch", fork.Id, open));
    }

    [TestMethod]
    public async Task AFailedRewindCannotReleaseAHeldImportedQueue()
    {
        await using var f = new SessionFixture();
        var source = f.Add("source");
        source.Meta["resume_cursor"] = Data("""{"thread_id":"native"}""");
        AddTurn(source, 1);
        source.Extras["queue"] = new JsonArray(Data("""{"id":1,"text":"still held","origin":"human","delivery_key":"legacy"}"""));
        source.Extras["queue_held"] = true;
        await f.Host.StartAsync();
        await f.Command("rewind_turn", "source", """{"turn":0,"mode":"conversation"}""");
        await f.WaitUntil(() => source.Records.Any(row => (string?)row["event"]?["type"] == "rewind_failed"));
        Assert.AreEqual(true, (bool?)source.Extras["queue_held"]);
        Assert.AreEqual("still held", (string?)source.Extras["queue"]?[0]?["text"]);
    }

    [TestMethod]
    public async Task JournalPreviewAndFileRewindWorkWithoutAnInstalledHarness()
    {
        await using var f = new SessionFixture();
        var source = f.Add("source", "antigravity");
        AddTurn(source, 1);
        AddTurn(source, 2);
        string changed = Path.Combine(f.Project, "notes");
        string added = Path.Combine(f.Project, "extra");
        var journal = new Tcode.Host.Providers.AntigravityJournal(f.Host.DataDirectory, source.Id);
        await File.WriteAllTextAsync(changed, "changed");
        await journal.RecordAsync("c1", changed, "before", "changed", true);
        await File.WriteAllTextAsync(added, "new");
        await journal.RecordAsync("c2", added, null, "new", true);
        await f.Host.StartAsync();
        const string request = """{"turn":0,"mode":"files_and_conversation","checkpoint_id":"c1"}""";
        var preview = await f.Command("preview_rewind", source.Id, request);
        Assert.AreEqual("ready", (string?)preview["content"]?["type"]);
        Assert.AreEqual(2, preview["content"]?["content"]?["files"]?["files"]?.AsArray().Count);
        Assert.AreEqual("changed", await File.ReadAllTextAsync(changed));
        Assert.IsTrue(File.Exists(added));
        await f.Command("rewind_turn", source.Id, request);
        await f.WaitUntil(() => (string?)source.Records[^1]["event"]?["type"] == "rewind_completed");
        Assert.AreEqual("before", await File.ReadAllTextAsync(changed));
        Assert.IsFalse(File.Exists(added));
        Assert.AreEqual("Prompt 1", (string?)source.Records[^1]["event"]?["prefill"]);
        Assert.AreEqual(true, (bool?)source.Meta["handoff_due"]);
        Assert.AreEqual(0, f.Sessions.Timeline(source).TurnMarks().Count);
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
        var editor = new HostPeer("editor");
        List<JsonObject> received = [], other = [];
        HostCall Watch(HostPeer peer) => new(peer, "session_status", new JsonObject { ["session_id"] = thread.Id });
        var first = await f.Host.OnHostAsync(() => f.Host.Subscribe(Watch(editor), received.Add));
        var second = await f.Host.OnHostAsync(() => f.Host.Subscribe(Watch(new HostPeer("viewer")), other.Add));
        try
        {
            await f.Command("rewind_turn", Data("""{"session_id":"relay","turn":1,"checkpoint_id":"c2","mode":"conversation","client_id":"c"}"""), editor);
        }
        finally
        {
            await f.Host.OnHostAsync(() => { first.Dispose(); second.Dispose(); });
        }
        var prefill = received.Single(e => (string?)e["type"] == "rewind_prefill")["content"];
        Assert.AreEqual("c", (string?)prefill?["client_id"]);
        Assert.AreEqual("Edit me", (string?)prefill?["text"]);
        Assert.IsFalse(other.Any(e => (string?)e["type"] == "rewind_prefill"));
        Assert.IsTrue(other.Count > 0);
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
    public async Task ARelayedHistoryCanRewindAcrossItsOwnHandoff()
    {
        await using var f = new SessionFixture();
        var state = f.Add("handoff", "antigravity");
        state.Meta["resume_cursor"] = Data("""{"session_id":"latest"}""");
        AddTurn(state, 1);
        state.Records.Add(Data("""
            {"event":{"type":"provider_relay","from_provider":"antigravity","to_provider":"antigravity",
                      "from_model":"first","to_model":"first","prompt":"Carried context"}}
            """));
        AddTurn(state, 2);
        await f.Host.StartAsync();
        var result = await f.Command("fork_thread", Data("""{"id":"handoff","at":{"turn":0,"checkpoint_id":"c1"}}"""));
        var fork = f.Host.Session(result.Required("content"));
        Assert.AreEqual(true, (bool?)fork.Meta["handoff_due"]);
        Assert.AreEqual(1, f.Sessions.Timeline(fork).TurnMarks().Count);
        await f.Command("rewind_turn", "handoff", """{"turn":0,"mode":"conversation","checkpoint_id":"c1"}""");
        Assert.AreEqual("Prompt 1", (string?)state.Records[^1]["event"]?["prefill"]);
        Assert.IsEmpty(f.Sessions.Timeline(state).TurnMarks());
    }

    [TestMethod]
    public async Task AStoredThreadRecoversAroundBadRowsAndRetainsItsQueueAfterReopening()
    {
        using var profile = new TemporaryProfile();
        string folder = Directory.CreateDirectory(Path.Combine(profile.Root, "repo")).FullName;
        string path = Path.Combine(profile.Root, "legacy.jsonl");
        long at = Wire.Now;
        var source = $$$$"""
            {"ts":{{{{at}}}},"event":{"type":"item_completed","id":"human","content":{"kind":"user_message","text":"继续"}}}
            {"ts":{{{{at}}}},"event":{"type":"turn_started","turn_id":"run"}}
            {"ts":{{{{at}}}},"event":{"type":"item_completed","id":"item","content":"bad legacy payload"}}
            {"ts":{{{{at}}}},"event":{"type":"item_completed","id":"unknown","content":{"kind":"assistant_message","text":[]}}}
            {"ts":{{{{at}}}},"event":{"type":false}}
            {"ts":{{{{at}}}},"event":{"type":"turn_changes_updated","completeness":17}}
            {"ts":{{{{at}}}},"event":{"type":"provider_start_failed","status":{}}}
            {"ts":{{{{at}}}},"event":{"type":"rewind_completed","relay":[]}}
            {"ts":{{{{at}}}},"event":{"type":"future_event","content":{"kind":1}}}
            {"ts":{{{{at}}}},"event":{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"继续检查"}}}
            {"ts":{{{{at}}}},"event":{"type":"turn_completed","turn_id":"run","status":"completed","usage":null}}
            """;
        var index = new JsonObject
        {
            ["projects"] = new JsonArray(new JsonObject { ["id"] = "repo", ["root"] = folder, ["name"] = "Workspace" }),
            ["sessions"] = new JsonArray(new JsonObject
            {
                ["id"] = "legacy", ["title"] = "Notes", ["cwd"] = folder, ["provider"] = "codex",
                ["project_id"] = "repo", ["updated_at"] = at / 1000, ["created_at"] = at / 1000
            })
        };
        await File.WriteAllTextAsync(Path.Combine(profile.Root, "sessions.json"), index.ToJsonString());
        await File.WriteAllTextAsync(path, source);
        var due = at / 1000 + 7200;
        for (int run = 0; run < 2; run++)
        {
            await using var host = new HostRuntime(profile.Root);
            await ProfileStore.OpenAsync(host);
            var module = new SessionModule(Path.Combine(profile.Root, "scratch"));
            host.Register(new HistoryModule()).Register(module);
            await host.StartAsync();
            var session = host.Session("legacy");
            var timeline = module.Timeline(session);
            Assert.AreEqual(11, timeline.Count);
            Assert.AreEqual(6, timeline.Entries.Count(entry => entry.Kind == "unreadable_record"));
            Assert.IsTrue(timeline.Entries.Any(entry => entry.Kind == "future_event"));
            Assert.AreEqual("继续检查", (string?)timeline.Last("answer")?.Content["text"]);
            Assert.AreEqual("继续", (string?)timeline.TurnMarks()[0]?["message"]);
            var request = new JsonObject
            {
                ["session_id"] = "legacy", ["text"] = "after reconnect", ["attachment_paths"] = new JsonArray(),
                ["due"] = new JsonObject { ["at_unix_secs"] = due }
            };
            await host.InvokeAsync(new("client-" + run, "desktop"), "command", "schedule_turn", request, key: "same-request");
            var pending = session.Extras["queue"]!.AsArray().Single();
            Assert.AreEqual(due * 1000, (long?)pending?["due"]);
            Assert.AreEqual("same-request", (string?)pending?["delivery_key"]);
            Assert.AreEqual("after reconnect", (string?)pending?["text"]);
        }
        Assert.AreEqual(source, await File.ReadAllTextAsync(path));
    }

    [TestMethod]
    public void RegeneratedTitlesUseTheFirstGoalAndMostRecentDialogueWithinTheUnicodeBudget()
    {
        var history = new SessionTimeline();
        void Add(string id, string kind, string text, params string[] files)
        {
            var content = new JsonObject
            {
                ["kind"] = kind, ["text"] = text,
                ["attachments"] = new JsonArray(files.Select(p => JsonValue.Create(p)).ToArray())
            };
            history.Apply(new()
            {
                ["event"] = new JsonObject { ["type"] = "item_completed", ["id"] = id, ["content"] = content }
            });
        }
        Add("one", "user_message", "Analyze the status view " + new string('界', 3000), "first.png");
        Add("private", "reasoning", "Exclude this reasoning");
        Add("middle", "assistant_message", new string('x', 20000));
        Add("latest", "user_message", "Fix scrolling", "a.png", "b.png", "c.png", "d.png");
        Add("answer", "assistant_message", "Keep the active row visible");
        var (text, paths) = SessionModule.TitleContext(history);
        StringAssert.StartsWith(text, "USER:\nAnalyze the status view ");
        StringAssert.Contains(text, "[Earlier content truncated]");
        StringAssert.Contains(text, "USER:\nFix scrolling");
        StringAssert.EndsWith(text, "ASSISTANT:\nKeep the active row visible");
        Assert.IsFalse(text.Contains("Exclude this reasoning", StringComparison.Ordinal));
        Assert.IsTrue(text.Length <= 8000);
        CollectionAssert.AreEqual(new[] { "first.png", "d.png", "c.png", "b.png" }, paths.Select(p => p!.ToString()).ToArray());
    }

    [TestMethod]
    public async Task MissingTitleImagesReportTheirPathWithoutDroppingTheRemainingImages()
    {
        await using var f = new SessionFixture();
        var state = f.Add("images");
        f.Host.Topic("runtime_events", _ => (JsonObject?)null);
        await f.Host.StartAsync();
        string retained = Path.Combine(f.Project, "retained.png");
        string missing = Path.Combine(f.Project, "missing.png");
        await File.WriteAllBytesAsync(retained, [137, 80, 78, 71]);
        List<JsonObject> events = [];
        var images = await f.Host.OnHostAsync(async () =>
        {
            using var token = f.Host.Subscribe(new HostCall(HostPeer.Local, "runtime_events", new()), events.Add);
            return await f.Sessions.TitleAttachments(HostPeer.Local,
                new JsonArray(Path.Combine(f.Project, "missing.txt"), missing, retained), state.Id, default);
        });
        Assert.AreEqual(retained, (string?)images.Single()?["source_path"]);
        var warning = events.Single()["content"]?["content"];
        Assert.AreEqual("title_attachment_unreadable", (string?)warning?["type"]);
        Assert.AreEqual(missing, (string?)warning?["content"]?["path"]);
    }

    [TestMethod]
    public void ALongOpeningAndAnOversizedLastTurnKeepBothEndsOfTheHandoff()
    {
        var source = new SessionState("history");
        var large = string.Concat(Enumerable.Repeat("🚆", 1200));
        AddTurn(source, 0, $"Original destination {large} via Lausanne");
        AddTurn(source, 1, "Unrelated detour");
        AddTurn(source, 2, $"Latest request {large} last constraint");
        var relay = SessionModule.RenderRelay(SessionTimeline.Fold(source.Records), "/project", "claude_code", null, 900);
        StringAssert.Contains(relay, "Original destination");
        StringAssert.Contains(relay, "via Lausanne");
        StringAssert.Contains(relay, "earlier turns elided");
        Assert.DoesNotContain("Unrelated detour", relay);
        StringAssert.Contains(relay, "Latest request");
        StringAssert.Contains(relay, "last constraint");
        StringAssert.Contains(relay, "Result 2");
        StringAssert.EndsWith(relay, "This is where the previous agent left off.\n");
        Assert.IsTrue(relay.EnumerateRunes().Count() <= 900);
        Assert.DoesNotContain(0xfffd, relay.EnumerateRunes().Select(r => r.Value));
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
