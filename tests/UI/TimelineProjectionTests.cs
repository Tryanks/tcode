using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
public sealed class TimelineProjectionTests
{
    private static JsonNode Event(string json) => new JsonObject { ["event"] = JsonNode.Parse(json) };

    [TestMethod]
    public void EarlierHistoryKeepsTheVisibleAnswerKeyWhenAnItemIdIsReused()
    {
        var log = new ConversationLog();
        var records = new List<JsonNode>
        {
            Event("""{"type":"turn_started","turn_id":"b"}"""),
            Event("""{"type":"item_completed","id":"same","content":{"kind":"assistant_message","text":"second"}}"""),
            Event("""{"type":"turn_completed","turn_id":"b","status":"completed"}""")
        };
        var visible = log.Read("desk", "t", records, 2, records.Count, 3).Single();
        var status = JsonNode.Parse("""{"fork_at":{}}""");
        Assert.AreEqual(1L, log.ForkFor(visible.Key, status)?.Turn);
        records.InsertRange(0, [
            Event("""{"type":"turn_started","turn_id":"a"}"""),
            Event("""{"type":"item_completed","id":"same","content":{"kind":"assistant_message","text":"first"}}"""),
            Event("""{"type":"turn_completed","turn_id":"a","status":"completed"}""")
        ]);
        var entries = log.Read("desk", "t", records, 2, records.Count, 0);
        CollectionAssert.AreEqual(new[] { "first", "second" }, entries.Select(entry => entry.Text).ToArray());
        Assert.AreEqual(visible.Key, entries[1].Key);
        Assert.AreNotEqual(entries[0].Key, entries[1].Key);
        Assert.AreEqual(visible.Key, log.ItemKey("same"));
        Assert.AreEqual(entries[0].Key, log.ItemKey("same", 0));
        Assert.IsNull(log.ItemKey("same", 8));
        Assert.AreEqual(1L, log.ForkFor(visible.Key, status)?.Turn);
    }

    [TestMethod]
    public void NestedItemsAndMismatchedDeltasCannotReplaceTheLeadAnswer()
    {
        var log = new ConversationLog();
        var records = new List<JsonNode>
        {
            Event("""{"type":"turn_started","turn_id":"a"}"""),
            Event("""{"type":"item_started","id":"x","content":{"kind":"assistant_message","text":"lead"}}"""),
            Event("""{"type":"item_started","parent_item_id":"tool","id":"nested","content":{"kind":"assistant_message","text":"child"}}"""),
            Event("""{"type":"delta","item_id":"x","text":" bad","kind":"command_output"}"""),
            Event("""{"type":"delta","item_id":"x","text":" bad","kind":"unknown"}"""),
            Event("""{"type":"delta","item_id":"x","text":" good","kind":"assistant_text"}""")
        };
        var answer = log.Read("desk", "t", records).Single();
        Assert.AreEqual("lead good", answer.Text);
        Assert.IsTrue(answer.Streaming);
        records.Add(Event("""{"type":"item_completed","id":"x","content":{"kind":"plan","markdown":"Revised"}}"""));
        answer = log.Read("desk", "t", records).Single();
        Assert.AreEqual("plan", answer.Kind);
        Assert.AreEqual("Revised", answer.Text);
        Assert.IsFalse(answer.Streaming);
    }

    [TestMethod]
    public void AcceptedSteerFollowsInterveningItemsWhileBackgroundOutputStaysOnItsCommand()
    {
        var log = new ConversationLog();
        var records = new List<JsonNode>
        {
            Event("""{"type":"turn_started","turn_id":"a"}"""),
            Event("""{"type":"item_started","id":"job","content":{"kind":"command_execution","command":"build","output":"first"}}"""),
            Event("""{"type":"item_backgrounded","item_id":"job"}"""),
            Event("""{"type":"steer_requested","request_id":"redirect","text":"check first"}"""),
            Event("""{"type":"item_completed","id":"a1","content":{"kind":"assistant_message","text":"one"}}"""),
            Event("""{"type":"steer_accepted","request_id":"redirect"}"""),
            Event("""{"type":"turn_completed","turn_id":"a","status":"completed"}"""),
            Event("""{"type":"turn_started","turn_id":"b"}"""),
            Event("""{"type":"delta","item_id":"job","kind":"command_output","text":" line"}""")
        };
        var entries = log.Read("desk", "t", records);
        CollectionAssert.AreEqual(new[] { "first line", "one", "check first" }, entries.Select(item => item.Text).ToArray());
        Assert.IsTrue(entries[0].Background);
        Assert.AreEqual(0, entries[0].Turn);
        Assert.AreEqual("steer_accepted", entries[^1].Kind);
    }

    [TestMethod]
    public void HydrationTargetsTheAbsoluteWithheldRowAfterPagingAndNeverReplacesItTwice()
    {
        var records = new List<JsonNode>
        {
            Event("""{"type":"record_withheld","row":67,"bytes":15000000}"""),
            Event("""{"type":"record_withheld","row":68,"bytes":16000000}""")
        };
        var log = new ConversationLog();
        log.Read("desk", "t", records, historyFrom: 67);
        records.Insert(0, Event("""{"type":"turn_started","turn_id":"a"}"""));
        var original = Event("""{"type":"item_completed","id":"one","content":{"kind":"assistant_message","text":"expanded"}}""");
        var previous = records[1];
        records[1] = previous.DeepClone();
        Assert.IsFalse(Workspace.ReplaceWithheldRecord(records, 67, original, previous));
        Assert.IsTrue(Workspace.ReplaceWithheldRecord(records, 67, original, records[1]));
        Assert.IsFalse(Workspace.ReplaceWithheldRecord(records, 67, original));
        log.Invalidate();
        var rows = log.Read("desk", "t", records, historyFrom: 66);
        Assert.AreEqual("expanded", rows[0].Text);
        Assert.AreEqual("record_withheld", rows[1].Kind);
        Assert.AreEqual("68/record_withheld", rows[1].Key);
    }
}
