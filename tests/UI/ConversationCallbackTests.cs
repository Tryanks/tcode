using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ConversationCallbackTests
{
    private const string Question =
        """[orchestrate] thread child ("Research") is asking (question_id: q1; the child is blocked until it is answered). Questions: [{"id":"lang","header":"Language","question":"Choose one"},{"id":"optional","header":"Notes","question":"Any notes?"}]. The user answers it.""";

    private static string Prompt(string text) => new JsonObject
    {
        ["type"] = "item_completed", ["id"] = "p", ["content"] = new JsonObject { ["kind"] = "user_message", ["text"] = text }
    }.ToJsonString();

    [TestMethod]
    public void ReportParagraphsAndQuotedTitlesSurviveCoalescingAcrossMachines()
    {
        const string input = """
            [orchestrate] thread remote@office ("Test "β"") reported. tokens: total 100.
            Result (reported via report_result):
            First paragraph.

            [orchestrate] thread this is prose.

            Last paragraph.

            [orchestrate] thread child ("Showcase") is waiting for approval: Show status (approval_id: ap2). Native options: []. The user answers it.
            """;
        var reports = ChildNotice.Parse(input);
        Assert.IsNotNull(reports);
        Assert.HasCount(2, reports);
        Assert.AreEqual(new ThreadAnchor("remote", "office", null), reports[0].Actor);
        Assert.AreEqual("Test \"β\"", reports[0].Title);
        Assert.AreEqual("First paragraph.\n\n[orchestrate] thread this is prose.\n\nLast paragraph.", reports[0].Body);
        Assert.AreEqual("ap2", reports[1].Request);
        Assert.AreEqual("Show status", reports[1].Body);
        var locale = new Locale();
        string Approval(string decision) => reports[1].Settled(
            JsonNode.Parse($$"""{"kind":"approval","decision":{{decision}},"label":"Once"}""")!, locale).Single();
        Assert.AreEqual("Answered: Once", Approval("""{"option":"one"}"""));
        Assert.AreEqual("Declined: Explain", Approval("""{"feedback":"Explain"}"""));
        Assert.AreEqual("Cancelled", Approval("\"cancel\""));
        Assert.IsNull(ChildNotice.Parse("""[orchestrate] thread child ("Title") is asking (question_id: missing)"""));
    }

    [TestMethod]
    public void AnswersUseReportedQuestionOrderAndPreserveUnknownResponseKeys()
    {
        var callback = ChildNotice.Parse(Question)!.Single();
        var answer = JsonNode.Parse("""{"kind":"input","answers":{"optional":[],"lang":["English","Japanese"],"other":"extra"}}""")!;
        CollectionAssert.AreEqual(new[] { "Answered", "Language · English, Japanese", "Notes · (skipped)", "other · extra" },
            callback.Settled(answer, new Locale()).ToArray());
        Assert.AreEqual("q1", callback.Request);
        Assert.AreEqual("Choose one\nAny notes?", callback.Body);
    }

    [TestMethod]
    public void SettledInputShowsTheRecordedAnswerAndOpensTheChildBesideItsLead()
    {
        using var fixture = new TimelineFixture(("lead", [
            Prompt(Question),
            """{"type":"child_request_settled","child_id":"child","request_id":"q1","answer":{"kind":"input","answers":{"lang":"Japanese","optional":""}}}"""
        ]), ("child", [
            """{"type":"item_completed","id":"start","content":{"kind":"assistant_message","text":"Working notes"}}"""
        ]));
        var app = fixture.App;
        bool Shows(string value) => app.FindAll<TextNode>().Any(node => node.Content == value);
        app.RunUntil(() => Shows("Language · Japanese"));
        app.ExpectText("Notes · (skipped)").IsVisible();
        app.ExpectText("Asked a question").IsVisible();
        app.Click("callback-origin-child");
        app.RunUntil(() => Shows("Working notes"));
        if (!DesignWindow.MobileLayout) app.ExpectText("Language · Japanese").IsVisible();
    }

    [TestMethod]
    public Task TheLeadHasOneAnswerSurfaceForEachPendingChildQuestion() => PairedHosts.Run((hosts, ids) =>
    {
        var host = hosts[0];
        using var app = UITest.Mount(() => new Workspace(ids[0], () => { }), new Size(1200, 800));
        var workspace = app.Find<Workspace>();
        var limit = TimeSpan.FromSeconds(20);
        bool Has(string id) => app.TryFind(node => node.TestIdentifier == id && node.IsMounted) != null;
        void Publish(string requests) => app.Await(host.OnHostAsync(() =>
            host.Publish("session_status", Wire.Tag("session_status_replaced", new JsonObject
            {
                ["session_id"] = "review", ["child_requests"] = JsonNode.Parse(requests)
            }), call => call.SessionId == "review")), limit);
        try
        {
            app.Await(host.OnHostAsync(() => host.Append(host.Session("review"), new(AgentKind.ItemCompleted,
                new() { ["id"] = "p", ["content"] = new JsonObject { ["kind"] = "user_message", ["text"] = Question } }))), limit);
            app.RunUntil(() => workspace.GroupThreads("Studio").Any(), limit);
            workspace.RequestThread("review", null);
            app.RunUntil(() => app.FindAllContainingText("No longer waiting").Any(), limit);
            Publish("""
                [{"child_id":"child","approvals":[],"user_input":{"request_id":"q1","delivery":"async",
                  "questions":[{"id":"lang","header":"Language","question":"Choose one",
                    "options":[{"label":"Japanese"},{"label":"English"}]}]}}]
                """);
            const string link = "callback-request-child/q1";
            app.RunUntil(() => Has(link), limit);
            app.Click(link);
            app.RunUntil(() => app.FindAllContainingText("Japanese").Any(), limit);
            Assert.HasCount(1, app.FindAll<TextNode>().Where(node => node.Content == "Japanese").ToArray());
            Publish("[]");
            app.RunUntil(() => !Has(link) && !app.FindAllContainingText("Japanese").Any(), limit);
            Assert.IsEmpty(workspace.Error, workspace.Error);
        }
        finally { app.Await(workspace.ShutDownForQuit(), limit); }
    });

    [TestMethod]
    public void ExpiredAndRemoteRequestsHaveDifferentStates()
    {
        using var fixture = new TimelineFixture(("lead", [
            Prompt(Question + "\n\n" + Question.Replace("thread child", "thread remote@studio"))
        ]));
        var app = fixture.App;
        app.RunUntil(() => app.FindAll<TextNode>().Any(node =>
            node.Content == "No longer waiting: answered elsewhere, or it expired"));
        app.ExpectText("Answer it in its thread on studio").IsVisible();
    }

    [TestMethod]
    public void PullRequestUpdatesExposeEachWatchChangeInOrder()
    {
        var update = WatchNotice.Parse("""
            Update on pull request #1250 (https://github.com/example/demo/pull/1250), which Tcode is watching for you:
            - Checks failed on main.
            - The branch now conflicts.
            - 4 new comments.
            Tcode stopped watching after 10 comment-only updates.
            """);
        Assert.IsNotNull(update);
        Assert.AreEqual(1250UL, update.Number);
        CollectionAssert.AreEqual(new[] { "checks_failed", "merge_conflict", "new_comments", "stopped" }, update.Changes);
        Assert.IsNull(WatchNotice.Parse("Pull request #1250 is open."));
    }
}
