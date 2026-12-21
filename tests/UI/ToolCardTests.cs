using System.Text.Json.Nodes;
using Fuju;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ToolCardTests
{
    private static ConversationEntry Tool(string json, string kind = "tool_call") =>
        new("k", kind, JsonNode.Parse(json)!, "", "", 0, 0);

    [TestMethod]
    public void ProviderHintsDriveLabelsAndUnrecognizedOrMalformedCallsRemainInspectable()
    {
        (string Json, string Verb, string Argument)[] cases =
        [
            ("""{"family":{"type":"read","path":"a.cs"}}""", "read", "a.cs"),
            ("""{"family":{"type":"read","path":"i.png"},"image_reads":[{}]}""", "view", "i.png"),
            ("""{"family":{"type":"search","scope":"files","pattern":"*.go"}}""", "find", "*.go"),
            ("""{"family":{"type":"search","scope":"entries","path":"src"}}""", "list", "src"),
            ("""{"family":{"type":"search","scope":"content","pattern":"TODO"}}""", "search", "TODO"),
            ("""{"family":{"type":"web_search","query":"test"}}""", "search_web", "test"),
            ("""{"family":{"type":"fetch","url":"https://example.com"}}""", "fetch", "https://example.com"),
            ("""{"family":{"type":"question","questions":[{"question":"Why?"}]}}""", "ask", "Why?"),
            ("""{"family":{"type":"load_tools","query":"topic"}}""", "load_tools", "topic"),
            ("""{"family":{"type":"skill","name":"catalog"}}""", "skill", "catalog"),
            ("""{"family":{"type":"review","action":"change"},"status":"failed"}""", "review_denied", "change"),
            ("""{"family":{"type":"image_generation","prompt":"lake"}}""", "generate_image", "lake"),
            ("""{"family":{"type":"wait","duration_ms":350}}""", "wait", "350"),
            ("""{"name":"mcp__node_repl__js","input":{"title":"Review","code":"2 + 2"}}""", "script", "Review"),
            ("""{"name":"mcp__cua_repl__js_reset"}""", "reset_script", ""),
            ("""{"name":"tcode_computer_use/act_ui","input":{"actions":[{"action":"click","ref":"a"}]}}""", "click", "a"),
            ("""{"name":"tcode_preview/preview_type","input":{"text":"q","selector":"#input"}}""", "type", "#input"),
            ("""{"name":"tcode_control/send_message","input":{"message":"Ping"}}""", "message", "Ping"),
            ("""{"name":"tcode_control/start_thread_on_machine","input":{"title":"Plan"}}""", "start_thread", "Plan"),
            ("""{"name":"tcode_visualize/visualize","input":{"title":"Map"}}""", "visualize", "Map"),
            ("""{"name":"elsewhere/preview_click","input":{"ref":"unknown"}}""", "call", "unknown"),
            ("""{"name":"tcode_preview/preview_click","input":[]}""", "call", ""),
            ("""{"name":"third_party","input":{"z":"last","a":"first"}}""", "call", "first")
        ];
        foreach (var (json, verb, argument) in cases)
        {
            var heading = Workspace.DescribeTool(Tool(json));
            Assert.AreEqual(verb, heading.Verb, json);
            Assert.AreEqual(argument, heading.Argument, json);
        }
        Assert.AreEqual("third_party", Workspace.DescribeTool(Tool(cases[^1].Json)).Name);
    }

    [TestMethod]
    public void ComputerRunsCrossOnlyReasoningAndDoNotSwallowTheLastThought()
    {
        var script = Tool("""{"name":"node_repl/js","input":{"code":"1"}}""");
        var screenshot = Tool("""{"name":"tcode_preview/preview_screenshot"}""");
        var reason = Tool("{}", "reasoning");
        var read = Tool("""{"family":{"type":"read","path":"a"}}""");
        var runs = Workspace.ActivityWindows([script, reason, script, reason, read, script, screenshot, reason, screenshot]).ToArray();
        CollectionAssert.AreEqual(new[] { (0, 3, true), (3, 4, false), (4, 5, false), (5, 6, true), (6, 9, true) }, runs);
    }

    [TestMethod]
    public void ControlToolsKeepThreadMachineAndPositionAndUpdateTitlesFromResults()
    {
        var input = JsonNode.Parse("""{"machine":"desk","thread_ids":["first","second"],"text":"Hi"}""")!.AsObject();
        var links = Workspace.ToolThreads(input, """
            {"title":"Original","thread_id":"first","children":["second","third"],"link":"tcode-thread://four@remote#5"}
            """);
        Assert.AreEqual(4, links.Count);
        Assert.AreEqual("Original", links[new("first", "desk", null)]);
        Assert.IsTrue(links.ContainsKey(new("four", "remote", 5)));
        Assert.AreEqual(2, Workspace.ToolThreads(input, "{bad json").Count);
    }

    [TestMethod]
    public void ReadCardOpensItsFileAndCopiesAnUnmodifiedPath()
    {
        const string read = """
            {"type":"item_completed","id":"read","content":{"kind":"tool_call","name":"reader","status":"completed",
            "family":{"type":"read","path":"sample.cs","first_line":9},"input":{"path":"sample.cs"},"output":"int x;\nint y;\n"}}
            """;
        using var fixture = new TimelineFixture(("thread", [read]));
        File.WriteAllText(Path.Combine(fixture.Root, "sample.cs"), "public class Original {}");
        var app = fixture.App;
        app.Click("activity-group-work/0/read");
        app.Click("activity-toggle-0/read");
        var details = app.Within("activity-detail-read");
        Assert.IsTrue(details.FindAll<TextNode>().Any(t => t.Content == "L9–10"));
        app.Click(details.FindByLabel("Copy path"));
        Assert.AreEqual("sample.cs", app.Platform.TestClipboard.Text);
        app.Click(details.FindByLabel("sample.cs"));
        app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content == "public class Original {}"));
    }

    [TestMethod]
    public void ConsecutivePreviewCallsExposeTheLatestImageAndAllSteps()
    {
        static string Screenshot(string id) => $$$"""
            {"type":"item_completed","id":"{{{id}}}","content":{"kind":"tool_call","name":"tcode_preview/preview_screenshot",
            "status":"completed","input":{},"output":"Done","image_reads":[{"mime_type":"image/png",
            "data_base64":"iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR4nGOI7tr3HwAFigKjZ9TtQgAAAABJRU5ErkJggg=="}]}}
            """;
        using var fixture = new TimelineFixture(("thread", [Screenshot("a"), Screenshot("b")]));
        var app = fixture.App;
        app.Click("activity-group-work/0/a");
        bool Has(string id) => app.TryFind(n => n.TestIdentifier == id) != null;
        Assert.IsTrue(Has("preview-latest-b"));
        Assert.IsFalse(Has("preview-latest-a"));
        Assert.IsFalse(Has("activity-toggle-0/a"));
        app.Click("activity-preview/0/a");
        Assert.IsTrue(Has("activity-toggle-0/a"));
        Assert.IsTrue(Has("activity-toggle-1/b"));
    }
}
