using System.Text.Json.Nodes;
using Fuju;
using Fuju.Platform;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class DesktopLifecycleTests
{
    [TestMethod]
    public void MaximizingBeforeQuitPreservesTheLastNormalSizeForRestore()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-window-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            File.WriteAllText(Path.Combine(profile.FullName, "mobile.json"), """{"language":"en","window_size":[1080,720]}""");
            var app = new MainApp();
            var limit = TimeSpan.FromSeconds(30);
            UITest.Run(app, ui =>
            {
                ui.RunUntil(() => ui.TryFind(n => n is Workspace { Online: true }) != null, limit);
                var workspace = ui.Find<Workspace>();
                ui.Window.Resize(new Size(1160, 825), 1);
                ui.RunUntilIdle();
                ui.Window.UserSetsState(WindowState.Maximized);
                ui.Window.Resize(new Size(1920, 1176), 1);
                ui.RunUntilIdle();
                if (OperatingSystem.IsMacOS())
                {
                    ui.Window.RequestClose();
                    ui.RunUntil(() => !ui.Window.IsVisible, limit);
                    Assert.IsFalse(ui.Host.IsClosed);
                    Assert.IsTrue(workspace.Online);
                    app.ShowMainWindow();
                    ui.RunUntil(() => ui.Window.IsVisible, limit);
                }
                Assert.IsTrue(ui.Await(app.Quit(), limit));
            });
            var saved = JsonNode.Parse(File.ReadAllText(Path.Combine(profile.FullName, "mobile.json")))!;
            Assert.AreEqual(true, (bool?)saved["window_maximized"]);
            Assert.AreEqual(1160, (int?)saved["window_size"]?[0]);
            Assert.AreEqual(825, (int?)saved["window_size"]?[1]);
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(true);
        }
    }
}
