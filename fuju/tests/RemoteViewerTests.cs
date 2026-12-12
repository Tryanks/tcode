using System.Net;
using System.Net.Sockets;
using System.Text;
using Fuju;
using Fuju.Imaging;
using Fuju.Testing;
using static Fuju.UI;

namespace Tcode.Tests;

[TestClass]
[DoNotParallelize]
public sealed class RemoteViewerTests
{
    [TestMethod]
    [DataRow("cover.svg", false)]
    [DataRow("asset", false)]
    [DataRow("expired", true)]
    public void HttpImageLinksOpenOnTheDeviceAndReportExpiredResources(string endpoint, bool expired)
    {
        var profile = Directory.CreateTempSubdirectory("tcode-http-viewer-");
        string? previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        using var listener = new TcpListener(IPAddress.Loopback, 0);
        using var cancel = new CancellationTokenSource();
        listener.Start();
        var server = Serve(listener, expired, cancel.Token);
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", profile.FullName);
            var owner = new Signal<Workspace?>(null);
            string address = $"http://127.0.0.1:{((IPEndPoint)listener.LocalEndpoint).Port}/{endpoint}";
            using var app = UITest.Mount(() => Stack(new Machines(), Dynamic(() => owner.Value is { } workspace
                    ? Workspace.MessageMarkdown($"![Reference sheet]({address})", workspace) : Spacer())),
                new Size(800, 600), new TestOptions { ImageDecoder = new NativeImageDecoder() });
            var workspace = app.Find<Workspace>();
            try
            {
                owner.Value = workspace;
                app.RunUntil(() => app.FindAll<ImageNode>().Any(node => expired ? node.LoadState == ImageLoadState.Failed :
                    node.LoadState == ImageLoadState.Loaded && node.NaturalSize == new Size(80, 40)), TimeSpan.FromSeconds(30));
                app.Click(app.FindByLabel("Reference sheet"));
                if (expired)
                {
                    app.RunUntil(() => app.Find<ImageViewerStage>().Picture.LoadState == ImageLoadState.Failed);
                    var labels = app.Within("image-viewer").FindAll<TextNode>().Select(node => node.Content).ToArray();
                    CollectionAssert.Contains(labels, "This image could not be loaded.");
                    CollectionAssert.DoesNotContain(labels, "Retry");
                }
                else
                {
                    app.RunUntil(() => app.Find<ImageViewerStage>().Percent.Value == 100);
                    Assert.AreEqual(new Size(80, 40), app.Find<ImageViewerStage>().Picture.NaturalSize);
                }
                app.Press(Key.Escape);
            }
            finally { app.Await(workspace.ShutDownForQuit(), TimeSpan.FromSeconds(30)); }
        }
        finally
        {
            cancel.Cancel();
            listener.Stop();
            server.GetAwaiter().GetResult();
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            profile.Delete(true);
        }
    }

    private static async Task Serve(TcpListener listener, bool expired, CancellationToken cancel)
    {
        byte[] svg = "<svg xmlns='http://www.w3.org/2000/svg' width='80' height='40'><rect width='80' height='40'/></svg>"u8.ToArray();
        var status = expired ? "410 Gone" : "200 OK";
        byte[] body = expired ? [] : svg;
        byte[] header = Encoding.ASCII.GetBytes($"HTTP/1.1 {status}\r\nContent-Type: image/svg+xml\r\nContent-Length: {body.Length}\r\nConnection: close\r\n\r\n");
        try
        {
            while (!cancel.IsCancellationRequested)
            {
                using var client = await listener.AcceptTcpClientAsync(cancel);
                using var stream = client.GetStream();
                using var request = new StreamReader(stream, leaveOpen: true);
                while (await request.ReadLineAsync(cancel) is { Length: > 0 }) { }
                await stream.WriteAsync(header, cancel);
                await stream.WriteAsync(body, cancel);
            }
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { }
        catch (SocketException) when (cancel.IsCancellationRequested) { }
    }
}
