using Fuju;
using Fuju.Platform;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class PluginResponsiveLayoutTests
{
    [TestMethod]
    public void DesktopPluginControlsStackWithoutLosingTheHarnessTabsBelowOneThousandPixels()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-plugin-layout-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Combine(directory.FullName, "settings.json"),
                """{"traverse":{"sources":[{"kind":"official","enabled":false}]}}""");
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 844));
            var workspace = app.Find<Workspace>();
            void WaitFor(Func<bool> ready) => app.RunUntil(ready, TimeSpan.FromSeconds(25));
            Rect Browse() => app.FindAll<TextNode>().Where(n => n.Content == "Browse plugins")
                .Select(n => n.BoundsInWindow).OrderBy(bounds => bounds.Y).First();
            Rect Description() => app.FindAllContainingText("Each account keeps its plugins").Single().BoundsInWindow;
            void ClickVisibleControl(string label)
            {
                // A host snapshot can replace a sidebar row while pending UI work is being pumped.
                var bounds = app.FindByLabel(label).BoundsInWindow;
                Assert.IsTrue(bounds.Width > 0 && bounds.Height > 0);
                var center = new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2);
                var press = new PointerEvent(PointerEventKind.Down, center, PointerButton.Primary);
                app.Window.Pointer(press);
                app.Window.Pointer(press with { Kind = PointerEventKind.Up });
            }

            try
            {
                WaitFor(() => workspace.Online);
                ClickVisibleControl("Settings");
                WaitFor(() => app.FindAllContainingText("Plugins").Any());
                ClickVisibleControl("Plugins");
                WaitFor(() => app.FindAllContainingText("Each account keeps its plugins").Any());
                Assert.IsTrue(Browse().X >= Description().Right);
                app.Window.Resize(new Size(390, 844), 1);
                WaitFor(() => Browse().Bottom <= Description().Y);
                Assert.IsTrue(Description().Width >= 80);
                Assert.IsTrue(app.FindAllContainingText("Claude Code").Any(node => node.BoundsInWindow.Y < Browse().Y));
                app.Window.Resize(new Size(1000, 844), 1);
                WaitFor(() => Browse().X >= Description().Right);
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(recursive: true);
        }
    }
}
