using System.Net;
using System.Net.Sockets;
using System.Net.WebSockets;
using System.Security.Cryptography;
using System.Security.Cryptography.X509Certificates;
using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Traverse.Tests;

[TestClass]
public sealed partial class InstanceTests
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory();
    private readonly CancellationTokenSource deadline = new(TimeSpan.FromSeconds(30));
    private readonly HttpClient client = new(new SocketsHttpHandler { UseProxy = false });
    private CancellationToken Cancel => deadline.Token;
    private Config Local => Config.Dev(root.FullName, "127.0.0.1:0");
    private static DateTimeOffset Updated => DateTimeOffset.FromUnixTimeSeconds(1800000000);
    private static string Url(Instance instance, string path) => new Uri(instance.Address, path).AbsoluteUri;

    [TestCleanup]
    public void Cleanup()
    {
        deadline.Dispose();
        client.Dispose();
        root.Delete(true);
    }

    [TestMethod]
    public void ExistingTomlPublicAddressAndStrictValidation()
    {
        var template = Config.Parse(Config.Template);
        Assert.IsTrue(template.Quic);
        Assert.AreEqual(7842, template.Relay.Bind.Port);
        Assert.AreEqual(443, template.Tls.Bind.Port);
        Assert.AreEqual(TimeSpan.FromDays(7), template.Store.Eviction);
        var config = Config.Parse("""
            hostname = "relay.example"
            region = "West"
            [tls]
            mode = "reloading"
            cert = "/etc/relay/full.pem"
            key = "/etc/relay/private.pem"
            bind = "[::]:8443"
            public_port = 443
            [lock]
            enabled = true
            trust_proxy_headers = true
            allow_cidrs = ["192.0.2.0/24"]
            [[peers]]
            url = "https://peer.example/"
            quic_port = 7890
            region = "East"
            """);
        Assert.IsTrue(config.Lock.Allowed[0].Contains(IPAddress.Parse("192.0.2.10")));
        var address = config.PublicBase(config.HttpBind, config.Tls.Bind.Port);
        Assert.AreEqual("https://relay.example/", address.AbsoluteUri);
        var manifest = config.Manifest(address, Updated, 7842);
        Assert.AreEqual("2027-01-15T08:00:00Z", (string?)manifest["updatedAt"]);
        Assert.AreEqual((ushort)7890, (ushort?)manifest["relays"]?[1]?["quic_port"]);
        Assert.AreEqual("https://relay.example/pkarr", (string?)manifest["pkarr"]?[0]);
        var proxy = Config.Parse("hostname = 'relay.example'\n[tls]\nmode = 'off'");
        Assert.IsFalse(proxy.Quic);
        Assert.AreEqual("https://relay.example/", proxy.PublicBase(config.HttpBind, 80).AbsoluteUri);
        foreach (var text in new[]
        {
            "", "[tls]\nmode = 'manual'", "[tls]\nmode = 'off'\n[pkarr]\nget_per_second = 0",
            "[tls]\nmode = 'off'\n[http]\nunknown = 1", "[tls]\nmode = 'off'\n[pkarr]\neviction = '0s'",
            "[tls]\nmode = 'off'\n[lock]\nenabled = true\nfar_connection_quota = 0"
        })
            Assert.Throws<InvalidDataException>(() => Config.Parse(text));
    }

    [TestMethod]
    public async Task SignedRecordsPersistRejectInvalidUpdatesAndEvict()
    {
        var secret = RandomNumberGenerator.GetBytes(32);
        var id = IrohEndpoint.PublicId(secret);
        var address = Pkarr.Address(id);
        var now = Pkarr.NowMicros;
        var packet = Pkarr.Create(secret, "https://relay.example/", now);
        var older = Pkarr.Create(secret, "https://old.example/", now - 1);
        await using (var host = await Instance.StartAsync(Local, Updated, Cancel))
        {
            Assert.IsNull(host.Https);
            Assert.IsNull(host.Discovery);
            var manifest = JsonNode.Parse(await client.GetStringAsync(Url(host, "relays.json"), Cancel))!;
            Assert.AreEqual(host.Address.AbsoluteUri, (string?)manifest["relays"]?[0]?["url"]);
            Assert.AreEqual(0, (int?)manifest["relays"]?[0]?["quic_port"]);
            Assert.AreEqual("ok", await client.GetStringAsync(Url(host, "healthz"), Cancel));
            var path = Url(host, "pkarr/" + address);
            async Task<int> Write(byte[] bytes)
            {
                using var result = await client.PutAsync(path, new ByteArrayContent(bytes), Cancel);
                return (int)result.StatusCode;
            }
            using var missing = await client.GetAsync(path, Cancel);
            Assert.AreEqual(HttpStatusCode.NotFound, missing.StatusCode);
            Assert.AreEqual("*", missing.Headers.GetValues("Access-Control-Allow-Origin").Single());
            Assert.AreEqual(204, await Write(packet));
            Assert.AreEqual(409, await Write(older));
            Assert.AreEqual(409, await Write(packet));
            Assert.AreEqual(413, await Write(new byte[Pkarr.MaxPayload + 1]));
            older[0] ^= 1;
            Assert.AreEqual(400, await Write(older));
            Assert.AreEqual(400, await Write([1, 2]));
            using var preflight = await client.SendAsync(new HttpRequestMessage(HttpMethod.Options, path), Cancel);
            Assert.AreEqual(HttpStatusCode.NoContent, preflight.StatusCode);
            Assert.AreEqual("GET, PUT, OPTIONS", preflight.Headers.GetValues("Access-Control-Allow-Methods").Single());
            CollectionAssert.AreEqual(packet, await client.GetByteArrayAsync(Url(host, address), Cancel));
            using var probe = new HttpRequestMessage(HttpMethod.Get, Url(host, "generate_204"));
            probe.Headers.Add("X-Iroh-Challenge", "A.B_23-4");
            using var result = await client.SendAsync(probe, Cancel);
            Assert.AreEqual(HttpStatusCode.NoContent, result.StatusCode);
            Assert.AreEqual("response A.B_23-4", result.Headers.GetValues("X-Iroh-Response").Single());
        }
        await using (var resumed = await Instance.StartAsync(Local, Updated, Cancel))
        {
            var path = Url(resumed, "pkarr/" + address);
            using var reply = await client.GetAsync(path, Cancel);
            Assert.AreEqual(TimeSpan.FromMinutes(5), reply.Headers.CacheControl?.MaxAge);
            CollectionAssert.AreEqual(packet, await reply.Content.ReadAsByteArrayAsync(Cancel));
        }
        using var store = new PacketStore(root.FullName, 0);
        Assert.AreEqual(1, store.Evict(DateTimeOffset.UtcNow.ToUnixTimeSeconds() + 1));
        Assert.IsNull(store.Get(id));
    }

    [TestMethod]
    public async Task HostAndDeviceMeetUsingOnlySignedLookupAndRelayAddress()
    {
        var config = Local with { Metrics = new IPEndPoint(IPAddress.Loopback, 0) };
        await using var server = await Instance.StartAsync(config, Updated, Cancel);
        var keys = RandomNumberGenerator.GetBytes(32);
        Relay[] routes = [new Relay(server.Address.AbsoluteUri, null, "Loopback")];
        await using var host = await IrohEndpoint.BindAsync(keys, 0, routes, true, Cancel);
        await using var device = await IrohEndpoint.BindAsync(RandomNumberGenerator.GetBytes(32), null, routes, false, Cancel);
        await Task.WhenAll(host.OnlineAsync(Cancel), device.OnlineAsync(Cancel));
        var home = host.Address().Relay;
        Assert.IsNotNull(home);
        Assert.AreEqual(server.Address.AbsoluteUri, home);
        var path = Url(server, "pkarr/" + Pkarr.Address(host.Id));
        using var published = await client.PutAsync(path, new ByteArrayContent(Pkarr.Create(keys, home, Pkarr.NowMicros)), Cancel);
        Assert.AreEqual(HttpStatusCode.NoContent, published.StatusCode);
        var lookup = Pkarr.Read(host.Id, await client.GetByteArrayAsync(path, Cancel)).Target;
        Assert.IsEmpty(lookup.Addresses);
        var accepting = host.AcceptAsync(Cancel);
        using var outgoing = await device.ConnectAsync(lookup, IrohEndpoint.Main, Cancel);
        using var incoming = await accepting;
        Assert.IsNotNull(incoming);
        Assert.AreEqual(device.Id, incoming.RemoteId);
        await using var tx = await outgoing.OpenAsync(Cancel);
        await tx.WriteAsync("hello over traverse"u8.ToArray(), Cancel);
        await using var rx = await incoming.AcceptAsync(Cancel);
        var bytes = new byte[19];
        await rx.ReadExactlyAsync(bytes, Cancel);
        CollectionAssert.AreEqual("hello over traverse"u8.ToArray(), bytes);
        using var denied = await client.GetAsync(Url(server, "metrics"), Cancel);
        Assert.AreEqual(HttpStatusCode.NotFound, denied.StatusCode);
        string metrics = await client.GetStringAsync($"http://{server.Metrics}/metrics", Cancel);
        StringAssert.Contains(metrics, "pkarr_puts_total 1");
        StringAssert.Contains(metrics, "pkarr_gets_total 1");
        StringAssert.Contains(metrics, "relayserver_bytes_sent_total ");
        Assert.IsTrue(long.Parse(metrics.Split('\n').Single(line => line.StartsWith("relayserver_bytes_sent_total ")).Split(' ')[1]) > 0);
        Assert.IsTrue(long.Parse(metrics.Split('\n').Single(line => line.StartsWith("traverse_relay_accepts_total ")).Split(' ')[1]) >= 2);
    }

    [TestMethod]
    public async Task IndependentReadWriteBucketsAndTrustedPeerAddresses()
    {
        var options = Local with { TrustForwarded = true, Store = new(new(1, 1), new(1, 1), TimeSpan.FromHours(1)) };
        await using var host = await Instance.StartAsync(options, Updated, Cancel);
        var key = RandomNumberGenerator.GetBytes(32);
        var path = Url(host, Pkarr.Address(IrohEndpoint.PublicId(key)));
        async Task<int> Call(HttpMethod method, string address)
        {
            using var request = new HttpRequestMessage(method, path);
            request.Headers.Add("X-Forwarded-For", address + ", 192.0.2.11");
            if (method == HttpMethod.Put)
                request.Content = new ByteArrayContent(Pkarr.Create(key, "https://test.example/", Pkarr.NowMicros));
            using var reply = await client.SendAsync(request, Cancel);
            return (int)reply.StatusCode;
        }
        Assert.AreEqual(204, await Call(HttpMethod.Put, "192.0.2.1"));
        Assert.AreEqual(429, await Call(HttpMethod.Put, "192.0.2.1"));
        Assert.AreEqual(200, await Call(HttpMethod.Get, "192.0.2.1"));
        Assert.AreEqual(429, await Call(HttpMethod.Get, "192.0.2.1"));
        Assert.AreEqual(200, await Call(HttpMethod.Get, "192.0.2.2"));
        Assert.AreEqual(204, await Call(HttpMethod.Put, "192.0.2.2"));
    }

    [TestMethod]
    public async Task ManualTlsAcceptsTheExpectedServerAndReleasesEveryPort()
    {
        using var key = ECDsa.Create(ECCurve.NamedCurves.nistP256);
        var request = new CertificateRequest("CN=localhost", key, HashAlgorithmName.SHA256);
        var names = new SubjectAlternativeNameBuilder();
        names.AddDnsName("localhost");
        names.AddIpAddress(IPAddress.Loopback);
        request.CertificateExtensions.Add(names.Build());
        using var cert = request.CreateSelfSigned(DateTimeOffset.UtcNow.AddMinutes(-30), DateTimeOffset.UtcNow.AddDays(1));
        string pem = Path.Combine(root.FullName, "certificate.pem"), privatePem = Path.Combine(root.FullName, "key.pem");
        await File.WriteAllTextAsync(pem, cert.ExportCertificatePem(), Cancel);
        await File.WriteAllTextAsync(privatePem, key.ExportPkcs8PrivateKeyPem(), Cancel);
        var local = Local;
        var config = local with
        {
            Hostname = "localhost", Metrics = new IPEndPoint(IPAddress.Loopback, 0),
            Tls = new Tls("manual", new IPEndPoint(IPAddress.Loopback, 0), pem, privatePem, null, null),
            Relay = local.Relay with { Bind = new IPEndPoint(IPAddress.Loopback, 0) }
        };
        var server = await Instance.StartAsync(config, Updated, Cancel);
        var tls = server.Https!;
        var quic = server.Discovery!;
        var http = server.Http;
        await using (server)
        {
            using var secure = new HttpClient(new HttpClientHandler
            {
                UseProxy = false,
                ServerCertificateCustomValidationCallback = (_, peer, _, _) => peer != null &&
                    peer.RawDataMemory.Span.SequenceEqual(cert.RawDataMemory.Span)
            });
            var manifest = JsonNode.Parse(await secure.GetStringAsync($"https://{tls}/relays.json", Cancel))!;
            Assert.AreEqual($"https://localhost:{tls.Port}/", (string?)manifest["relays"]?[0]?["url"]);
            Assert.AreEqual(quic.Port, (int?)manifest["relays"]?[0]?["quic_port"]);
            string metrics = await client.GetStringAsync($"http://{server.Metrics}/metrics", Cancel);
            StringAssert.Contains(metrics, "relayserver_qad_incoming_total{component=\"qad\"} ");
            using var unencrypted = await client.GetAsync($"http://{http}/relay", Cancel);
            Assert.AreEqual(HttpStatusCode.NotFound, unencrypted.StatusCode);
            using var socket = new ClientWebSocket();
            socket.Options.Proxy = null;
            socket.Options.AddSubProtocol("iroh-relay-v2");
            socket.Options.RemoteCertificateValidationCallback = (_, peer, _, _) =>
                peer != null && peer.GetRawCertData().AsSpan().SequenceEqual(cert.RawDataMemory.Span);
            await socket.ConnectAsync(new Uri($"wss://{tls}/relay"), Cancel);
            Assert.AreEqual("iroh-relay-v2", socket.SubProtocol);
            var challenge = new byte[512];
            var received = await socket.ReceiveAsync(challenge, Cancel);
            Assert.AreEqual(WebSocketMessageType.Binary, received.MessageType);
            Assert.IsGreaterThan(0, received.Count);
        }
        using var freed = new TcpListener(tls);
        freed.Start();
        using var plain = new TcpListener(http);
        plain.Start();
        using var udp = new UdpClient(quic);
    }
}
