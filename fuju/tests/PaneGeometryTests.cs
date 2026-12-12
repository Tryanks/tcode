using Fuju;
using Fuju.Testing;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class PaneGeometryTests
{
    [TestMethod]
    public void CommandPaletteOffersOnlySplitsThatFitNextToTheSidebar()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-pane-geometry-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            File.WriteAllText(Path.Combine(directory.FullName, "mobile.json"), """{"language":"en","sidebar_collapsed":false}""");
            using var app = UITest.Mount(() => new Machines(), new Size(1200, 844));
            var workspace = app.Find<Workspace>();
            bool HasAction(string label) => app.FindAll<TextNode>().Any(node => node.Content == label);
            try
            {
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(30));
                void Check(int width, bool down, bool right)
                {
                    app.Window.Resize(new Size(width, 844), 1);
                    app.Window.Frame();
                    var search = app.Find(node => node.TestIdentifier == "sidebar-search").BoundsInWindow;
                    app.Window.Click(new Point(search.X + search.Width / 2, search.Y + search.Height / 2));
                    app.RunUntil(() => HasAction("Open settings"));
                    Assert.AreEqual(down, HasAction("Split down"), $"Split down at {width}px");
                    Assert.AreEqual(right, HasAction("Split right"), $"Split right at {width}px");
                    Assert.IsFalse(HasAction("Single pane"));
                    app.Press(Key.Escape);
                    app.RunUntil(() => workspace.Page != "palette");
                }
                // The 255 px sidebar leaves a minimum 490 px for chat. Two columns each need 300 + 28 px.
                Check(744, false, false);
                Check(745, true, false);
                Check(910, true, false);
                Check(911, true, true);
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(true);
        }
    }
}
