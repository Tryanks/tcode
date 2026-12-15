using System.Net;
using System.Net.Sockets;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class VisualCardTests
{
    private static string Visual(string? path, string? html = null)
    {
        var input = new JsonObject { ["title"] = "Chart", ["path"] = path, ["html"] = html };
        var content = new JsonObject
        {
            ["kind"] = "tool_call", ["name"] = "mcp__tcode_visualize__visualize", ["status"] = "completed",
            ["input"] = input, ["output"] = """{"rendered":true,"title":"Chart"}"""
        };
        return new JsonObject { ["type"] = "item_completed", ["id"] = "chart", ["content"] = content }.ToJsonString();
    }

    private static void Copy(TimelineFixture fixture, string expected)
    {
        var app = fixture.App;
        app.RunUntilIdle();
        var bounds = app.Within("visualize-page-chart").FindByLabel("Copy HTML").BoundsInWindow;
        app.Window.Click(new Point(bounds.X + bounds.Width / 2, bounds.Y + bounds.Height / 2));
        app.RunUntil(() => app.Platform.TestClipboard.Text == expected);
    }

    [TestMethod]
    public void FlexItemsRespectTheRouteWidthAndKeepTheirOwnLabels()
    {
        const string html = """
            <div style="display:flex;justify-content:space-between;align-items:center">
              <div>West Gate</div><div>Central</div><div>Harbour</div>
            </div>
            <div style="display:flex;justify-content:flex-end;gap:12px">
              <span>Platform</span><span>Five</span>
            </div>
            """;
        using var fixture = new TimelineFixture(("thread", [Visual(null, html)]));
        var app = fixture.App;
        app.RunUntilIdle();
        float Span()
        {
            var west = app.FindByText("West Gate").BoundsInWindow;
            var middle = app.FindByText("Central").BoundsInWindow;
            var east = app.FindByText("Harbour").BoundsInWindow;
            var left = middle.X - west.X - west.Width;
            var right = east.X - middle.X - middle.Width;
            Assert.IsGreaterThan(12f, left);
            Assert.AreEqual(left, right, 2f);
            var label = app.FindByText("Platform").BoundsInWindow;
            var platform = app.FindByText("Five").BoundsInWindow;
            Assert.AreEqual(12f, platform.X - label.X - label.Width, 1f);
            Assert.AreEqual(east.X + east.Width, platform.X + platform.Width, 1f);
            return east.X + east.Width - west.X;
        }
        float wide = Span();
        app.Window.Resize(new Size(640, 850), 1);
        app.RunUntilIdle();
        Assert.IsLessThan(wide, Span());
    }

    [TestMethod]
    public void InlinePageWinsOverTheFileAndNeverFetchesExternalImagesOrRunsScript()
    {
        using var endpoint = new TcpListener(IPAddress.Loopback, 0);
        endpoint.Start();
        string url = $"http://127.0.0.1:{((IPEndPoint)endpoint.LocalEndpoint).Port}/";
        string html = $"""
            <div style="color: var(--chart-1)">Volume</div>
            <svg viewBox="0 0 400 100" aria-label="Trend"><path d="M0 100L400 0" stroke="var(--chart-1)"/></svg>
            <img src="{url}" alt="Offline"><script src="{url}">ignored</script><iframe src="{url}">ignored</iframe>
            """;
        using var fixture = new TimelineFixture(("thread", [Visual("absent.html", html)]));
        var app = fixture.App;
        app.RunUntilIdle();
        Assert.IsNotNull(app.FindByText("Volume"));
        Assert.IsNotNull(app.FindByText("Offline"));
        Assert.IsNotNull(app.FindByText("This visual displays static content. Scripts are disabled."));
        app.ExpectText("ignored").IsAbsent();
        float height = app.FindByLabel("Trend").BoundsInWindow.Height;
        app.SetThemeMode(ThemeMode.Dark);
        app.Window.Resize(new Size(640, 850), 1);
        app.RunUntil(() => app.FindByLabel("Trend").BoundsInWindow.Height < height);
        Copy(fixture, html);
        Assert.IsFalse(endpoint.Pending());
    }

    [TestMethod]
    public void HostPageReadsExactBytesAndHandlesMissingNonTextAndOversizedFiles()
    {
        var folder = Directory.CreateTempSubdirectory("tcode-chart-");
        try
        {
            var path = Path.Join(folder.FullName, "chart.html");
            const string html = "<strong>图表</strong>";
            File.WriteAllText(path, html);
            using (var fixture = new TimelineFixture(("thread", [Visual(path, "   ")])))
            {
                fixture.App.RunUntil(() => fixture.App.FindAll<TextNode>().Any(t => t.Content == "图表"));
                Copy(fixture, html);
            }
            void Check(string expected)
            {
                using var fixture = new TimelineFixture(("thread", [Visual(path)]));
                var app = fixture.App;
                app.RunUntil(() => app.FindAll<TextNode>().Any(t => t.Content.Contains(expected, StringComparison.Ordinal)));
            }
            File.WriteAllBytes(path, [0xFF, 0xFF]);
            Check("is not UTF-8 text");
            File.WriteAllBytes(path, new byte[512 * 1024 + 1]);
            Check("is larger than 512 KiB");
            File.Move(path, Path.Join(folder.FullName, "moved.html"));
            Check("Couldn't read");
        }
        finally { folder.Delete(true); }
    }
}
