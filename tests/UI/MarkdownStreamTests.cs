using System.Text.Json.Nodes;
using Fuju;
using Fuju.Imaging;
using Fuju.Markdown;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class MarkdownStreamTests
{
    private static JsonObject Stored(string json) => new() { ["event"] = JsonNode.Parse(json) };

    [TestMethod]
    public void LiveRowsKeepTheirFujuViewAcrossDeltasAndFinishAtTheRecordedBoundary()
    {
        var presentation = new ConversationPresentation();
        var timeline = new ConversationLog();
        var revision = new Signal<int>(0);
        var records = new List<JsonNode>
        {
            Stored("""{"type":"turn_started","turn_id":"a"}"""),
            Stored("""{"type":"item_started","id":"answer","content":{"kind":"assistant_message","text":"Intro.\n\nFirst"}}""")
        };
        using var ui = UITest.Mount(() => List(() =>
        {
            _ = revision.Value;
            return presentation.Update("host", "thread", timeline.Read("host", "thread", records), true);
        }, row => row.Entry.Key, row => Workspace.MessageMarkdown(() => row.Response!.Value.Text,
            () => row.Response!.Value.Streaming)), new Size(640, 400));
        var initial = ui.Find<MarkdownView>();
        var first = ui.FindByText("Intro.");
        records.Add(Stored("""{"type":"delta","item_id":"answer","kind":"assistant_text","text":" **bold"}"""));
        revision.Value++;
        ui.AdvanceTime(TimeSpan.FromSeconds(1));
        Assert.AreSame(initial, ui.Find<MarkdownView>());
        Assert.AreSame(first, ui.FindByText("Intro."));
        Assert.IsNotNull(ui.FindByText("First bold"));

        records.Add(Stored("""{"type":"item_completed","id":"answer","content":{"kind":"assistant_message","text":"Revised.\n\nFirst **bold"}}"""));
        revision.Value++;
        ui.AdvanceTime(TimeSpan.FromSeconds(1));
        Assert.AreSame(initial, ui.Find<MarkdownView>());
        Assert.IsNotNull(ui.FindByText("First **bold"));
        Assert.IsNotNull(ui.FindByText("Revised."));
        Assert.IsFalse(timeline.Read("host", "thread", records).Single().Streaming);

        ui.Click(ui.FindByText("Revised."));
        ui.PressShortcut('a');
        ui.PressShortcut('c');
        Assert.AreEqual("Revised.\n\nFirst **bold", ui.Platform.TestClipboard.GetFormat("text/markdown"));
    }

    [TestMethod]
    public void ReplacingShrinkingAndClearingTheSourcePreservesTheView()
    {
        var text = new Signal<string>("First paragraph.\n\nSecond paragraph.");
        using var ui = UITest.Mount(() => Workspace.MessageMarkdown(() => text.Value, () => false));
        var view = ui.Find<MarkdownView>();
        text.Value = "First paragraph.";
        ui.RunUntilIdle();
        ui.ExpectText("Second paragraph.").IsAbsent();
        text.Value = "";
        ui.RunUntilIdle();
        ui.ExpectText("First paragraph.").IsAbsent();
        text.Value = "Newest contents";
        ui.RunUntilIdle();
        Assert.IsNotNull(ui.FindByText("Newest contents"));
        Assert.AreSame(view, ui.Find<MarkdownView>());
    }

    [TestMethod]
    public void MixedSelectionIncludesTheCodeTheTableAndTheOriginalMarkdown()
    {
        const string source = "# Report\n\n~~~csharp\nint x = 1;\n~~~\n\n| Name | Value |\n| --- | --- |\n| Alpha | 17 |\n\nAfter the table.";
        using var ui = UITest.Mount(() => Workspace.MessageMarkdown(source), new Size(640, 480));
        ui.Click(ui.FindByText("After the table."));
        ui.PressShortcut('a');
        ui.PressShortcut('c');
        var clipboard = ui.Platform.TestClipboard;
        Assert.IsNotNull(clipboard.Text);
        Assert.Contains("int x = 1;", clipboard.Text);
        Assert.Contains("Alpha", clipboard.Text);
        Assert.Contains("After the table.", clipboard.Text);
        Assert.AreEqual(source, clipboard.GetFormat("text/markdown"));
        var html = clipboard.GetFormat("text/html");
        Assert.IsNotNull(html);
        Assert.Contains("<table>", html);
    }

    [TestMethod]
    public void PartialMermaidPreservesTheNativePreviewUntilTheReplyEnds()
    {
        var text = new Signal<string>("~~~mermaid\ngraph TD\n A-->B\n");
        var streaming = new Signal<bool>(true);
        using var ui = UITest.Mount(() => Workspace.MessageMarkdown(() => text.Value, () => streaming.Value),
            new Size(640, 480), new TestOptions { ImageDecoder = new NativeImageDecoder() });
        void WaitForDiagram()
        {
            try
            {
                ui.RunUntil(() => ui.FindAll<ImageNode>().Any(image => image.LoadState == ImageLoadState.Loaded));
            }
            catch (UITestException failure)
            {
                var pictures = ui.FindAll<ImageNode>().Select(image => $"{image.LoadState} {image.LoadError}");
                var textNodes = ui.FindAll<TextNode>().Select(label => label.Content);
                Assert.Fail($"{failure.Message} Images [{string.Join(", ", pictures)}]. Text [{string.Join(", ", textNodes)}].");
            }
        }
        WaitForDiagram();
        ui.Click(ui.FindByText("Show Mermaid source"));
        Assert.IsNotNull(ui.FindByText("graph TD\n A-->B"));
        ui.Click(ui.FindByText("Show diagram"));
        text.Value += " B-->";
        ui.AdvanceTime(TimeSpan.FromSeconds(1));
        WaitForDiagram();
        streaming.Value = false;
        ui.AdvanceTime(TimeSpan.FromSeconds(1));
        ui.RunUntil(() => ui.FindAll<TextNode>().Any(t => t.Content.StartsWith("Diagram could not be drawn")));
        Assert.IsNotNull(ui.FindByText("graph TD\n A-->B\n B-->"));
        Assert.IsEmpty(ui.FindAll<ImageNode>());
    }
}
