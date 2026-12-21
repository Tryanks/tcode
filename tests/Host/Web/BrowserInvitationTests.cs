using System.Net;
using System.Net.WebSockets;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using Tcode.Host.Web;

namespace Tcode.Host.Tests;

public sealed partial class BrowserServerTests
{
    private sealed class TestClock : TimeProvider
    {
        internal DateTimeOffset Now { get; set; } = DateTimeOffset.UtcNow;
        public override DateTimeOffset GetUtcNow() => Now;
    }

    [TestMethod]
    public async Task GuestCodeIsSingleUseAndDoesNotGrantAccessToOldHosts()
    {
        using var profile = new TemporaryProfile();
        var time = new TestClock();
        var accounts = new BrowserAccounts(profile.Root, "Desk", time);
        var password = Guid.NewGuid().ToString();
        await accounts.SetPasswordAsync(password, true, default);
        Task<BrowserAccounts.Grant?> Login(string secret) => accounts.LoginAsync(false, secret, "Guest", "Web", null, default);
        var code = accounts.Invite(null);
        var both = await Task.WhenAll(Enumerable.Range(0, 2).Select(_ => Task.Run(() => Login(code))));
        var grant = both.OfType<BrowserAccounts.Grant>().Single();
        Assert.IsTrue(grant.Device.ViewOnly);
        Assert.IsNull(accounts.PendingUntil);
        var raw = File.ReadAllText(Path.Combine(profile.Root, "remote.json"));
        Assert.IsFalse(raw.Contains(code, StringComparison.Ordinal));
        Assert.IsFalse(raw.Contains(grant.Secret, StringComparison.Ordinal));
        Assert.AreEqual(0, JsonNode.Parse(raw)!["devices"]!.AsArray().Count);
        var reopened = new BrowserAccounts(profile.Root, "Desk", time);
        Assert.AreEqual(grant.Device, reopened.Authenticate(grant.Secret));
        var owner = await Login(password);
        Assert.IsFalse(owner!.Device.ViewOnly);
        Assert.IsNull(owner.Device.SpaceId);
        Assert.IsTrue(accounts.Revoke(grant.Device.Id));
        Assert.IsNull(accounts.Authenticate(grant.Secret));
        Assert.AreEqual(owner.Device, accounts.Authenticate(owner.Secret));
    }

    [TestMethod]
    public async Task ExpiredReplacedCancelledAndRotatedInvitationsDoNotSignIn()
    {
        using var profile = new TemporaryProfile();
        var time = new TestClock();
        var accounts = new BrowserAccounts(profile.Root, "Desk", time);
        await accounts.SetPasswordAsync(Guid.NewGuid().ToString(), true, default);
        Task<BrowserAccounts.Grant?> Login(string code) => accounts.LoginAsync(false, code, "Guest", "Web", null, default);
        var expired = accounts.Invite(null);
        time.Now = time.Now.AddMinutes(10);
        Assert.IsNull(accounts.PendingUntil);
        Assert.IsNull(await Login(expired));
        var first = accounts.Invite(null);
        var replacement = accounts.Invite("team");
        Assert.IsNull(await Login(first));
        accounts.CancelInvitation();
        Assert.IsNull(await Login(replacement));
        var old = accounts.Invite("team");
        await accounts.SetPasswordAsync(Guid.NewGuid().ToString(), false, default);
        Assert.IsNull(await Login(old));
        Assert.AreEqual(0, accounts.List().Count);
    }

    [TestMethod]
    [DataRow(false)]
    [DataRow(true)]
    public async Task HttpsGuestsUseTheSameWorkspaceAndPolicyAsNativeClients(bool scoped)
    {
        using var profile = new TemporaryProfile();
        using var timeout = new CancellationTokenSource(TimeSpan.FromSeconds(40));
        var cancel = timeout.Token;
        var web = new BrowserOptions(new IPEndPoint(IPAddress.Loopback, 0), AddSite(profile));
        var options = new HostOptions(Browser: web, WebEnabled: true, RemoteEnabled: scoped, Port: 0,
            Traverse: new JsonArray(), Advertise: false);
        await using var host = await ApplicationHost.OpenAsync(profile.Root, options: options,
            browserPassword: Guid.NewGuid().ToString(), cancel: cancel);
        async Task<JsonObject> Query(string name, JsonObject args) =>
            (await host.InvokeAsync(HostPeer.Local, "query", name, args, cancel))["content"]!.AsObject();
        Task<JsonObject> Space(string action, JsonObject args) =>
            Query("hosting", new() { ["action"] = Wire.Tag("spaces", Wire.Tag(action, args)) });
        var outside = Path.Combine(profile.Root, "private.txt");
        File.WriteAllText(outside, "not a workspace");
        string? space = null;
        if (scoped)
        {
            var created = await Space("create", new() { ["name"] = "Design" });
            space = (string)created["spaces"]![0]!["id"]!;
        }
        await Assert.ThrowsAsync<ProtocolException>(() => Query("browser_invitation", new() { ["access"] = "space", ["space_id"] = "missing" }));
        await Assert.ThrowsAsync<ProtocolException>(() => host.InvokeAsync(new("web:test", "visitor"),
            "query", "browser_invitation", new() { ["access"] = "view" }, cancel));
        Task<JsonObject> Invite() => Query("browser_invitation", new() { ["access"] = scoped ? "space" : "view", ["space_id"] = space });
        var code = (await Invite()).Required("code");
        var status = await Query("browser_access", new());
        Assert.IsNotNull(status["invite_expires_unix"]);
        Assert.IsFalse(status.ToJsonString().Contains(code, StringComparison.Ordinal));
        var uri = new Uri(status.Required("address"));
        var fingerprint = status.Required("fingerprint");
        using var handler = new HttpClientHandler
        {
            ServerCertificateCustomValidationCallback = (_, cert, _, _) => cert?.GetCertHashString(HashAlgorithmName.SHA256) == fingerprint,
            UseProxy = false
        };
        using var http = new HttpClient(handler) { BaseAddress = uri };
        http.DefaultRequestHeaders.Add("Origin", uri.GetLeftPart(UriPartial.Authority));
        using var login = await http.PostAsync("/auth/login", Data(new() { ["password"] = code, ["cookie"] = true }), cancel);
        login.EnsureSuccessStatusCode();
        var details = JsonNode.Parse(await login.Content.ReadAsStringAsync(cancel))!.AsObject();
        var id = details.Required("device_id");
        Assert.AreEqual(space, (string?)details["space_id"]);
        Assert.AreEqual(!scoped, (bool?)details["view_only"]);
        Assert.IsNull(details["token"]);
        var target = new JsonObject { ["type"] = "file", ["path"] = outside };
        using var original = await http.GetAsync("/original?target=" + Uri.EscapeDataString(target.ToJsonString()), cancel);
        Assert.AreEqual("out_of_scope", (string?)JsonNode.Parse(await original.Content.ReadAsStringAsync(cancel))!["error"]);
        using var socket = new ClientWebSocket();
        socket.Options.Cookies = handler.CookieContainer;
        socket.Options.RemoteCertificateValidationCallback = (_, cert, _, _) => cert?.GetCertHashString(HashAlgorithmName.SHA256) == fingerprint;
        socket.Options.SetRequestHeader("Origin", uri.GetLeftPart(UriPartial.Authority));
        await socket.ConnectAsync(new UriBuilder(uri) { Scheme = "wss", Path = "/ws" }.Uri, cancel);
        async Task<JsonObject> Exchange(JsonObject input)
        {
            await socket.SendAsync(Encoding.UTF8.GetBytes(input.ToJsonString()).AsMemory(), WebSocketMessageType.Text, true, cancel);
            var buffer = new byte[16384];
            int used = 0;
            WebSocketReceiveResult response;
            do
            {
                response = await socket.ReceiveAsync(new ArraySegment<byte>(buffer, used, buffer.Length - used), cancel);
                used += response.Count;
            } while (!response.EndOfMessage);
            return JsonNode.Parse(buffer.AsSpan(0, used))!.AsObject();
        }
        var hello = await Exchange(new() { ["type"] = "hello", ["protocol_version"] = Wire.Version, ["device_id"] = id });
        Assert.AreEqual("hello_ok", (string?)hello["type"]);
        var denied = await Exchange(new() { ["id"] = 1, ["payload"] = Wire.Tag("command", Wire.Tag("reset_settings")) });
        Assert.AreEqual(scoped ? "out_of_scope" : "view_only", (string?)denied["content"]?["result"]?["Err"]?["code"]);
        var devices = await Query("browser_access", new());
        Assert.IsNull(devices["invite_expires_unix"]);
        Assert.AreEqual(true, (bool?)devices["devices"]?[0]?["online"]);
        Assert.AreEqual(space, (string?)devices["devices"]?[0]?["space_id"]);
        if (scoped) await Space("rename", new() { ["id"] = space, ["name"] = "Renamed" });
        else await host.InvokeAsync(HostPeer.Local, "command", "configure_browser", new() { ["action"] = "revoke", ["id"] = id }, cancel);
        try
        {
            var close = await socket.ReceiveAsync(new byte[32].AsMemory(), cancel);
            Assert.AreEqual(WebSocketMessageType.Close, close.MessageType);
        }
        catch (WebSocketException ex) when (ex.WebSocketErrorCode == WebSocketError.ConnectionClosedPrematurely) { }
        if (scoped)
        {
            Assert.AreEqual(id, (string?)JsonNode.Parse(await http.GetStringAsync("/auth/state", cancel))!["device_id"]);
            await Invite();
            await Space("delete", new() { ["id"] = space });
        }
        Assert.IsNull(JsonNode.Parse(await http.GetStringAsync("/auth/state", cancel))!["device_id"]);
        var final = await Query("browser_access", new());
        Assert.AreEqual(0, final["devices"]!.AsArray().Count);
        Assert.IsNull(final["invite_expires_unix"]);
    }
}
