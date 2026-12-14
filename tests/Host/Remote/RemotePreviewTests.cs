using System.Net;
using System.Net.Sockets;
using System.Text;
using Tcode.Remote;

namespace Tcode.Host.Tests;

public partial class NativeHostingTests
{
    private async Task<string> HeadersAsync(Stream stream)
    {
        var text = new StringBuilder();
        var next = new byte[1];
        while (text.Length < 8192)
        {
            await stream.ReadExactlyAsync(next, Cancel);
            text.Append((char)next[0]);
            if (text.Length >= 4 && text.ToString(text.Length - 4, 4) == "\r\n\r\n") return text.ToString();
        }
        throw new InvalidDataException("Long header.");
    }

    [TestMethod]
    public async Task PreviewMapsLoopbackRetainsLogicalAddressAndHalfCloses()
    {
        await using var host = await StartAsync("preview");
        await using var client = new RemoteClient(Folder("browser"));
        var saved = await client.PairAsync(await Invite(host), "127.0.0.1", Cancel);
        await using var connection = await client.ConnectAsync(saved.Required("host_id"), Cancel);
        using var server = new TcpListener(IPAddress.Loopback, 0);
        server.Start();
        var url = $"http://{server.LocalEndpoint}/app?a=1#index";
        var preview = new RemotePreview(connection);
        var mapped = new Uri(await preview.ResolveAsync(url, Cancel));
        Assert.AreNotEqual(url, mapped.AbsoluteUri);
        Assert.AreEqual(url, preview.Logical(mapped.AbsoluteUri));
        Assert.AreEqual(mapped.AbsoluteUri, await preview.ResolveAsync(url, Cancel));
        Assert.AreEqual("https://example.invalid/", await preview.ResolveAsync("https://example.invalid/", Cancel));
        using (var browser = new TcpClient())
        {
            await browser.ConnectAsync(mapped.IdnHost, mapped.Port, Cancel);
            using var input = browser.GetStream();
            await input.WriteAsync("hello"u8.ToArray(), Cancel);
            browser.Client.Shutdown(SocketShutdown.Send);
            using var service = await server.AcceptTcpClientAsync(Cancel);
            using var remote = new StreamReader(service.GetStream(), leaveOpen: true);
            Assert.AreEqual("hello", await remote.ReadToEndAsync(Cancel));
            await service.GetStream().WriteAsync("saved"u8.ToArray(), Cancel);
            service.Client.Shutdown(SocketShutdown.Send);
            using var listener = new StreamReader(input);
            Assert.AreEqual("saved", await listener.ReadToEndAsync(Cancel));
        }
        await preview.DisposeAsync();
        using var late = new TcpClient();
        await Assert.ThrowsAsync<SocketException>(() => late.ConnectAsync(mapped.IdnHost, mapped.Port, Cancel).AsTask());
    }

    [TestMethod]
    public async Task PreviewProxyRoutesHttpChunkedBodiesConnectAndUpgrade()
    {
        await using var host = await StartAsync("proxy");
        await using var client = new RemoteClient(Folder("browser"));
        var saved = await client.PairAsync(await Invite(host), "127.0.0.1", Cancel);
        await using var connection = await client.ConnectAsync(saved.Required("host_id"), Cancel);
        await using var preview = new RemotePreview(connection);
        var proxy = new Uri(await preview.OpenProxyAsync(Cancel));
        using var server = new TcpListener(IPAddress.Loopback, 0);
        server.Start();
        using (var browser = new TcpClient())
        {
            await browser.ConnectAsync(proxy.IdnHost, proxy.Port, Cancel);
            var request = $"POST http://{server.LocalEndpoint}/app?name=test HTTP/1.1\r\nHost: local\r\n" +
                "Connection: close, X-Ignored\r\nX-Ignored: test\r\nTransfer-Encoding: chunked\r\n\r\n" +
                "4\r\ntest\r\n0\r\n\r\n";
            await browser.GetStream().WriteAsync(Encoding.ASCII.GetBytes(request), Cancel);
            using var service = await server.AcceptTcpClientAsync(Cancel);
            using var input = new StreamReader(service.GetStream(), leaveOpen: true);
            var forwarded = await input.ReadToEndAsync(Cancel);
            StringAssert.StartsWith(forwarded, $"POST /app?name=test HTTP/1.1\r\nHost: {server.LocalEndpoint}\r\n");
            Assert.IsFalse(forwarded.Contains("ignored", StringComparison.OrdinalIgnoreCase));
            StringAssert.EndsWith(forwarded, "4\r\ntest\r\n0\r\n\r\n");
            await service.GetStream().WriteAsync("HTTP/1.1 204 No Content\r\nContent-Length: 0\r\n\r\n"u8.ToArray(), Cancel);
            service.Client.Shutdown(SocketShutdown.Send);
            StringAssert.StartsWith(await HeadersAsync(browser.GetStream()), "HTTP/1.1 204");
        }
        foreach (var connect in new[] { true, false })
        {
            using var browser = new TcpClient();
            await browser.ConnectAsync(proxy.IdnHost, proxy.Port, Cancel);
            var line = connect ? $"CONNECT {server.LocalEndpoint} HTTP/1.1\r\n\r\n"
                : $"GET http://{server.LocalEndpoint}/socket HTTP/1.1\r\nConnection: Upgrade\r\nUpgrade: websocket\r\n\r\n";
            await browser.GetStream().WriteAsync(Encoding.ASCII.GetBytes(line), Cancel);
            using var service = await server.AcceptTcpClientAsync(Cancel);
            if (!connect)
            {
                StringAssert.Contains(await HeadersAsync(service.GetStream()), "Connection: Upgrade");
                await service.GetStream().WriteAsync("HTTP/1.1 101 Switching Protocols\r\n\r\n"u8.ToArray(), Cancel);
            }
            StringAssert.StartsWith(await HeadersAsync(browser.GetStream()), connect ? "HTTP/1.1 200" : "HTTP/1.1 101");
            await browser.GetStream().WriteAsync("stream"u8.ToArray(), Cancel);
            var body = new byte[6];
            await service.GetStream().ReadExactlyAsync(body, Cancel);
            CollectionAssert.AreEqual("stream"u8.ToArray(), body);
        }
    }
}
