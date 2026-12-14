using Fuju;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass]
public sealed class FormulaDrawingTests
{
    [TestMethod]
    public async Task TypesettingAFractionUsesARealBaselineAndScalesInFuju()
    {
        var inlineTask = FormulaDrawing.RenderAsync(@"x^2", false, default);
        var displayTask = FormulaDrawing.RenderAsync(@"\frac{x^2}{\sqrt{y}}", true, default);
        var inline = await inlineTask;
        var display = await displayTask;
        Assert.IsTrue(display.Height > inline.Height);
        Assert.IsTrue(display.Descent > 0);
        Assert.IsTrue(display.Width > 1);
        using var ui = UITest.Mount(() => Canvas(canvas => display.Paint(canvas, 0.75f))
            .Width(display.Width * 0.75f).Height(display.Height * 0.75f).TestId("formula"));
        Assert.IsNotNull(ui.FindByTestId("formula"));
    }

    [TestMethod]
    public async Task MalformedInputReportsTheParserError()
    {
        await Assert.ThrowsExactlyAsync<FormatException>(() => FormulaDrawing.RenderAsync(@"\unknowncommand{x}", true, default));
    }
}
