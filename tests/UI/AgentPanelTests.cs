using Fuju;
using Fuju.Testing;
using System.Text.Json.Nodes;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class AgentPanelTests
{
    private static string Message(string id, string text, string kind = "assistant_message") => new JsonObject
    {
        ["type"] = "item_completed", ["id"] = id, ["content"] = new JsonObject { ["kind"] = kind, ["text"] = text }
    }.ToJsonString();

    private const string Native = """
        {"type":"item_completed","id":"scan","content":{"kind":"subagent","agent_type":"explorer",
        "description":"Scan\n records","summary":"No missing references","status":"completed","model":"Atlas","effort":"high"}}
        """;

    private static TimelineFixture Family(bool archived = false, bool remote = false) => new((root, _) =>
    {
        string path = Path.Combine(Path.GetDirectoryName(root)!, "sessions.json");
        var page = JsonNode.Parse(File.ReadAllText(path))!;
        var rows = page["sessions"]!.AsArray().OfType<JsonObject>().ToDictionary(row => (string)row["id"]!);
        foreach (var (id, row) in rows)
            if (id != "lead") row["parent_session_id"] = id == "grandchild" ? "child" : "lead";
        rows["mirror"]["native_subagent"] = "scan";
        rows["child"]["expectation"] = new JsonObject { ["state"] = "reported" };
        rows["settled"]["settled_at"] = 108;
        if (archived) rows["settled"]["archived_at"] = 112;
        if (remote)
            rows["lead"]["remote_children"] = JsonNode.Parse("""
                [
                  {"machine":"studio","thread_id":"later","subagent":true,"title":"Workspace changes","state":"reported","pending":"settle"},
                  {"machine":"studio","thread_id":"active","subagent":true,"title":"Review notes","state":"running","pending":"cancel"},
                  {"machine":"studio","thread_id":"standalone","subagent":false,"title":"Another thread","state":"running"}
                ]
                """);
        File.WriteAllText(path, page.ToJsonString());
    }, ("lead", [Message("note", "Parent notes"), Native,
        Message("update", "[orchestrate] thread child (\"Review\") reported.\nResult (reported via report_result):\nComplete audit", "user_message")]),
        ("child", [Message("work", "Child result")]), ("mirror", [Message("record", "Mirrored detail")]),
        ("grandchild", [Message("log", "Examined output")]), ("settled", [Message("item", "Done")]));

    private static void Click(UITest app, string id)
    {
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == id) is { IsMounted: true, Bounds.Width: > 0 });
        var bounds = app.FindByTestId(id).BoundsInWindow;
        app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
        app.RunUntilIdle();
    }

    private static void Panel(TimelineFixture fixture)
    {
        fixture.Shell.OpenTool("agents");
        fixture.App.RunUntil(() => fixture.App.TryFind(node => node.TestIdentifier == "agents-panel") != null);
        fixture.App.RunUntilIdle();
    }

    [TestMethod]
    public void NativeMirrorIsListedOnceAndOpensBesideItsLeadWithoutMutatingIt()
    {
        using var fixture = Family();
        var app = fixture.App;
        app.Window.Resize(new Size(1530, 840), 1);
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "rail-agent-scan") != null);
        app.Expect("rail-agent-mirror").IsAbsent();
        app.Expect("rail-agent-settled").IsAbsent();
        Panel(fixture);
        app.Expect("agent-row-mirror").IsAbsent();
        app.Expect("agent-row-grandchild").IsAbsent();
        app.Expect("agent-row-settled").IsAbsent();
        app.Expect("agent-cancel-scan").IsAbsent();
        app.Expect("agent-settle-scan").IsAbsent();
        app.Expect("agent-row-scan").IsVisible();
        app.ExpectText("Scan records").IsVisible();
        app.ExpectText("No missing references").IsVisible();
        app.ExpectText("explorer · Atlas · high").IsVisible();
        app.Expect("agent-detail-child").IsVisible();
        Click(app, "agent-row-scan");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Mirrored detail"));
        app.ExpectText("Parent notes").IsVisible();
        Assert.AreEqual(2, app.FindAll<Workspace>().Count());
    }

    [TestMethod]
    public void SettlingAFinishedChildMovesItToTheFoldAndLeavesTheMirrorUnsettled()
    {
        using var fixture = Family();
        var app = fixture.App;
        Panel(fixture);
        Click(app, "agent-settle-child");
        app.RunUntil(() => app.TryFind(node => node.TestIdentifier == "agent-row-child") == null);
        app.Expect("agent-row-scan").IsVisible();
        Click(app, "agents-settled");
        app.Expect("agent-row-settled").IsVisible();
        app.Expect("agent-row-child").IsVisible();
        app.Expect("agent-settle-child").IsAbsent();
        app.Expect("agent-cancel-child").IsAbsent();
        app.ExpectText("Settled (2)").IsVisible();
    }

    [TestMethod]
    public void SettlingAllActsOnTheLeadsFinishedChildrenOnly()
    {
        using var fixture = Family();
        var app = fixture.App;
        Panel(fixture);
        Click(app, "agents-settle-all");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Settled (2)"));
        app.Expect("agent-row-scan").IsVisible();
        app.Expect("agent-row-child").IsAbsent();
        Click(app, "agents-settled");
        Click(app, "agent-row-child");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Child result"));
        app.Window.Resize(new Size(1900, 844), 1);
        app.RunUntil(() => app.FindAll<Workspace>().Count() == 2);
        var child = app.FindAll<Workspace>().Single(node => node != fixture.Shell);
        child.OpenTool("agents");
        Click(app, "agent-row-grandchild");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Examined output"));
        Assert.AreEqual(3, app.FindAll<Workspace>().Count());
        app.ExpectText("Parent notes").IsVisible();
    }

    [TestMethod]
    public void CancellingDispatchedWorkRequiresConfirmationAndKeepsTheThread()
    {
        using var fixture = Family();
        var app = fixture.App;
        Panel(fixture);
        Click(app, "agent-cancel-child");
        fixture.ClickText("Cancel");
        app.Expect("agent-cancel-child").IsVisible();
        Click(app, "agent-cancel-child");
        fixture.ClickText("Cancel subagent");
        app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "agent-cancel-child") == null);
        app.ExpectText("Not delivered").IsVisible();
        app.Expect("agent-row-child").IsVisible();
    }

    [TestMethod]
    public void PendingRemoteOpsSuppressDuplicatesAndArchivedChildrenAreReadOnly()
    {
        using var fixture = Family(archived: true, remote: true);
        var app = fixture.App;
        Panel(fixture);
        app.Expect("agent-row-active@studio").IsVisible();
        app.Expect("agent-row-standalone@studio").IsAbsent();
        app.Expect("agent-interrupt-active@studio").IsAbsent();
        app.Expect("agent-cancel-active@studio").IsAbsent();
        app.Expect("agent-row-later@studio").IsAbsent();
        Click(app, "agents-settled");
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "Archived"));
        app.Expect("agent-row-later@studio").IsVisible();
        app.Expect("agent-settle-later@studio").IsAbsent();
        app.Expect("agent-cancel-settled").IsAbsent();
    }
}
