using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Host.Forges;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class ForgeAccountTests
{
    [TestMethod]
    public async Task SavingAndRevokingAHostTokenPreservesOtherAccountsAndV38Verification()
    {
        await using var repo = new TemporaryCheckout();
        const string host = "bitbucket.org";
        var verified = new JsonObject { ["type"] = "accepted", ["account"] = new JsonObject { ["login"] = "example" } };
        await repo.Host.UpdateSecretsAsync(data =>
        {
            data["provider"] = new JsonObject { ["unrelated"] = "keep" };
            ForgeAccounts.Store(data, host, "bitbucket", "test", "example@example.invalid", verified);
        });
        var saved = await repo.Host.ReadSecretsAsync();
        var result = JsonNode.Parse((string)saved["@source-control-verified"]!["@bitbucket:bitbucket.org"]!)!.AsObject();
        Assert.AreEqual("24eaf1a203c3343fc66ac4c1358306b4ca77dd96d2bd0530baaa32a7db8a48b3", (string?)result["fingerprint"]);
        Assert.AreEqual("example", (string?)result["login"]);
        Assert.AreEqual("example@example.invalid", (string?)saved["@bitbucket-email"]![host]);
        Assert.IsNull(repo.Host.Settings["source_control"]?["token"]);
        await repo.Host.UpdateSecretsAsync(data => ForgeAccounts.Store(data, host, "bitbucket", "alternate", null, null));
        var changed = await repo.Host.ReadSecretsAsync();
        Assert.IsNull(changed["@source-control-verified"]);
        Assert.IsNull(changed["@bitbucket-email"]);
        await repo.Host.UpdateSecretsAsync(data => ForgeAccounts.Store(data, host, "bitbucket", null, null, null));
        var revoked = await repo.Host.ReadSecretsAsync();
        Assert.IsNull(revoked["@bitbucket"]);
        Assert.AreEqual("keep", (string?)revoked["provider"]?["unrelated"]);
    }

    [TestMethod]
    public async Task DisabledAndUnrecognizedHostsCannotUseAnAccount()
    {
        await using var repo = new TemporaryCheckout();
        repo.Host.Settings["source_control"] = new JsonObject
        {
            ["hosts"] = new JsonObject { ["github.com"] = new JsonObject { ["kind"] = "github", ["enabled"] = false } }
        };
        using var transport = new ForgeHttp();
        var accounts = new ForgeAccounts(repo.Host, transport);
        var disabled = await Assert.ThrowsAsync<ForgeFailure>(() => accounts.ConnectAsync("github.com", CancellationToken.None));
        Assert.AreEqual("pull_request_host_disabled", disabled.ReadError().Code);
        var invalid = await Assert.ThrowsAsync<ProtocolException>(() => repo.Command("set_host_token",
            new() { ["host"] = "unknown.example.test", ["token"] = "test" }));
        Assert.AreEqual("unknown_host_kind", invalid.Code);
        Assert.IsEmpty(await repo.Host.ReadSecretsAsync());
    }

    [TestMethod]
    public async Task RequestsRejectInvalidPathsAndAnonymousWritesBeforeSending()
    {
        using var transport = new ForgeHttp();
        var connection = new ForgeConnection(transport, "gitlab.com", "gitlab", null);
        var anonymous = await Assert.ThrowsAsync<ForgeFailure>(() =>
            connection.SendAsync(HttpMethod.Post, "/projects", CancellationToken.None));
        Assert.AreEqual("no_credential", anonymous.Reason);
        await Assert.ThrowsAsync<ForgeFailure>(() => connection.SendAsync(HttpMethod.Get, "/../../../other", CancellationToken.None));
        var error = new ForgeResponse(429, [], new() { ["Retry-After"] = "90" });
        var limited = Assert.Throws<ForgeFailure>(() => error.Check(false));
        Assert.IsTrue(limited.RetryAt >= Wire.Now / 1000 + 89);
        var server = new ForgeResponse(503, [], []);
        Assert.IsTrue(Assert.Throws<ForgeFailure>(() => server.Check(true)).Uncertain);
        Assert.IsFalse(Assert.Throws<ForgeFailure>(() => server.Check(false)).Uncertain);
    }
}
