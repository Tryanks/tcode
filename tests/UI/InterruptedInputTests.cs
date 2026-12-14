using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class InterruptedInputTests
{
    [TestMethod]
    public async Task UnsentTextAndAttachmentsAreRecoveredBesideCurrentTyping()
    {
        var messages = JsonNode.Parse("""
            [
              {"text":"queued first","attachments":[
                {"source_path":"C:\\folder\\notes.md","media_type":"text/markdown","data_base64":"YQ=="},
                {"media_type":"image/png","data_base64":"iVBORw=="}]},
              {"text":"   ","attachments":[
                {"source_path":"C:\\folder\\notes.md","media_type":"text/markdown","data_base64":"YQ=="},
                {"media_type":"image/jpeg","source_path":"/remote/empty.jpg","data_base64":"???"}]},
              {"text":"second","attachments":[
                {"source_path":"/remote/valid-image","media_type":"image/jpeg","data_base64":"/9g="},
                {"media_type":"application/pdf","data_base64":"JVBERg=="}]}
            ]
            """)!.AsArray();
        var recovered = ReturnedInput.Read(messages);
        var draft = new MessageDraft("typed locally");
        Assert.AreEqual("typed locally\n\nqueued first\n\nsecond", draft.Append(recovered.Text));
        Assert.AreEqual(new MessageFile("notes.md", @"C:\folder\notes.md", true, false), recovered.Files.Single());
        CollectionAssert.AreEqual(new[] { "attachment.png", "valid-image.jpg", "attachment.pdf" },
            recovered.Uploads.Select(file => file.Name).ToArray());
        CollectionAssert.AreEqual(new byte[] { 137, 80, 78, 71 }, await recovered.Uploads[0].ReadAllBytesAsync());
        Assert.AreEqual("empty.jpg", recovered.Errors.Single().Name);
    }

    [TestMethod]
    public void TimeoutsUseTheFirstLocalObservationAndResetForEachStop()
    {
        var stops = new PendingStops();
        var status = JsonNode.Parse("""
            {"stopping":true,"stopping_since":18446744073709551615,
             "background_tasks":[{"task":{"id":"cmd-1"},"stopping_since":3,"ended":false}]}
            """)!;
        var start = stops.Observe(status, 60000);
        Assert.AreEqual(2, start.Count);
        var turn = stops.Find()!;
        var background = stops.Find("cmd-1")!;
        Assert.AreEqual(15000, turn.Remaining(60000));
        Assert.AreEqual(0, stops.Observe(status, 74999).Count);
        Assert.AreEqual(1, stops.Find()!.Remaining(74999));
        Assert.AreEqual(0, stops.Find()!.Remaining(75000));
        status["stopping_since"] = 123;
        var fresh = stops.Observe(status, 76000).Single();
        Assert.AreNotSame(turn, fresh);
        Assert.AreEqual(15000, fresh.Remaining(76000));
        Assert.AreSame(background, stops.Find("cmd-1"));
        status["stopping"] = false;
        status["background_tasks"]![0]!["ended"] = true;
        stops.Observe(status, 76001);
        Assert.IsNull(stops.Find());
        Assert.IsNull(stops.Find("cmd-1"));
    }
}
