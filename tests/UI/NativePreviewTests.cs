#if TCODE_TEST_WEBKIT
using System.Buffers.Binary;
using System.Collections.Concurrent;
using System.Net;
using System.Net.Sockets;
using System.Runtime.InteropServices;
using System.Text;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;
using Fuju;
using Meziantou.Framework.Imaging;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed partial class NativePreviewTests
{
    private const string X11 = "libX11.so.6";
    [DllImport(X11)] private static extern nint XOpenDisplay(nint name);
    [DllImport(X11)] private static extern nuint XDefaultRootWindow(nint display);
    [DllImport(X11)] private static extern nuint XCreateSimpleWindow(nint display, nuint parent, int x, int y,
        uint width, uint height, uint border, nuint foreground, nuint background);
    [DllImport(X11)] private static extern int XMapWindow(nint display, nuint window);
    [DllImport(X11)] private static extern int XSync(nint display, int discard);
    [DllImport(X11)] private static extern int XCloseDisplay(nint display);

    private sealed class Loop : SynchronizationContext
    {
        private readonly ConcurrentQueue<Action> work = new();
        public override void Post(SendOrPostCallback callback, object? state) => work.Enqueue(() => callback(state));

        internal T Wait<T>(Workspace.GtkPreview view, Task<T> result)
        {
            var end = Environment.TickCount64 + 20_000;
            while (!result.IsCompleted)
            {
                view.Pump();
                while (work.TryDequeue(out var step)) step();
                if (Environment.TickCount64 >= end) throw new TimeoutException("WebKitGTK did not reply.");
                Thread.Sleep(5);
            }
            return result.GetAwaiter().GetResult();
        }
    }

    internal static async Task Serve(TcpListener listener, CancellationToken token, Action<string>? request = null)
    {
        try
        {
            while (!token.IsCancellationRequested)
            {
                using var client = await listener.AcceptTcpClientAsync(token).ConfigureAwait(false);
                var wire = client.GetStream();
                using var reader = new StreamReader(wire);
                var line = await reader.ReadLineAsync(token).ConfigureAwait(false);
                if (line == null) continue;
                request?.Invoke(line);
                while (await reader.ReadLineAsync(token).ConfigureAwait(false) is { Length: > 0 }) { }
                const string page = """
                    <!doctype html><meta charset="utf-8"><title>Preview test</title>
                    <style>body{height:1600px} button{width:120px;height:48px;border:0;background:skyblue}</style>
                    <h1>Preview</h1><input aria-label="Caption" id="field"><button onclick="document.title=field.value">Apply</button>
                    <img src="/picture" width="1" height="1"><script>console.error('From WebKit');</script>
                    """;
                byte[] data = Encoding.UTF8.GetBytes("HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Type: text/html; charset=utf-8\r\n\r\n" + page);
                await wire.WriteAsync(data, token).ConfigureAwait(false);
            }
        }
        catch (OperationCanceledException) when (token.IsCancellationRequested) { }
    }

    [TestMethod]
    public void NativeWebKitLoadsAndCapturesTheViewportAnElementAndTheFullDocument()
    {
        var display = XOpenDisplay(0);
        Assert.AreNotEqual(nint.Zero, display);
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        listener.Start();
        var address = "http://" + listener.LocalEndpoint + "/";
        using var cancel = new CancellationTokenSource();
        var server = Serve(listener, cancel.Token);
        var previous = SynchronizationContext.Current;
        var loop = new Loop();
        try
        {
            SynchronizationContext.SetSynchronizationContext(loop);
            var parent = XCreateSimpleWindow(display, XDefaultRootWindow(display), 0, 0, 800, 600, 0, 0, 0);
            XMapWindow(display, parent);
            XSync(display, 0);
            using var view = Workspace.GtkPreview.Open((nint)parent, null, PreviewDocument.Initialize);
            Assert.IsNotNull(view);
            view.SetVisible(true);
            view.Move(new Rect(0, 0, 640, 480), 1, 600);
            view.Navigate(address);
            var page = new PreviewDocument(view.Script);
            JsonObject Call(string name, JsonObject? args = null) => loop.Wait(view, page.Invoke(name, args ?? new(), default));
            var ready = loop.Wait(view, page.WaitFor(new() { ["selector"] = "button", ["text"] = "Preview" },
                current => current == address, () => view.Failure, default));
            Assert.IsTrue((bool?)ready["matched"]);
            var fullscreen = loop.Wait(view, view.Script("return document.fullscreenEnabled || document.webkitFullscreenEnabled || false", false));
            Assert.AreEqual(false, (bool?)fullscreen);
            var outline = (string)Call("snapshot")["outline"]!;
            Assert.Contains("textbox \"Caption\"", outline);
            var reference = Regex.Match(outline, @"(@e\d+) button").Groups[1].Value;
            Assert.IsNotEmpty(reference);
            Call("type", new() { ["selector"] = "#field", ["text"] = "新标题" });
            Call("click", new() { ["ref"] = reference });
            var status = Call("status");
            Assert.AreEqual("新标题", (string?)status["title"]);
            Assert.AreEqual("From WebKit", (string?)status["console"]?["recentErrors"]?[0]?["text"]);
            var bounds = Call("rect", new() { ["ref"] = reference });
            (int Width, int Height) Screenshot(bool full, JsonObject? region)
            {
                byte[] png = Convert.FromBase64String(loop.Wait(view, view.Screenshot(full, region)));
                Assert.IsTrue(png.AsSpan(1, 3).SequenceEqual("PNG"u8));
                if (region != null)
                {
                    using var button = Image.Load<Rgba32>(png);
                    var sample = button.Frames[0][10, 12];
                    Assert.AreEqual((135, 206, 235), ((int)sample.R, (int)sample.G, (int)sample.B),
                        "The crop must contain the sky-blue button.");
                }
                return (BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(16)), BinaryPrimitives.ReadInt32BigEndian(png.AsSpan(20)));
            }
            Assert.AreEqual((640, 480), Screenshot(false, null));
            double scale = (double)bounds["dpr"]!;
            Assert.AreEqual(((int)Math.Round(120 * scale), (int)Math.Round(48 * scale)), Screenshot(false, bounds));
            loop.Wait(view, view.Script("document.querySelector('button').style.cssText='position:fixed;left:-40px;top:90px'; return true;", false));
            var clipped = Call("rect", new() { ["ref"] = reference });
            Assert.AreEqual(((int)Math.Round(80 * scale), (int)Math.Round(48 * scale)), Screenshot(false, clipped));
            Assert.IsTrue(Screenshot(true, null).Height >= 1600);
            view.SetVisible(false);
            view.Pump();
        }
        finally
        {
            SynchronizationContext.SetSynchronizationContext(previous);
            cancel.Cancel();
            XCloseDisplay(display);
            server.GetAwaiter().GetResult();
        }
    }
}
#endif
