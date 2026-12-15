using Fuju;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class CompactNavigationTests
{
    [TestMethod]
    public void TheBackControlAndLongTranslatedTitlesNeverShareSpace()
    {
        bool wentBack = false;
        using var app = UITest.Mount(() => Column(
            Workspace.CompactNavigationBar(() => "Add a machine", () => "Machines paired on this device", () => wentBack = true,
                () => true, () => Row().Width(44).Height(44).TestId("trailing")))
            .AlignItems(Align.Stretch), new Size(320, 640));
        foreach (int width in new[] { 320, 390, 412, 760, 280 })
        {
            app.Window.Resize(new Size(width, 640), 1);
            app.RunUntilIdle();
            var heading = app.FindByTestId("compact-heading").BoundsInWindow;
            var back = app.FindByTestId("compact-back").BoundsInWindow;
            var action = app.FindByTestId("trailing").BoundsInWindow;
            Assert.IsTrue(back.Width >= 40 && back.Right <= heading.X && heading.Right <= action.X,
                $"Width {width}, {back}, {heading}, {action}");
            Assert.AreEqual(width / 2f, heading.X + heading.Width / 2f, 1);
        }
        app.Click("compact-back");
        Assert.IsTrue(wentBack);
    }
}
