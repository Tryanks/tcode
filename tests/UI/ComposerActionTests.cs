using Fuju;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ComposerActionTests
{
    [TestMethod]
    public void DesktopSteerLabelAndClickUseTheSameRoute()
    {
        var sent = new List<bool>();
        using var ui = UITest.Mount(() => Workspace.ComposerArrow(new Locale("en"), false, true, true,
            "Send message", () => true, sent.Add));
        ui.Click(ui.FindByLabel("Steer the current turn"));
        CollectionAssert.AreEqual(new[] { true }, sent);
    }

    [TestMethod]
    public void CompactTapsQueueDraggingAboveSteersAndDraggingBelowCancels()
    {
        var sent = new List<bool>();
        using var ui = UITest.Mount(() => Stack(Workspace.ComposerArrow(new Locale("en"), true, true, true,
            "Send message", () => true, sent.Add).AlignSelf(Align.Center, Align.Center)), new Size(360, 320));
        var arrow = ui.FindByTestId("steer-turn");
        ui.Click(arrow);
        var area = arrow.BoundsInWindow;
        var x = area.X + area.Width / 2;
        ui.Drag(arrow, new Point(x, area.Y - 24));
        ui.Drag(arrow, new Point(x, area.Bottom + 14));
        ui.Drag(arrow, new Point(x, area.Y + 2));
        CollectionAssert.AreEqual(new[] { false, true, false }, sent);
    }
}
