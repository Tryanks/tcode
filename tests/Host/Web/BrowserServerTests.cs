using System.Net;
using System.Net.WebSockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using Tcode.Host.Web;

namespace Tcode.Host.Tests;

[TestClass]
public sealed partial class BrowserServerTests
{
    [TestMethod]
    public void BrowserTransfersUseBothEndsOfTheHttpsConnection()
    {
        Assert.AreEqual("local", BrowserServer.BrowserPath(IPAddress.Loopback, "localhost"));
        Assert.AreEqual("local", BrowserServer.BrowserPath(IPAddress.IPv6Loopback, "[::1]"));
        Assert.AreEqual("lan", BrowserServer.BrowserPath(IPAddress.Parse("::ffff:192.168.1.9"), "192.168.1.8"));
        Assert.AreEqual("lan", BrowserServer.BrowserPath(IPAddress.Parse("fd10::2"), "[fd10::3]"));
        Assert.AreEqual("direct", BrowserServer.BrowserPath(IPAddress.Parse("203.0.113.5"), "192.168.1.8"));
        Assert.AreEqual("direct", BrowserServer.BrowserPath(IPAddress.Loopback, "tcode.example.org"));
        Assert.IsNull(BrowserServer.BrowserPath(null, "localhost"));
    }

    private static string AddSite(TemporaryProfile profile)
    {
        var root = Directory.CreateDirectory(Path.Combine(profile.Root, "wwwroot")).FullName;
        File.WriteAllText(Path.Combine(root, "index.html"), "<!DOCTYPE html><title>Tcode</title>");
        return root;
    }

    private static StringContent Data(JsonObject fields) => new(fields.ToJsonString(), Encoding.UTF8, "application/json");

    [TestMethod]
    public async Task ALocalSecondWindowCanRequestWebAccessWithoutChangingTheNextLaunch()
    {
        using var profile = new TemporaryProfile();
        var config = new HostOptions(BrowserOptions.Local with { Bundle = AddSite(profile) }, Advertise: false);
        await using (var host = await ApplicationHost.OpenAsync(profile.Root, options: config))
        {
            Task<JsonObject> Start(HostPeer peer, string? address) => host.InvokeAsync(peer, "command",
                "configure_browser", new() { ["action"] = "start_once", ["listen"] = address });
            await Assert.ThrowsAsync<ProtocolException>(() => Start(new("web", "visitor"), "127.0.0.1:0"));
            var started = await Start(HostPeer.Local, "127.0.0.1:0");
            var uri = new Uri(started["content"]!.AsObject().Required("address"));
            Assert.AreEqual("https", uri.Scheme);
            Assert.IsTrue(uri.Port > 0);
            await Assert.ThrowsAsync<ProtocolException>(() => Start(HostPeer.Local, "[::1]:0"));
            var stillRunning = await Start(HostPeer.Local, null);
            Assert.AreEqual(uri.AbsoluteUri, (string?)stillRunning["content"]?["address"]);
            Assert.IsNull(host.Extras["browser_access_enabled"]);
        }
        await using var next = await ApplicationHost.OpenAsync(profile.Root, options: config);
        var state = await next.InvokeAsync(HostPeer.Local, "query", "browser_access", new());
        Assert.AreEqual(false, (bool?)state["content"]?["enabled"]);
    }

    [TestMethod]
    public async Task RemoteAccessNeedsBothAnOperatorCertificateAndAnEstablishedPassword()
    {
        using var profile = new TemporaryProfile();
        var options = new BrowserOptions(new IPEndPoint(IPAddress.Any, 0), AddSite(profile));
        var accounts = new BrowserAccounts(profile.Root, "Test");
        await using var host = new HostRuntime(profile.Root);
        await using var server = new BrowserServer(host, accounts, options);
        var missing = await Assert.ThrowsAsync<InvalidOperationException>(() => server.StartAsync(default));
        StringAssert.Contains(missing.Message, "password");
        await accounts.SetPasswordAsync(Guid.NewGuid().ToString(), true, default);
        var identity = await Assert.ThrowsAsync<InvalidOperationException>(() => server.StartAsync(default));
        StringAssert.Contains(identity.Message, "browser-cert");
        Assert.IsNull(server.Address);
    }

    [TestMethod]
    public void LocalHttpsIdentityCanBeReopenedByTheNextHost()
    {
        using var profile = new TemporaryProfile();
        using var first = BrowserOptions.Local.LoadCertificate(profile.Root);
        using var next = BrowserOptions.Local.LoadCertificate(profile.Root);
        Assert.AreEqual(first.GetCertHashString(HashAlgorithmName.SHA256), next.GetCertHashString(HashAlgorithmName.SHA256));
        Assert.IsTrue(next.HasPrivateKey);
        Assert.IsTrue(next.MatchesHostname("127.0.0.1"));
    }

    [TestMethod]
    public async Task HttpsSignInIssuesAnHttpOnlyCookieAndRevocationTerminatesTheLiveView()
    {
        using var profile = new TemporaryProfile();
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(35));
        var cancel = stop.Token;
        var options = new BrowserOptions(new IPEndPoint(IPAddress.Loopback, 0), AddSite(profile));
        await using var host = await ApplicationHost.OpenAsync(profile.Root,
            options: new HostOptions(Browser: options, WebEnabled: true, Advertise: false));
        async Task<JsonObject> State() => (await host.InvokeAsync(HostPeer.Local, "query", "browser_access", new(), cancel))["content"]!.AsObject();
        var status = await State();
        var uri = new Uri(status.Required("address"));
        Assert.AreEqual("https", uri.Scheme);
        Assert.AreEqual("", uri.Query);
        var fingerprint = status.Required("fingerprint");
        using var handler = new HttpClientHandler
        {
            ServerCertificateCustomValidationCallback = (_, cert, _, _) => cert?.GetCertHashString(HashAlgorithmName.SHA256) == fingerprint,
            UseProxy = false
        };
        using var http = new HttpClient(handler) { BaseAddress = uri };
        using var site = await http.GetAsync("/", cancel);
        Assert.AreEqual(HttpStatusCode.OK, site.StatusCode);
        Assert.IsTrue(site.Headers.Contains("Content-Security-Policy"));
        Assert.AreEqual(HttpStatusCode.Forbidden, (await http.GetAsync("/?t=link", cancel)).StatusCode);
        var password = Guid.NewGuid().ToString();
        JsonObject Setup() => new() { ["device_name"] = "First", ["password"] = password, ["cookie"] = true };
        Assert.AreEqual(HttpStatusCode.Forbidden, (await http.PostAsync("/auth/setup", Data(Setup()), cancel)).StatusCode);
        http.DefaultRequestHeaders.Add("Origin", uri.GetLeftPart(UriPartial.Authority));
        var setup = await http.PostAsync("/auth/setup", Data(Setup()), cancel);
        Assert.AreEqual(HttpStatusCode.OK, setup.StatusCode);
        var details = JsonNode.Parse(await setup.Content.ReadAsStringAsync(cancel))!.AsObject();
        Assert.IsTrue((bool?)details["configured"]);
        Assert.IsNull(details["token"]);
        var id = details.Required("device_id");
        var cookie = handler.CookieContainer.GetCookies(uri).Cast<Cookie>().Single();
        Assert.IsTrue(cookie.Secure && cookie.HttpOnly);
        StringAssert.Contains(setup.Headers.GetValues("Set-Cookie").Single(), "samesite=strict");
        string stored = File.ReadAllText(Path.Combine(profile.Root, "remote.json"));
        Assert.IsFalse(stored.Contains(password, StringComparison.Ordinal));
        Assert.IsFalse(stored.Contains(cookie.Value, StringComparison.Ordinal));
        Assert.AreEqual(HttpStatusCode.Conflict, (await http.PostAsync("/auth/setup", Data(Setup()), cancel)).StatusCode);

        using var web = new ClientWebSocket();
        web.Options.Cookies = handler.CookieContainer;
        web.Options.RemoteCertificateValidationCallback = (_, cert, _, _) => cert?.GetCertHashString(HashAlgorithmName.SHA256) == fingerprint;
        web.Options.SetRequestHeader("Origin", uri.GetLeftPart(UriPartial.Authority));
        await web.ConnectAsync(new UriBuilder(uri) { Scheme = "wss", Path = "/ws" }.Uri, cancel);
        async Task<JsonObject> Exchange(string line)
        {
            await web.SendAsync(Encoding.UTF8.GetBytes(line).AsMemory(), WebSocketMessageType.Text, true, cancel);
            var buffer = new byte[4096];
            int used = 0;
            while (true)
            {
                var frame = await web.ReceiveAsync(buffer.AsMemory(used), cancel);
                used += frame.Count;
                if (frame.EndOfMessage) return JsonNode.Parse(buffer.AsSpan(0, used))!.AsObject();
            }
        }
        var hello = await Exchange(new JsonObject { ["type"] = "hello", ["protocol_version"] = Wire.Version, ["device_id"] = id }.ToJsonString());
        Assert.AreEqual("hello_ok", (string?)hello["type"]);
        Assert.AreEqual("local", (string?)hello["path"]);
        var pong = await Exchange("""{"id":1,"payload":{"type":"query","content":{"type":"ping"}}}""");
        Assert.AreEqual("pong", (string?)pong["content"]?["result"]?["Ok"]?["type"]);
        var denied = await Exchange("""{"id":2,"payload":{"type":"command","content":{"type":"configure_browser","content":{"action":"disable"}}}}""");
        Assert.AreEqual("out_of_scope", (string?)denied["content"]?["result"]?["Err"]?["code"]);
        Assert.IsTrue((bool?)(await State())["devices"]?[0]?["online"]);
        await host.InvokeAsync(HostPeer.Local, "command", "configure_browser", new() { ["action"] = "revoke", ["id"] = id }, cancel);
        try
        {
            var close = await web.ReceiveAsync(new byte[32].AsMemory(), cancel);
            Assert.AreEqual(WebSocketMessageType.Close, close.MessageType);
        }
        catch (WebSocketException ex) when (ex.WebSocketErrorCode == WebSocketError.ConnectionClosedPrematurely) { }
        var revoked = JsonNode.Parse(await http.GetStringAsync("/auth/state", cancel))!;
        Assert.IsNull(revoked["device_id"]);
        Assert.AreEqual(0, (await State())["devices"]!.AsArray().Count);
        Assert.AreEqual(HttpStatusCode.OK, (await http.PostAsync("/auth/login", Data(Setup()), cancel)).StatusCode);
        Assert.AreEqual(HttpStatusCode.NoContent, (await http.PostAsync("/auth/logout", Data(new()), cancel)).StatusCode);
        Assert.AreEqual(0, (await State())["devices"]!.AsArray().Count);
    }
}
