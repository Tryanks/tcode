using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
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
    public void InstallDialogShowsTheCommandForEachChosenAccountBeforeRequestingTrust()
    {
        var root = Directory.CreateTempSubdirectory("tcode-install-preview-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", root.FullName);
            var cli = Path.Join(AppContext.BaseDirectory, "Tcode.HarnessFixture" + (OperatingSystem.IsWindows() ? ".exe" : ""));
            var config = new JsonObject
            {
                ["providers"] = new JsonObject
                {
                    ["claude"] = new JsonObject { ["enabled"] = false },
                    ["grok"] = new JsonObject { ["binary_path"] = cli, ["home_path"] = root.CreateSubdirectory("personal").FullName }
                },
                ["profiles"] = new JsonObject
                {
                    ["office"] = new JsonObject
                    {
                        ["kind"] = "grok", ["display_name"] = "Train office", ["home_path"] = root.CreateSubdirectory("office").FullName
                    }
                }
            };
            File.WriteAllText(Path.Join(root.FullName, "mobile.json"), """{"language":"en"}""");
            File.WriteAllText(Path.Join(root.FullName, "settings.json"), config.ToJsonString());
            string gate = Path.Join(root.FullName, "office", "hold-listing");
            File.WriteAllText(gate, "");
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 844));
            var shell = app.Find<Workspace>();
            var limit = TimeSpan.FromSeconds(25);
            void Click(Node node)
            {
                var box = node.BoundsInWindow;
                app.Window.Click(new Point(box.X + box.Width / 2, box.Y + box.Height / 2));
            }
            void Wait(string text) => app.RunUntil(() => app.FindAll<TextNode>().Any(n => n.Content == text), limit);
            try
            {
                app.RunUntil(() => shell.Online, limit);
                Click(app.FindByLabel("Settings"));
                Wait("Plugins");
                Click(app.FindByLabel("Plugins"));
                Wait("Grok");
                Click(app.FindByRole(SemanticRole.Tab, "Grok"));
                Wait("Browse plugins");
                Click(app.FindByText("Browse plugins"));
                Wait("Install…");
                Click(app.FindByText("Install…"));
                Wait("Install for accounts");
                var modal = app.Host.OverlayRoots[^1];
                var personal = (TextNode)app.FindByTestId("plugin-install-command-native:grok");
                StringAssert.EndsWith(personal.Content, " plugin install digest@field-notes");
                Assert.DoesNotContain("--trust", personal.Content);
                Assert.IsFalse(app.Within(modal).FindAll<TextNode>().Any(text => text.Content == "Train office"));
                File.Delete(gate);
                app.RunUntil(() => app.Within(modal).FindAll<TextNode>().Any(text => text.Content == "Train office"), limit);
                Click(app.Within(modal).FindByLabel("Train office"));
                Wait("Install for 2 accounts");
                var office = (TextNode)app.FindByTestId("plugin-install-command-office");
                Assert.AreEqual(personal.Content, office.Content);
                Click(app.Within(modal).FindByLabel("Grok"));
                app.RunUntil(() => app.TryFind(n => n.TestIdentifier == "plugin-install-command-native:grok") == null, limit);
                Wait("Runs in Train office's configuration directory");
                app.Press(Key.Escape);
                app.RunUntil(() => !modal.IsMounted, limit);
                Wait("Install…");
            }
            finally { app.Await(shell.ShutDownForQuit(), limit); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            root.Delete(true);
        }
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
