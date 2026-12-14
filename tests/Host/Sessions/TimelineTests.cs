using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class TimelineTests
{
    private static JsonObject Record(string json) => JsonNode.Parse(json)!.AsObject();

    [TestMethod]
    public void WindowSuffixesDoNotProduceSpuriousModelChanges()
    {
        var timeline = SessionTimeline.Fold([
            Record("""{"event":{"type":"session_started","model":"alpha[1m]"}}"""),
            Record("""{"event":{"type":"turn_started","turn_id":"one"}}"""),
            Record("""{"event":{"type":"served_model","model":"alpha"}}"""),
            Record("""{"event":{"type":"served_model","model":"alpha[2M]"}}""")
        ]);
        Assert.IsEmpty(timeline.Entries);
        Assert.AreEqual("alpha[2M]", timeline.Current!.ServedModel);
        timeline.Apply(Record("""{"event":{"type":"served_model","model":"beta[1m]"}}"""));
        Assert.AreEqual("beta[1m]", (string?)timeline.Entries.Single().Event["model"]);
    }

    [TestMethod]
    public void FileFragmentsPreserveNewlinesAndYieldToExactTurnSnapshots()
    {
        var timeline = new SessionTimeline();
        timeline.Apply(Record("""{"event":{"type":"turn_started","turn_id":"one"}}"""));
        void Finish(string id, string kind, string diff)
        {
            var change = new JsonObject { ["path"] = "file.txt", ["kind"] = kind, ["diff"] = diff };
            var item = new JsonObject { ["kind"] = "file_change", ["changes"] = new JsonArray(change), ["status"] = "completed" };
            timeline.Apply(new() { ["event"] = new JsonObject { ["type"] = "item_completed", ["id"] = id, ["content"] = item } });
        }
        Finish("a", "create", "first\n");
        Finish("b", "modify", "second");
        Finish("c", "modify", "third\n");
        var changes = timeline.Current!.Changes!;
        Assert.AreEqual("partial", (string?)changes["completeness"]);
        Assert.AreEqual("modify", (string?)changes["changes"]?[0]?["kind"]);
        Assert.AreEqual("first\nsecond\nthird\n", (string?)changes["changes"]?[0]?["diff"]);
        timeline.Apply(Record("""
            {"event":{"type":"turn_changes_updated","turn_id":"one","completeness":"exact","changes":[{"path":"file.txt","kind":"create","diff":"combined"}]}}
            """));
        Finish("d", "delete", "late");
        Assert.AreEqual("exact", (string?)timeline.Current.Changes?["completeness"]);
        Assert.AreEqual("combined", (string?)timeline.Current.Changes?["changes"]?[0]?["diff"]);
    }

    [TestMethod]
    public void ProvidersMayReuseCompletedItemIdsInLaterTurnsEvenWithoutTimestamps()
    {
        var timeline = new SessionTimeline();
        for (int turn = 0; turn < 3; turn++)
        {
            var user = Record("""{"event":{"type":"item_completed","id":"prompt","content":{"kind":"user_message","text":"continue"}}}""");
            var reply = Record("""{"event":{"type":"item_completed","id":"reply","content":{"kind":"assistant_message","text":"ok"}}}""");
            if (turn == 0) reply["ts"] = 100;
            timeline.Apply(user);
            timeline.Apply(Record("""{"event":{"type":"turn_started","turn_id":"one"}}"""));
            timeline.Apply(reply);
            timeline.Apply(Record("""{"event":{"type":"turn_completed","turn_id":"one","status":"completed"}}"""));
            Assert.AreEqual(turn, timeline.Last("reply")!.Turn);
            Assert.AreEqual(turn * 4 + 3, timeline.Current!.EndRow);
        }
        Assert.AreEqual(3, timeline.Turns.Count);
        Assert.AreEqual(6, timeline.Entries.Count);
        Assert.AreEqual(100L, timeline.Entries[1].EndedAt);
        Assert.IsNull(timeline.Entries[3].EndedAt);
    }

    [TestMethod]
    public void StreamingReadsIncludeEveryFragmentBetweenSnapshotsAndHandlePlanPromotion()
    {
        var timeline = new SessionTimeline();
        var delta = Record("""{"event":{"type":"delta","kind":"assistant_text","item_id":"reply","text":"正文😺"}}""");
        for (int i = 0; i < 10000; i++) timeline.Apply(delta);
        var entry = timeline.Last("reply")!;
        var text = string.Concat(Enumerable.Repeat("正文😺", 10000));
        Assert.AreEqual(text, (string?)entry.Content["text"]);
        timeline.Apply(delta);
        Assert.AreEqual(text + "正文😺", (string?)entry.Event["content"]?["text"]);
        timeline.Apply(Record("""{"event":{"type":"item_updated","id":"reply","content":{"kind":"plan","markdown":"正文"}}}"""));
        timeline.Apply(delta);
        timeline.Apply(Record("""{"event":{"type":"item_completed","id":"reply","content":{"kind":"plan","markdown":"正文"}}}"""));
        Assert.AreEqual("plan", entry.Kind);
        Assert.AreEqual(text + "正文😺正文😺", (string?)entry.Content["markdown"]);
        Assert.AreEqual("正文😺", (string?)delta["event"]?["text"]);
    }

    [TestMethod]
    public void ReplayedHistoryKeepsFinalTextAndToolTimeWithoutChangingItsSource()
    {
        JsonObject[] source =
        [
            Record("""{"ts":100,"author":{"device_id":"d","name":"Ada"},"origin":"human","event":{"type":"item_completed","id":"u","content":{"kind":"user_message","text":"find   it"}}}"""),
            Record("""{"ts":110,"event":{"type":"turn_started","turn_id":"one"}}"""),
            Record("""{"ts":120,"event":{"type":"item_started","id":"shell","content":{"kind":"command_execution","status":"in_progress","command":"list","output":""}}}"""),
            Record("""{"ts":130,"event":{"type":"item_started","id":"other","content":{"kind":"tool_call","name":"read","status":"in_progress"}}}"""),
            Record("""{"ts":140,"event":{"type":"delta","kind":"command_output","item_id":"shell","text":"first\nsecond"}}"""),
            Record("""{"ts":150,"event":{"type":"item_backgrounded","item_id":"shell"}}"""),
            Record("""{"ts":160,"event":{"type":"item_completed","id":"other","content":{"kind":"tool_call","name":"read","status":"completed"}}}"""),
            Record("""{"ts":170,"event":{"type":"turn_completed","turn_id":"one","status":"completed","usage":{"turn_processed_tokens":7}}}"""),
            Record("""{"ts":175,"event":{"type":"item_completed","id":"u2","content":{"kind":"user_message","text":"again"}}}"""),
            Record("""{"ts":180,"event":{"type":"turn_started","turn_id":"two"}}"""),
            Record("""{"ts":190,"event":{"type":"item_completed","id":"shell","content":{"kind":"command_execution","status":"completed","command":"list","output":"first"}}}"""),
            Record("""{"ts":200,"event":{"type":"turn_completed","turn_id":"two","status":"completed","usage":{"turn_processed_tokens":4}}}""")
        ];
        var history = SessionTimeline.Fold(source);
        var shell = history.Last("shell")!;
        Assert.AreEqual(0, shell.Turn);
        Assert.AreEqual(40L, history.Turns[0].ToolMilliseconds);
        Assert.AreEqual("first\nsecond", (string?)shell.Content["output"]);
        Assert.AreEqual("first", (string?)source[10]["event"]?["content"]?["output"]);
        Assert.AreEqual("Ada", (string?)history.Entries[0].Author?["name"]);
        Assert.AreEqual(11L, (long?)history.Usage?["total_processed_tokens"]);
        var marks = history.TurnMarks();
        Assert.AreEqual(2, marks.Count);
        Assert.AreEqual(2, (int?)marks[0]?["work"]);
        Assert.AreEqual("find it", (string?)marks[0]?["message"]);
    }

    [TestMethod]
    public void ConversationRewindReindexesHistoryAndUndoRestoresOriginalTurnBoundaries()
    {
        var history = SessionTimeline.Fold([
            Record("""{"event":{"type":"token_usage","freshness":"compacting"}}"""),
            Record("""{"event":{"type":"context_compacted","in_progress":true}}"""),
            Record("""{"event":{"type":"item_completed","id":"u1","content":{"kind":"user_message","text":"first"}}}"""),
            Record("""{"event":{"type":"turn_started","turn_id":"one"}}"""),
            Record("""{"event":{"type":"turn_completed","turn_id":"one","status":"interrupted","usage":null}}"""),
            Record("""{"event":{"type":"item_updated","id":"u1","content":{"kind":"user_message","text":"first revised"}}}"""),
            Record("""{"event":{"type":"item_completed","id":"u2","content":{"kind":"user_message","text":"second"}}}"""),
            Record("""{"event":{"type":"turn_started","turn_id":"two"}}"""),
            Record("""{"event":{"type":"turn_checkpoint","turn_id":"two","checkpoint_id":"c2"}}"""),
            Record("""{"event":{"type":"turn_completed","turn_id":"two","status":"completed","usage":null}}""")
        ]);
        history.Apply(Record("""{"event":{"type":"rewind_completed","checkpoint_id":"c2","mode":"conversation","prefill":null,"undo_token":"saved"}}"""));
        Assert.IsNull(history.Last("u2"));
        Assert.AreEqual(1, history.TurnMarks().Count);
        Assert.AreEqual("first revised", (string?)history.Entries[0].Content["text"]);
        Assert.AreEqual("saved", history.Entries[^1].UndoToken);
        history.Apply(Record("""{"event":{"type":"rewind_undone","checkpoint_id":"c2"}}"""));
        Assert.AreEqual(2, history.Turns.Count);
        Assert.AreEqual(2, history.Turns[0].StartRow);
        Assert.AreEqual(6, history.Turns[1].StartRow);
        Assert.AreEqual("second", (string?)history.Last("u2")?.Content["text"]);
        Assert.AreEqual("c2", history.Current?.Checkpoint);
    }
}
