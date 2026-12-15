#if TCODE_TEST_WEBKIT
using System.Buffers.Binary;
using System.Collections.Concurrent;
using System.Net;
using System.Net.Sockets;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Fuju;
using Fuju.Linux;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class WaylandPreviewTests
{
    [TestMethod]
    public void CompositedWpePagesUseSeparateRoutesAndCaptureNativeDocuments()
    {
        using var local = new TcpListener(IPAddress.Loopback, 0);
        using var proxy = new TcpListener(IPAddress.Loopback, 0);
        local.Start();
        proxy.Start();
        using var cancel = new CancellationTokenSource(TimeSpan.FromSeconds(50));
        var requests = new ConcurrentQueue<string>();
        var servers = Task.WhenAll(NativePreviewTests.Serve(local, cancel.Token),
            NativePreviewTests.Serve(proxy, cancel.Token, requests.Enqueue));
        using var platform = new LinuxPlatform();
        Assert.AreEqual(LinuxBackend.Wayland, platform.Backend);
        DesignWindow.Wayland = true;
        try
        {
            var test = new WindowTest(platform, "http://" + local.LocalEndpoint + "/",
                new Uri("http://" + proxy.LocalEndpoint + "/"), cancel.Token);
            Assert.AreEqual(0, App.Run(test, platform));
            if (test.Failure != null) System.Runtime.ExceptionServices.ExceptionDispatchInfo.Capture(test.Failure).Throw();
            Assert.IsTrue(test.Completed);
            Assert.IsTrue(requests.Any(r => r.StartsWith("GET http://review.invalid/page ")));
            Assert.IsTrue(requests.Any(r => r.StartsWith("GET http://review.invalid/picture ")));
            Assert.IsFalse(requests.Any(r => r.Contains(local.LocalEndpoint.ToString()!, StringComparison.Ordinal)));
        }
        finally
        {
            DesignWindow.Wayland = false;
            cancel.Cancel();
            servers.GetAwaiter().GetResult();
        }
    }

    private sealed class WindowTest(LinuxPlatform platform, string local, Uri proxy, CancellationToken token) : App
    {
        internal bool Completed;
        internal Exception? Failure;

        protected override Window MainWindow() => new("Preview", new Size(1280, 480), () =>
        {
            var a = Workspace.WaylandPreview.Open(null, PreviewDocument.Initialize);
            var b = Workspace.WaylandPreview.Open(proxy, PreviewDocument.Initialize);
            Assert.IsNotNull(a);
            Assert.IsNotNull(b);
            var row = Row(a.Content(), b.Content()).AlignItems(Align.Stretch).Grow();
            var window = AppWindow.Current;
            window.Post(() => _ = RunChecks(a, b));
            return row;
        });

        private async Task RunChecks(Workspace.WaylandPreview direct, Workspace.WaylandPreview remote)
        {
            try
            {
                await Exercise(direct, local);
                await Exercise(remote, "http://review.invalid/page");
                Completed = true;
            }
            catch (Exception failure) { Failure = failure; }
            finally
            {
                direct.Dispose();
                remote.Dispose();
                platform.Quit();
            }
        }

        private async Task Exercise(Workspace.WaylandPreview view, string address)
        {
            view.SetVisible(true);
            view.Move(new Rect(0, 0, 640, 480), 1, 480);
            view.Pump();
            view.Navigate(address);
            var page = new PreviewDocument(view.Script);
            var ready = await page.WaitFor(new() { ["selector"] = "button", ["text"] = "Preview" },
                current => current == address, () => view.Failure, token);
            Assert.IsTrue((bool?)ready["matched"], ready.ToJsonString());
            await ExpectVisibility("visible");
            view.SetVisible(false);
            await ExpectVisibility("hidden");
            view.SetVisible(true);
            await ExpectVisibility("visible");

            async Task ExpectVisibility(string state)
            {
                var started = TimeProvider.System.GetTimestamp();
                while (TimeProvider.System.GetElapsedTime(started) < TimeSpan.FromSeconds(5))
                {
                    if ((string?)await view.Script("return document.visibilityState", false) == state) return;
                    await Task.Delay(25, token);
                }
                Assert.AreEqual(state, (string?)await view.Script("return document.visibilityState", false));
            }

            var fullscreen = await view.Script("return document.fullscreenEnabled || document.webkitFullscreenEnabled || false", false);
            Assert.AreEqual(false, (bool?)fullscreen);
            var outline = (string)(await page.Invoke("snapshot", new(), token))["outline"]!;
            Assert.Contains("textbox \"Caption\"", outline);
            string button = Regex.Match(outline, @"(@e\d+) button").Groups[1].Value;
            Assert.IsNotEmpty(button);
            await page.Invoke("type", new() { ["selector"] = "#field", ["text"] = "新标题" }, token);
            await page.Invoke("click", new() { ["ref"] = button }, token);
            var status = await page.Invoke("status", new(), token);
            Assert.AreEqual("新标题", (string?)status["title"]);
            Assert.AreEqual("From WebKit", (string?)status["console"]?["recentErrors"]?[0]?["text"]);
            var bounds = await page.Invoke("rect", new() { ["ref"] = button }, token);
            async Task<(int Width, int Height)> Capture(bool full, JsonNode? region)
            {
                byte[] png = Convert.FromBase64String(await view.Screenshot(full, region).WaitAsync(token));
                Assert.IsTrue(png.AsSpan(1, 3).SequenceEqual("PNG"u8));
                return (BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(16)), BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(20)));
            }
            Assert.AreEqual((640, 480), await Capture(false, null));
            Assert.AreEqual((120, 48), await Capture(false, bounds));
            Assert.IsTrue((await Capture(true, null)).Height >= 1600);
        }
    }
}
#endif
