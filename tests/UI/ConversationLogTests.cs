using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class ConversationLogTests
{
    private static JsonNode Stored(string json) => new JsonObject { ["event"] = JsonNode.Parse(json) };

    [TestMethod]
    public void CompletingWithAnEarlierTextSnapshotDoesNotEraseStreamedOutput()
    {
        List<JsonNode> records =
        [
            Stored("""{"type":"item_started","id":"a","content":{"kind":"assistant_message","text":"First"}}"""),
            Stored("""{"type":"delta","item_id":"a","kind":"assistant_text","text":" and last"}""")
        ];
        var timeline = new ConversationLog();
        Assert.AreEqual("First and last", timeline.Read("one", "thread", records).Single().Text);
        records.Add(Stored("""{"type":"item_completed","id":"a","content":{"kind":"assistant_message","text":"First"}}"""));
        var completed = timeline.Read("one", "thread", records).Single();
        Assert.AreEqual("First and last", completed.Text);
        Assert.AreEqual(0, completed.Position);
    }

    [TestMethod]
    public void PrependingAHistoryPageReplaysTheFormerOrphanDeltaOnlyOnce()
    {
        var log = new ConversationLog();
        List<JsonNode> events = [Stored("""{"type":"delta","item_id":"cmd1","kind":"command_output","text":"done"}""")];
        Assert.AreEqual("done", log.Read("", "thread", events).Single().Text);
        events.Insert(0, Stored("""{"type":"item_started","id":"cmd1","content":{"kind":"command_execution","command":"dotnet build","output":"start\n"}}"""));
        var merged = log.Read("", "thread", events).Single();
        Assert.AreEqual("start\ndone", merged.Text);
        Assert.AreEqual("dotnet build", (string?)merged.Data["command"]);
    }

    [TestMethod]
    public void RewindRestoresTheChosenBoundaryAndUndoReinstatesItsHistory()
    {
        var records = new List<JsonNode>
        {
            Stored("""{"type":"item_started","id":"user-a","content":{"kind":"user_message","text":"first"}}"""),
            Stored("""{"type":"turn_started","turn_id":"a"}"""),
            Stored("""{"type":"turn_checkpoint","turn_id":"a","checkpoint_id":"point-a"}"""),
            Stored("""{"type":"turn_completed","turn_id":"a","status":"completed"}"""),
            Stored("""{"type":"item_started","id":"user-b","content":{"kind":"user_message","text":"second"}}"""),
            Stored("""{"type":"turn_started","turn_id":"b"}"""),
            Stored("""{"type":"turn_checkpoint","turn_id":"b","checkpoint_id":"point-b"}"""),
            Stored("""{"type":"item_completed","id":"response-b","content":{"kind":"assistant_message","text":"reply"}}""")
        };
        var log = new ConversationLog();
        log.Read("machine", "thread", records);
        Assert.AreEqual("point-b", log.CheckpointFor(4));
        records.Add(Stored("""{"type":"rewind_completed","checkpoint_id":"point-b","mode":"conversation","undo_token":"back"}"""));
        var rewound = log.Read("machine", "thread", records);
        CollectionAssert.AreEqual(new[] { "first", "" }, rewound.Select(item => item.Text).ToArray());
        records.Add(Stored("""{"type":"rewind_undone","checkpoint_id":"point-b"}"""));
        CollectionAssert.AreEqual(new[] { "first", "second", "reply" }, log.Read("machine", "thread", records).Select(item => item.Text).ToArray());
    }

    [TestMethod]
    public void TurnActionsRequireTheRightRecordAndRemainIndependent()
    {
        var log = new ConversationLog();
        var status = JsonNode.Parse("""{"rewind":{"modes":["conversation","files"],"steer_targets":true},"fork_at":{}}""")!;
        var records = new List<JsonNode>
        {
            Stored("""{"type":"item_completed","id":"question","content":{"kind":"user_message","text":"Find it"}}"""),
            Stored("""{"type":"turn_started","turn_id":"take"}"""),
            Stored("""{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"Found it"}}"""),
            Stored("""{"type":"turn_completed","turn_id":"take","status":"completed"}""")
        };
        log.Read("", "id", records);
        Assert.IsNull(log.RewindFor("item//question", status));
        Assert.IsNull(log.ForkFor("item//question", status));
        Assert.IsNotNull(log.ForkFor("item//answer", status));
        records.Add(Stored("""{"type":"turn_checkpoint","turn_id":"take","checkpoint_id":"stored"}"""));
        log.Read("", "id", records);
        var rewind = log.RewindFor("item//question", status)!;
        Assert.AreEqual("stored", rewind.Checkpoint);
        CollectionAssert.AreEqual(new[] { "files" }, rewind.Modes);
        Assert.IsNull(log.RewindFor("item//answer", status));
        records.Add(Stored("""{"type":"item_completed","id":"question2","content":{"kind":"user_message","text":"Again"}}"""));
        records.Add(Stored("""{"type":"steer_requested","request_id":"redirect","text":"Look here"}"""));
        records.Add(Stored("""{"type":"steer_checkpoint","request_id":"redirect","checkpoint_id":"steered"}"""));
        log.Read("", "id", records);
        Assert.IsNull(log.ForkFor("item//answer", status));
        Assert.IsNull(log.RewindFor("steer/redirect", status));
        records.Add(Stored("""{"type":"steer_accepted","request_id":"redirect"}"""));
        log.Read("", "id", records);
        var steer = log.RewindFor("steer/redirect", status)!;
        Assert.AreEqual(1L, steer.Turn);
        Assert.AreEqual("steered", steer.Checkpoint);
        Assert.AreEqual("redirect", steer.Steer);
        CollectionAssert.AreEqual(new[] { "conversation" }, steer.Modes);
        status["rewind"]!["blocked"] = "in_progress";
        Assert.IsTrue(log.RewindFor("steer/redirect", status)!.Blocked);
        records.Add(Stored("""{"type":"checkpoints_cleared"}"""));
        log.Read("", "id", records);
        Assert.IsNull(log.RewindFor("steer/redirect", status));
        Assert.IsNull(log.RewindFor("item//question", status));
    }

    [TestMethod]
    public void MarkdownRendersCodeLiterallyAndLinksAndEmphasisAsSelectableText()
    {
        using var ui = Fuju.Testing.UITest.Mount(() =>
            Workspace.MessageMarkdown("# Results\n\nUse **bold** and [the docs](https://example.com).\n\n```sh\n# shell comment\n```"));
        Assert.IsNotNull(ui.FindByText("Results"));
        Assert.IsNotNull(ui.FindByText("Use bold and the docs."));
        Assert.IsNotNull(ui.FindByText("# shell comment"));
    }

    [TestMethod]
    public void FencedCodeKeepsLongLinesHorizontallyScrollable()
    {
        string line = "const value = " + new string('x', 90);
        using var ui = Fuju.Testing.UITest.Mount(() => Workspace.MessageMarkdown(
            "### Example\n\n```typescript\n" + line + "\n```"), new Fuju.Size(240, 160));
        var code = (Fuju.ScrollViewNode)ui.FindByTestId("markdown-code-viewport");
        Assert.IsTrue(code.MaxScrollOffset.X > 200);
        Assert.AreEqual(26, code.ViewportSize.Height, 1);
        Assert.IsNotNull(ui.FindByText(line));
        Assert.IsFalse(ui.FindAll<Fuju.TextNode>().Any(text => text.Content == "typescript"));
    }

    [TestMethod]
    public void VisualizationUsesNativeTextForContentAndOmitsScriptsAndExternalEmbeds()
    {
        const string page = """
            <style>.gone { display: none } table { color: var(--chart-1) }</style>
            <div>Online <b>volume</b></div><table><tr><td>Basel</td><td>40</td></tr></table>
            <aside class=gone>sensitive</aside><script>script body</script><iframe>external frame</iframe>
            <img src="https://example.invalid/image" alt="External diagram">
            """;
        using var ui = Fuju.Testing.UITest.Mount(() => Workspace.RenderVisual(page, Fuju.Theming.Theme.Light, 540));
        Assert.IsNotNull(ui.FindByText("Online volume"));
        Assert.IsNotNull(ui.FindByText("Basel"));
        Assert.IsNotNull(ui.FindByText("40"));
        Assert.IsNotNull(ui.FindByText("External diagram"));
        ui.ExpectText("sensitive").IsAbsent();
        ui.ExpectText("script body").IsAbsent();
        ui.ExpectText("external frame").IsAbsent();
    }

    [TestMethod]
    public void InlineMathKeepsCopyableSourceAndCodeEscapesStayLiteral()
    {
        const string input = """Inline $x^2$ and \(y+1\), then `$source$`.""";
        using var ui = Fuju.Testing.UITest.Mount(() => Workspace.MessageMarkdown(input));
        var formulas = ui.FindAll<Fuju.TextNode>().SelectMany(node => node.Spans.ToArray())
            .OfType<Fuju.InlineObjectSpan>().Select(span => span.AlternativeText).ToArray();
        CollectionAssert.AreEqual(new[] { "x^2", "y+1" }, formulas);
    }

    [TestMethod]
    public void ComposerPathsUseTheSameMarkdownReferencesAsTheHost()
    {
        Assert.AreEqual(@"[a\[b\].rs](src/has%20space/a%5Bb%5D.rs)", Workspace.FileMention("src/has space/a[b].rs"));
        Assert.AreEqual("[漢字.md](%E6%BC%A2%E5%AD%97.md)", Workspace.FileMention("漢字.md"));
    }

    [TestMethod]
    public void SchedulingRejectsInvalidDurationsAndCalendarOverflow()
    {
        foreach (var text in new[] { "1min", "60m next", "0min never", "2\0h invalid", "+2s invalid", "25:00 invalid", "1:2 invalid",
                                   "999999999999999999999h overflow" })
            Assert.AreEqual(0L, Workspace.ParseScheduledTurn(text, DateTimeOffset.UnixEpoch, TimeZoneInfo.Utc).Due, text);
        Assert.AreEqual(0L, Workspace.ParseScheduledTurn("3:00 next", DateTimeOffset.MaxValue, TimeZoneInfo.Utc).Due);
        Assert.AreEqual(120L, Workspace.ParseScheduledTurn("2min next", DateTimeOffset.UnixEpoch, TimeZoneInfo.Utc).Due);
    }

    [TestMethod]
    public void SchedulingUsesTheSecondOccurrenceOfAWallTimeAfterTheFirstHasPassed()
    {
        var zone = TimeZoneInfo.FindSystemTimeZoneById("America/New_York");
        var afterFirst = new DateTimeOffset(2025, 11, 2, 1, 50, 0, TimeSpan.FromHours(-4));
        var second = Workspace.ParseScheduledTurn("1:30 continue review", afterFirst, zone);
        Assert.AreEqual(new DateTimeOffset(2025, 11, 2, 1, 30, 0, TimeSpan.FromHours(-5)).ToUnixTimeSeconds(), second.Due);
        Assert.AreEqual("continue review", second.Body);
        Assert.AreEqual("2:30", Workspace.ParseScheduledTurn("2:30 continue", new DateTimeOffset(2025, 3, 9, 1, 30, 0, TimeSpan.FromHours(-5)), zone).Skipped);
    }
}
