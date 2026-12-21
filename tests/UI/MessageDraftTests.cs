using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class MessageDraftTests
{
    [TestMethod]
    public void ACheckoutLockDuringATurnAllowsQueueAndSteerButNoReadOnlyOrIncompleteMessage()
    {
        var status = new JsonObject
        {
            ["running_turn"] = new JsonObject { ["turn"] = 1 },
            ["checkout_blocked"] = true,
            ["supports_steering"] = true
        };
        var draft = new MessageDraft("follow up");
        Assert.IsTrue(draft.CanSubmit(status));
        status["supports_steering"] = false;
        Assert.IsTrue(draft.CanSubmit(status));
        status["conversation_read_only"] = true;
        Assert.IsFalse(draft.CanSubmit(status));
        status["conversation_read_only"] = false;
        draft.SelectingFiles.Value = true;
        Assert.IsFalse(draft.CanSubmit(status));
        draft.SelectingFiles.Value = false;
        draft.Edit(" ");
        Assert.IsFalse(draft.CanSubmit(status));
        status["terminal_contexts"] = new JsonArray(new JsonObject { ["id"] = 2 });
        Assert.IsTrue(draft.CanSubmit(status));
        status.Remove("terminal_contexts");
        status["review_comment_drafts"] = new JsonArray(new JsonObject { ["text"] = "Review" });
        Assert.IsTrue(draft.CanSubmit(status));
    }

    [TestMethod]
    public void SharedChangesRespectLocalTypingCompositionAndDictation()
    {
        var draft = new MessageDraft("seed");
        draft.Synchronize("phone", false);
        Assert.AreEqual("phone", draft.Text.Value);
        draft.Edit("phone and local");
        draft.Synchronize("older echo", false);
        Assert.AreEqual("phone and local", draft.Text.Value);
        draft.Synchronize("phone and local", false);
        draft.Synchronize("external", true);
        Assert.AreEqual("phone and local", draft.Text.Value);
        draft.FinishSpeech = _ => Assert.Fail();
        draft.Synchronize("external", false);
        Assert.AreEqual("phone and local", draft.Text.Value);
        draft.FinishSpeech = null;
        draft.Synchronize("external", false);
        Assert.AreEqual("external", draft.Text.Value);
    }

    [TestMethod]
    public void LateInitialSnapshotDoesNotReplaceLocalTyping()
    {
        var draft = new MessageDraft();
        draft.Edit("started before reconnect");
        draft.Synchronize("earlier text", false);
        Assert.AreEqual("started before reconnect", draft.Text.Value);
    }

    [TestMethod]
    public void ARevertedEditSurvivesTheEarlierWriteEchoAndMissingMetadata()
    {
        var draft = new MessageDraft("");
        draft.Edit("changed");
        draft.Edit("");
        draft.Synchronize(null, false);
        draft.Synchronize("changed", false);
        Assert.AreEqual("", draft.Text.Value);
        draft.Synchronize("", false);
        draft.Synchronize("on phone", false);
        Assert.AreEqual("on phone", draft.Text.Value);
    }

    [TestMethod]
    public void AcknowledgementClearsOnlyTheSentVersionAndAttachments()
    {
        var draft = new MessageDraft("word");
        var sent = new MessageFile("one", "first", true, true);
        var later = new MessageFile("two", "second", true, true);
        draft.Files.Add(sent);
        int version = draft.TextVersion;
        draft.Edit("different");
        draft.Edit("word");
        draft.Files.Add(later);
        draft.Complete(version, [sent]);
        Assert.AreEqual("word", draft.Text.Value);
        CollectionAssert.AreEqual(new[] { later }, draft.Files);
        draft.Complete(draft.TextVersion, [later]);
        Assert.AreEqual("", draft.Text.Value);
        Assert.IsEmpty(draft.Files);
    }

    [TestMethod]
    public void QueueEditWaitsForBothAcceptanceAndRemovalAndNeverRefillsAnInFlightTurn()
    {
        var held = JsonNode.Parse("""{"id":7,"editable":true,"text":"queued"}""")!;
        var edit = new PendingQueueEdit(7, "queued");
        Assert.IsNull(edit.Observe([]));
        edit.Accepted = true;
        Assert.IsNull(edit.Observe([held]));
        Assert.AreEqual("queued", edit.Observe([]));
        Assert.IsNull(edit.Observe([]));

        var raced = new PendingQueueEdit(7, "queued");
        held["editable"] = false;
        Assert.IsNull(raced.Observe([held]));
        raced.Accepted = true;
        Assert.IsNull(raced.Observe([]));
        Assert.IsTrue(raced.Finished);
    }

    [TestMethod]
    public void TurnPayloadSeparatesWholeFilesFromPathsAndPreservesAttachmentOnlyMessages()
    {
        var image = new MessageFile("figure.png", "uploads/figure.png", true, true);
        var folder = new MessageFile("folder", "/project/folder", false, false);
        var single = MessageDraft.Payload("session", "", [image]);
        Assert.IsTrue(JsonNode.DeepEquals(single, JsonNode.Parse("""
            {"session_id":"session","text":"","attachment_paths":["uploads/figure.png"]}
            """)));
        var mixed = MessageDraft.Payload("session", "Check", [image, folder]);
        Assert.AreEqual("Check\n\n/project/folder", (string?)mixed["text"]);
        Assert.AreEqual(1, mixed["attachment_paths"]!.AsArray().Count);
        Assert.AreEqual("/project/folder", (string?)MessageDraft.Payload("session", "", [folder])["text"]);
    }
}
