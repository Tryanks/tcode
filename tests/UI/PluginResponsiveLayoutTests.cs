using System.Text.Json.Nodes;
using Fuju;
using Fuju.Platform;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class PluginResponsiveLayoutTests
{
    [TestMethod]
    public void PhoneCanChangePagesWithoutClippingNavigationButtons()
    {
        var entries = new JsonArray();
        for (int i = 0; i < 5093; i++)
            entries.Add((JsonNode)new JsonObject { ["id"] = i.ToString() });
        var index = new PluginBrowseIndex([new JsonObject { ["entries"] = entries }], null, "", 8);
        Fuju.Fluent.PagerControlNode pager = null!;
        int selected = -1;
        using var app = UITest.Mount(() => Column(
            (pager = Workspace.PluginPager(index, value => selected = value, true)).AlignSelf(Align.Center)
        ).Padding(16), new Size(320, 140));
        Assert.IsTrue(pager.PreviousButton.BoundsInWindow.X >= 16);
        Assert.IsTrue(pager.NextButton.BoundsInWindow.Right <= 304);
        app.Click(pager.NextButton);
        Assert.AreEqual(9, selected);
    }

    [TestMethod]
    [DataRow(232, "en")]
    [DataRow(252, "ja")]
    [DataRow(332, "zh-CN")]
    public void NarrowAccountKeepsTheSwitchAndEveryActionInsideTheCard(int width, string language)
    {
        var locale = new Locale(language);
        Node toggle = null!, update = null!, uninstall = null!, version = null!;
        using var app = UITest.Mount(() =>
        {
            toggle = Fuju.Fluent.FluentUI.ToggleSwitch(() => true, _ => { });
            update = Button(locale.Get("providers.plugins.action.update"), () => { }).Height(40);
            uninstall = Button(locale.Get("providers.plugins.action.uninstall"), () => { }).Height(40);
            version = Text("1.0.0-alpha.2");
            return Column(Workspace.PluginAccountRow("Claude Code · Field Notes editing account", toggle,
                [version, update, uninstall])).AlignItems(Align.Stretch);
        }, new Size(width, 500));
        var bounds = new[] { toggle, update, uninstall, version }.Select(n => n.BoundsInWindow).ToArray();
        foreach (var rect in bounds)
        {
            Assert.IsTrue(rect.X >= 0 && rect.Width > 0 && rect.Right <= width, rect.ToString());
            Assert.IsTrue(rect.Height > 0 && rect.Bottom <= 500, rect.ToString());
        }
        Assert.IsTrue(bounds[0].Bottom <= bounds[1].Y);
        Assert.IsTrue(bounds[1].Right <= bounds[2].X || bounds[1].Bottom <= bounds[2].Y);
    }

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
