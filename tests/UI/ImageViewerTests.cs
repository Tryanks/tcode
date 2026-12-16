using System.Text.Json.Nodes;
using Fuju;
using Fuju.Imaging;
using Fuju.Testing;
using Fuju.Platform;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class ImageViewerTests
{
    [TestMethod]
    public void OriginalCompletesOnlyAtItsDeclaredLength()
    {
        var partial = new ImageTransferProgress(0, 5, null, null).Receive(2);
        Assert.Throws<EndOfStreamException>(partial.VerifyComplete);
        Assert.Throws<InvalidDataException>(() => partial.Receive(4));
        partial.Receive(3).VerifyComplete();
        new ImageTransferProgress(0, null, null, null).Receive(5).VerifyComplete();
    }

    [TestMethod]
    public void ViewerFitsTheOriginalAndKeepsThePointerAnchorWhileZooming()
    {
        var profile = Directory.CreateTempSubdirectory("tcode-image-viewer-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            using var app = UITest.Mount(() => UI.Stack(new Machines(), Fuju.Fluent.FluentUI.ProgressRing()), new Size(390, 844));
            var workspace = app.Find<Workspace>();
            try
            {
                var original = SvgSource.FromText("""
                    <svg xmlns="http://www.w3.org/2000/svg" width="716" height="358" viewBox="0 0 716 358">
                      <rect width="716" height="358" fill="#1d6286" />
                    </svg>
                    """);
                workspace.OpenImage("Notebook cover", original);
                var stage = app.Find<ImageViewerStage>();
                void Zoom(char key, int percent, float width)
                {
                    app.Press(key);
                    app.AdvanceTime(TimeSpan.FromMilliseconds(200));
                    Assert.AreEqual(percent, stage.Percent.Value);
                    Assert.AreEqual(width, stage.Picture.BoundsInWindow.Width, .01);
                }

                app.RunUntil(() => stage.Percent.Value == 50);
                var initial = stage.Picture.BoundsInWindow;
                Assert.AreEqual(16, initial.X, .01);
                Assert.AreEqual(332, initial.Y, .01);
                Assert.AreEqual(358, initial.Width, .01);
                stage.Transfer(true, new Size(1432, 716));
                app.RunUntil(() => stage.Percent.Value == 25);
                stage.Transfer(false);
                app.RunUntil(() => stage.Picture.BoundsInWindow.Width == 358);
                Assert.AreEqual(25, stage.Percent.Value);
                stage.Transfer(true);
                stage.Transfer(false);
                app.Window.SetSafeAreaInsets(new Edges(8, 20, 16, 24));
                app.RunUntil(() => stage.Percent.Value == 47 && app.FindByTestId("image-viewer-toolbar").BoundsInWindow.Y == 20);
                Assert.AreEqual(8, app.FindByTestId("image-viewer-toolbar").BoundsInWindow.X);
                app.Window.SetSafeAreaInsets(default);
                app.RunUntil(() => stage.Percent.Value == 50);
                Zoom('1', 100, 716);
                app.Window.Scroll(new Point(120, 422), 0, -48, precise: false);
                app.RunUntil(() => stage.Percent.Value == 125);
                var enlarged = stage.Picture.BoundsInWindow;
                Assert.AreEqual(895, enlarged.Width, .01);
                Assert.AreEqual(120 - (120 - (390 - 716) / 2f) * 1.25f, enlarged.X, .5);
                app.Window.Down(new Point(195, 422));
                app.Window.Move(new Point(260, 422));
                app.Window.Up(new Point(260, 422));
                app.RunUntil(() => stage.Picture.BoundsInWindow.X > enlarged.X + 64);
                app.Window.Down(new Point(170, 422));
                app.Window.Move(new Point(175, 422));
                app.Window.Move(new Point(175, 25));
                app.Window.Up(new Point(175, 25));
                app.RunUntilIdle();
                float afterRelease = stage.Picture.BoundsInWindow.X;
                app.Window.Move(new Point(240, 422));
                app.RunUntilIdle();
                Assert.AreEqual(afterRelease, stage.Picture.BoundsInWindow.X,
                    "Releasing a drag over the toolbar must end the pan.");
                app.Window.Down(new Point(55, 422));
                app.Window.Move(new Point(385, 422));
                app.RunUntilIdle();
                float edge = stage.Picture.BoundsInWindow.X;
                app.Window.Move(new Point(375, 422));
                app.RunUntilIdle();
                Assert.AreEqual(edge - 10, stage.Picture.BoundsInWindow.X, .01,
                    "Reversing a drag at the edge must move immediately.");
                app.Window.Up(new Point(375, 422));
                Zoom('0', 50, 358);
                var stationary = new PointerEvent(PointerEventKind.Down, new Point(150, 422), PointerButton.Primary)
                    { PointerType = PointerType.Touch, PointerId = 1 };
                var moving = stationary with { Position = new Point(210, 422), PointerId = 2 };
                app.Window.Pointer(stationary);
                app.Window.Pointer(moving);
                moving = moving with { Kind = PointerEventKind.Move, Position = new Point(270, 422) };
                app.Window.Pointer(moving);
                app.RunUntil(() => stage.Percent.Value == 100);
                Assert.AreEqual(150 - (150 - initial.X) * 2, stage.Picture.BoundsInWindow.X, .5f,
                    "The pixel under the stationary finger must remain under that finger.");
                app.Window.Pointer(moving with { Kind = PointerEventKind.Up });
                app.Window.Pointer(stationary with { Kind = PointerEventKind.Up });
                Zoom('0', 50, 358);
                app.Window.Click(new Point(195, 100));
                app.RunUntil(() => !app.FindAll<Node>().Any(node => node.TestIdentifier == "image-viewer"));
                app.RunUntil(() => workspace.Online, TimeSpan.FromSeconds(30));
                string path = Path.Combine(profile.FullName, "Notebook cover.svg");
                var target = new JsonObject { ["type"] = "file", ["path"] = path };
                workspace.OpenImage("Notebook cover", null, target);
                var viewer = app.Within("image-viewer");
                app.RunUntil(() => viewer.FindAll<TextNode>().Any(node => node.Content == "Retry" && node.BoundsInWindow.Width > 0));
                File.WriteAllBytes(path, "An expired attachment is no longer an image."u8.ToArray());
                app.Click(viewer.FindByText("Retry"));
                app.RunUntil(() => viewer.FindAll<TextNode>().Any(node => node.Content == "Retry" && node.BoundsInWindow.Width > 0));
                File.WriteAllText(path, """
                    <svg xmlns="http://www.w3.org/2000/svg" width="80" height="40"><rect width="80" height="40" /></svg>
                    """);
                app.Click(viewer.FindByText("Retry"));
                var retryStage = app.Find<ImageViewerStage>();
                app.RunUntil(() => retryStage.Picture.NaturalSize == new Size(80, 40));
                app.Press(Key.Escape);
                app.RunUntil(() => !app.FindAll<Node>().Any(node => node.TestIdentifier == "image-viewer"));

                File.WriteAllBytes(path, "The server returned an expired file."u8.ToArray());
                workspace.OpenImage("Notebook cover", original, target);
                var retained = app.Find<ImageViewerStage>();
                app.RunUntil(() => app.Within("image-viewer").FindAll<TextNode>().Any(node => node.Content == "Retry")
                    && retained.Picture.LoadState == ImageLoadState.Loaded);
                Assert.AreEqual(new Size(716, 358), retained.Picture.NaturalSize);
                app.Press(Key.Escape);
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(true);
        }
    }
}
