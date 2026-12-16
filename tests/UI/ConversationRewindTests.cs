using System.Text.Json.Nodes;
using Fuju;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ConversationRewindTests
{
    private static readonly string[] History =
    [
        """{"type":"item_completed","id":"a","content":{"kind":"user_message","text":"Initial plan"}}""",
        """{"type":"turn_started","turn_id":"one"}""",
        """{"type":"turn_checkpoint","turn_id":"one","checkpoint_id":"c1"}""",
        """{"type":"turn_completed","turn_id":"one","status":"completed"}""",
        """{"type":"item_completed","id":"b","content":{"kind":"user_message","text":"Build an index"}}""",
        """{"type":"turn_started","turn_id":"two"}""",
        """{"type":"turn_checkpoint","turn_id":"two","checkpoint_id":"c2"}""",
        """{"type":"item_completed","id":"command","content":{"kind":"command_execution","status":"completed","command":"pwd"}}""",
        """{"type":"item_completed","id":"reply","content":{"kind":"assistant_message","text":"Entry added"}}""",
        """{"type":"turn_completed","turn_id":"two","status":"completed"}"""
    ];

    private const string Branch =
        """{"type":"rewind_completed","checkpoint_id":"c2","mode":"conversation","later_history":"branch","undo_token":"original"}""";

    [TestMethod]
    public void NoFilesSuppressesOnlyExplicitlyEmptyFilePreviews()
    {
        static bool Empty(string json) => Workspace.NoRewindFiles(JsonNode.Parse(json));
        Assert.IsTrue(Empty("""{"type":"refused","content":{"reason":"nothing_to_restore"}}"""));
        Assert.IsTrue(Empty("""{"type":"ready","content":{"files":{"files":[]}}}"""));
        Assert.IsFalse(Empty("""{"type":"refused","content":{"reason":"process_gone"}}"""));
        Assert.IsFalse(Empty("""{"type":"ready","content":{"files":{"files":[]},"conflicts":[{"path":"foo"}]}}"""));
        Assert.IsFalse(Empty("""{"type":"ready","content":{"files":{"files":[{"path":"bar"}]}}}"""));
        Assert.IsFalse(Empty("""{"type":"ready","content":{}}"""));
        Assert.IsFalse(Workspace.NoRewindFiles(null));
    }

    [TestMethod]
    public void ConfirmationCountsPromptsAndKeepsTheConversationOnCancel()
    {
        using var fixture = new TimelineFixture(("origin", History));
        var app = fixture.App;
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "chat-message/0/a") != null);
        app.Click(app.Within("chat-message/0/a").FindByLabel("Rewind to here…"));
        app.Click(app.FindByText("Conversation only"));
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "rewind-confirm") != null);
        Assert.IsNotNull(app.FindByText("Removes this message and everything after it (2 turns)."));
        Assert.IsNotNull(app.FindByText("The message goes back into the composer."));
        app.Press(Key.Escape);
        app.Expect("rewind-confirm").IsAbsent();
        Assert.IsNotNull(app.FindByTestId("chat-message/8/reply"));
    }

    [TestMethod]
    public void RetainedHistoryOpensInASeparateRealThreadAfterUndoCloses()
    {
        using var fixture = new TimelineFixture(("origin", [.. History, Branch,
            """{"type":"item_completed","id":"new","content":{"kind":"user_message","text":"Keep this branch"}}"""]));
        var app = fixture.App;
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "rewind-open_branch") != null);
        app.Expect("chat-message/8/reply").IsAbsent();
        app.Expect("rewind-return_to_branch").IsAbsent();
        app.Click(app.FindByLabel("Branched from here"));
        Assert.IsNotNull(app.FindByText("Build an index"));
        Assert.IsNotNull(app.FindByText("1 tool call"));
        Assert.IsNotNull(app.FindByText("Entry added"));
        app.Click("rewind-open_branch");
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "chat-message/8/reply") != null);
        Assert.AreEqual("Thread • origin (fork)", ((TextNode)app.FindByTestId("header-thread-title")).Content);
        app.Expect("rewind-open_branch").IsAbsent();
        fixture.Shell.RequestThread("origin", null);
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "rewind-open_branch") != null);
        app.Expect("chat-message/8/reply").IsAbsent();
    }

    [TestMethod]
    public void ActiveUndoAndFailureReasonsRemainVisibleBesideTheHistory()
    {
        using var fixture = new TimelineFixture(("origin", [.. History, Branch,
            """{"type":"rewind_undo_failed","checkpoint_id":"c2","failure":{"reason":"busy","detail":"still processing"}}""",
            """{"type":"rewind_failed","checkpoint_id":"c1","failure":{"reason":"conversation_changed"}}"""]));
        var app = fixture.App;
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "rewind-return_to_branch") != null);
        Assert.IsNotNull(app.FindByText("Undoing the rewind failed: Codex still has input waiting. (still processing)"));
        Assert.IsNotNull(app.FindByText("Rewind failed: the conversation changed in the meantime."));
        app.Expect("rewind-open_branch").IsAbsent();
    }
}
