using System.Text.Json.Nodes;
using static Tcode.Host.Tests.SessionFixture;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SideQuestionTests
{
    [TestMethod]
    [DataRow("codex")]
    [DataRow("claude_code")]
    [DataRow("grok")]
    [DataRow("open_code")]
    public async Task TwoConcurrentQuestionsAreAnsweredOutsideTheTurn(string provider)
    {
        await using var f = new SessionFixture();
        var agent = Path.Combine(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
        Assert.IsTrue(File.Exists(agent), agent);
        f.Host.Settings["providers"] = new JsonObject
        {
            [ProviderCapabilities.Key(provider)] = new JsonObject { ["binary_path"] = agent, ["home_path"] = provider == "open_code" ? null : f.Scratch }
        };
        f.Host.Register(new ProviderModule(startChecks: false));
        var session = f.Add("thread", provider);
        AddTurn(session, 1, "Initial work");
        await f.Host.StartAsync();
        var before = session.Records.Count;
        Assert.AreEqual(true, (bool?)(await f.Topic("session_status", "thread"))["side_questions"]);
        Task<JsonObject> Ask(string text) => f.Command("ask_side_question", new JsonObject
        {
            ["session_id"] = session.Id, ["question"] = text
        }, key: Guid.NewGuid().ToString("N"));
        var first = Ask("first");
        await f.WaitUntil(() => first.IsCompleted || File.Exists(Path.Combine(f.Project, "question.pending")));
        if (first.IsCompleted) Assert.Fail("Unexpected immediate response: " + await first);
        // Launch may announce a provider identity and rewind capability.
        // No question, answer or new turn belongs in the event log.
        foreach (var row in session.Records.Skip(before))
            Assert.IsTrue((string?)row["event"]?["type"] is "session_started" or "rewind_availability", row.ToJsonString());
        int started = session.Records.Count;
        var second = await Ask("second").WaitAsync(TimeSpan.FromSeconds(10));
        foreach (var (answer, question) in new[] { (await first, "first"), (second, "second") })
        {
            Assert.AreEqual("side_answer", (string?)answer["type"]);
            Assert.AreEqual($"Answered **{question}**", (string?)answer["content"]?["text"]);
            Assert.AreEqual(provider == "open_code", answer["content"]?["instructions"] != null);
        }
        Assert.IsNull((await Ask("empty"))["content"]?["text"]);
        Assert.AreEqual("side_question_failed", (await Assert.ThrowsAsync<ProtocolException>(() => Ask("reject"))).Code);
        Assert.IsNull((await f.Topic("session_status", session.Id))["running_turn"]);
        Assert.AreEqual(started, session.Records.Count);
        Assert.IsNull(f.Host.Extras["receipts"]);
        if (provider != "open_code")
            Assert.AreEqual("side_question_unanswered", (await Assert.ThrowsAsync<ProtocolException>(() => Ask("stop"))).Code);
    }

    [TestMethod]
    public async Task EmptyHistoryAndUnsupportedHarnessesDoNotAdvertiseSideQuestions()
    {
        await using var f = new SessionFixture();
        f.Add("empty");
        foreach (var kind in new[] { "pi", "antigravity", "cursor", "acp" }) AddTurn(f.Add(kind, kind), 1);
        await f.Host.StartAsync();
        foreach (var id in f.Host.Sessions.Keys)
            Assert.AreNotEqual(true, (bool?)(await f.Topic("session_status", id))["side_questions"]);
        var error = await Assert.ThrowsAsync<ProtocolException>(() =>
            f.Command("ask_side_question", "pi", """{"question":"Is this available?"}"""));
        Assert.AreEqual("provider_unavailable", error.Code);
    }
}
