using Fuju;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class CompactNavigationTests
{
#if TCODE_VISUAL_PHONE
    [TestMethod]
    public void PreviewControlsStayReachableAfterRotationAndReturnToTheThread()
    {
        using var fixture = TimelineFixture.TrainBooking();
        var app = fixture.App;
        app.Window.Resize(new Size(390, 844), 1);
        app.RunUntilIdle();
        fixture.Shell.OpenTool("preview");
        app.RunUntilIdle();
        foreach (var (width, height, inset) in new[] { (390, 844, 0), (844, 390, 45), (320, 640, 0) })
        {
            app.Window.Resize(new Size(width, height), 1);
            app.Window.SetSafeAreaInsets(new Edges(inset, 0, inset, 21));
            app.RunUntilIdle();
            float right = inset;
            foreach (var name in new[] { "Back", "Forward", "Stop loading", "Dev servers on the machine",
                         "Copy URL", "Open in system browser", "Close preview" })
            {
                var bounds = app.FindByLabel(name).BoundsInWindow;
                Assert.IsTrue(bounds.X >= right - 1 && bounds.Width >= 40 && bounds.Height >= 44 && bounds.Right <= width - inset,
                    $"{width}: {name} {bounds} follows {right}");
                right = bounds.Right;
            }
        }
        app.Click(app.FindByLabel("Close preview"));
        app.RunUntilIdle();
        Assert.IsTrue(app.FindByTestId("message-input").IsMounted);
    }
#endif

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
