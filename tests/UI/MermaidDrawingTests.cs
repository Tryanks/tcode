using System.Xml.Linq;

namespace Tcode.Tests;

[TestClass]
public sealed class MermaidDrawingTests
{
    [TestMethod]
    [DataRow("flowchart LR\n A[Plan] --> B[Review]")]
    [DataRow("sequenceDiagram\n Alice->>Bob: Ready?\n Bob-->>Alice: Yes")]
    [DataRow("pie\n \"Finished\": 8\n \"Queued\": 2")]
    public void RendersLabelsAndColorsWithoutBrowserStyleResolution(string source)
    {
        var light = MermaidDrawing.Render(source, false);
        var dark = MermaidDrawing.Render(source, true);
        Assert.IsTrue(light.Width > 1 && light.Height > 1);
        foreach (var drawing in new[] { light, dark })
        {
            var svg = XElement.Parse(drawing.Svg);
            Assert.IsTrue(svg.Descendants().Any(e => e.Name.LocalName == "text" && e.Value.Length != 0));
            foreach (var attribute in svg.Descendants().Attributes())
            {
                Assert.IsFalse(attribute.Value.Contains("var("), attribute.ToString());
                Assert.IsFalse(attribute.Value.Contains("color-mix("), attribute.ToString());
            }
        }
        Assert.Contains("#F3F3F3", dark.Svg);
        Assert.Contains("#222222", light.Svg);
    }

    [TestMethod]
    public void UnfinishedEdgeKeepsTheLastValidDiagramOnlyForThatStreamAndTheme()
    {
        const string source = "graph TD\n A-->B";
        var state = new Workspace.MermaidPreview();
        var valid = MermaidDrawing.Render(source, false);
        state.Remember(source, false, valid);
        Assert.AreSame(valid, state.Previous(source + "\n B-->", false));
        Assert.IsNull(state.Previous("graph LR\n C", false));
        Assert.IsNull(state.Previous(source, true));
        Assert.Throws<Mermaider.MermaidParseException>(() => MermaidDrawing.Render(source + "\n B-->", false));
    }
}
