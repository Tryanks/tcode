using System.IO.Pipelines;
using System.Net;
using System.Net.Security;
using System.Net.Sockets;
using System.Net.WebSockets;
using System.Security.Authentication;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using Microsoft.Extensions.Logging.Abstractions;

namespace Tcode.Traverse.Tests;

public sealed partial class InstanceTests
{
    private static ClientWebSocket Socket(string? forwarded = null, string? latency = null)
    {
        var client = new ClientWebSocket();
        client.Options.Proxy = null;
        client.Options.CollectHttpResponseDetails = true;
        client.Options.AddSubProtocol("iroh-relay-v2");
        if (forwarded != null) client.Options.SetRequestHeader("X-Forwarded-For", forwarded);
        if (latency != null) client.Options.SetRequestHeader("X-TCP-RTT", latency);
        return client;
    }

    [TestMethod]
    public async Task RegionQuotaIsHeldForAnOpenSocketAndReleasedWhenItCloses()
    {
        var settings = new RegionSettings(true, true, 80, 1, [IPNetwork.Parse("192.0.2.0/24")]);
        await using var server = await Instance.StartAsync(Local with { Lock = settings }, Updated, Cancel);
        var uri = new Uri($"ws://{server.Http}/relay");
        using var first = Socket();
        await first.ConnectAsync(uri, Cancel);
        using var far = Socket("198.51.100.1", "80001");
        await Assert.ThrowsAsync<WebSocketException>(() => far.ConnectAsync(uri, Cancel));
        Assert.AreEqual(HttpStatusCode.Forbidden, far.HttpStatusCode);
        using var close = Socket("198.51.100.2", "80000");
        await close.ConnectAsync(uri, Cancel);
        using var nearby = Socket("192.0.2.130, 198.51.100.1", "180000");
        await nearby.ConnectAsync(uri, Cancel);
        first.Abort();
        using var retry = CancellationTokenSource.CreateLinkedTokenSource(Cancel);
        retry.CancelAfter(TimeSpan.FromSeconds(4));
        while (true)
        {
            using var again = Socket();
            try
            {
                await again.ConnectAsync(uri, retry.Token);
                Assert.AreEqual(WebSocketState.Open, again.State);
                break;
            }
            catch (WebSocketException) when (again.HttpStatusCode == HttpStatusCode.Forbidden)
            {
                await Task.Delay(30, retry.Token);
            }
        }
    }

    [TestMethod]
    public async Task UntrustedHeadersCannotClaimATrustedRegion()
    {
        var settings = new RegionSettings(true, false, 80, 1, [IPNetwork.Parse("192.0.2.0/24")]);
        await using var server = await Instance.StartAsync(Local with { Lock = settings }, Updated, Cancel);
        var uri = new Uri($"ws://{server.Http}/relay");
        using var first = Socket();
        await first.ConnectAsync(uri, Cancel);
        using var denied = Socket("192.0.2.130", "1");
        await Assert.ThrowsAsync<WebSocketException>(() => denied.ConnectAsync(uri, Cancel));
        Assert.AreEqual(HttpStatusCode.Forbidden, denied.HttpStatusCode);
    }

    [TestMethod]
    public async Task OnlyAcmeAlpnGoesToTheCertificateIssuer()
    {
        async Task<bool> Check(params SslApplicationProtocol[] protocols)
        {
            using var receiver = new TcpListener(IPAddress.Loopback, 0);
            receiver.Start();
            using var sender = new TcpClient();
            await sender.ConnectAsync((IPEndPoint)receiver.LocalEndpoint, Cancel);
            using var socket = await receiver.AcceptTcpClientAsync(Cancel);
            await using var transport = new SslStream(sender.GetStream());
            var hello = transport.AuthenticateAsClientAsync(new SslClientAuthenticationOptions
            {
                TargetHost = "localhost", ApplicationProtocols = [.. protocols],
                EnabledSslProtocols = SslProtocols.Tls12 | SslProtocols.Tls13
            }, Cancel);
            var pipe = PipeReader.Create(socket.GetStream());
            var routing = Certificates.IsAcmeAsync(pipe, Cancel).AsTask();
            if (await Task.WhenAny(hello, routing) == hello) await hello;
            var routed = await routing;
            var data = await pipe.ReadAsync(Cancel);
            Assert.AreEqual((byte)22, data.Buffer.FirstSpan[0]);
            pipe.AdvanceTo(data.Buffer.End);
            await pipe.CompleteAsync();
            socket.Close();
            try { await hello; }
            catch (Exception error) when (error is IOException or AuthenticationException) { }
            return routed;
        }
        var challenge = new SslApplicationProtocol("acme-tls/1");
        Assert.IsTrue(await Check(challenge));
        Assert.IsFalse(await Check(SslApplicationProtocol.Http11));
        Assert.IsFalse(await Check(challenge, SslApplicationProtocol.Http11));
    }

    [TestMethod]
    public void CachedAcmeCertificateLoadsWithoutRegisteringAnAccount()
    {
        using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        var request = new CertificateRequest("CN=localhost", key, HashAlgorithmName.SHA256);
        using var cert = request.CreateSelfSigned(DateTimeOffset.UtcNow.AddDays(-1), DateTimeOffset.UtcNow.AddDays(1));
        var config = Config.Parse(Config.Template) with { Hostname = "localhost", DataDir = root.FullName };
        var cache = Certificates.CachePath(config);
        Directory.CreateDirectory(Path.GetDirectoryName(cache)!);
        File.WriteAllText(cache, key.ExportPkcs8PrivateKeyPem() + "\n" + cert.ExportCertificatePem());
        using var certificates = new Certificates(config, NullLogger.Instance);
        Assert.IsTrue(certificates.Matches(cert));
        using var other = request.CreateSelfSigned(DateTimeOffset.UtcNow.AddDays(-1), DateTimeOffset.UtcNow.AddDays(1));
        Assert.IsFalse(certificates.Matches(other));
    }
}
