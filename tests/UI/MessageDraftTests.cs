using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class MessageDraftTests
{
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
