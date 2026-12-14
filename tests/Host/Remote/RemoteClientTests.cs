using System.Security.Cryptography;
using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Remote;

namespace Tcode.Host.Tests;

[TestClass]
public class RemoteClientTests
{
    [TestMethod]
    public void VersionThreeLinksRoundTripAndRejectAmbiguousGrants()
    {
        var id = Convert.ToHexStringLower(RandomNumberGenerator.GetBytes(32));
        var invite = new Invitation(id, RemoteProtocol.Secret(), "工作 space", null,
            ["official", "https://example.org/relays/"], "https://example.org/", 47420);
        var text = invite.Url();
        var saved = Invitation.Parse(text);
        Assert.AreEqual(text, saved.Url());
        Assert.AreEqual("[::1]:47420", saved.Addresses("::1").Single());
        Assert.Throws<InvalidDataException>(() => Invitation.Parse(text + "&space=second"));
        Assert.Throws<InvalidDataException>(() => Invitation.Parse(text + "&group=" + RemoteProtocol.Secret()));
        Assert.Throws<InvalidDataException>(() => Invitation.Parse(text + "&traverse=off"));
        Assert.Throws<InvalidDataException>(() => Invitation.Parse(text.Replace("47420", "0")));
        Assert.Throws<InvalidDataException>(() => Invitation.Parse(text.Replace("47420", "047420")));
        Assert.Throws<InvalidDataException>(() => Invitation.Parse(text.Replace("v=3", "v=2")));
    }

    [TestMethod]
    public async Task DeviceIdentityAndLegacyHostsSurviveRestart()
    {
        var root = Directory.CreateTempSubdirectory();
        try
        {
            var directory = new RemoteDirectory(root.FullName);
            var (key, claim) = directory.LoadDevice("Travel", "Test");
            var (again, restored) = directory.LoadDevice(null, null);
            CollectionAssert.AreEqual(key, again);
            Assert.IsTrue(JsonNode.DeepEquals(claim, restored));
            if (!OperatingSystem.IsWindows())
                Assert.AreEqual(UnixFileMode.UserRead | UnixFileMode.UserWrite,
                    File.GetUnixFileMode(Path.Combine(root.FullName, "device.json")));
            var id = IrohEndpoint.PublicId(key);
            directory.Save("hosts.json", new JsonArray(new JsonObject
            {
                ["host_id"] = id, ["name"] = "Home", ["traverse"] = "off"
            }));
            await using var client = new RemoteClient(root.FullName);
            Assert.AreEqual("off", (string?)client.List()[0]?["traverse"]?[0]);
            client.Forget(id);
            Assert.IsEmpty(client.List());
            directory.Save("device.json", new JsonObject { ["v"] = 100 });
            Assert.Throws<InvalidDataException>(() => directory.LoadDevice(null, null));
        }
        finally { root.Delete(true); }
    }

    [TestMethod]
    public async Task RelayCachesNeverSubstituteOfficialForCustomSources()
    {
        var root = Directory.CreateTempSubdirectory();
        try
        {
            var directory = new RemoteDirectory(root.FullName);
            var file = new JsonObject
            {
                ["fetchedAtMs"] = 4000L,
                ["manifest"] = new JsonObject
                {
                    ["version"] = 1, ["updatedAt"] = "1970-01-01T00:00:00Z",
                    ["relays"] = new JsonArray(new JsonObject { ["url"] = "https://example.org/" })
                }
            };
            directory.Save("traverse-manifest-official.json", file);
            var bundled = new TraverseManifest(directory, "official");
            Assert.AreEqual("bundled", (string?)bundled.Status()["state"]);
            file["manifest"]!["updatedAt"] = "2099-01-01T00:00:00Z";
            directory.Save("traverse-manifest-official.json", file);
            var newer = new TraverseManifest(directory, "official");
            Assert.AreEqual("cached", (string?)newer.Status()["state"]);
            Assert.AreEqual("https://example.org/", newer.Relays.Single().Url);
            var custom = new TraverseManifest(directory, "https://example.org/");
            Assert.AreEqual("failed", (string?)custom.Status()["state"]);
            Assert.IsEmpty(custom.Relays);
            var off = new Traverse(directory, ["off"]);
            await off.StartupAsync(CancellationToken.None);
            Assert.IsEmpty(off.Status(null));
        }
        finally { root.Delete(true); }
    }

    [TestMethod]
    public void SignedRelayRecordRejectsCorruptionAndWrongSigner()
    {
        var key = RandomNumberGenerator.GetBytes(32);
        var id = IrohEndpoint.PublicId(key);
        Assert.AreEqual(id, Pkarr.Id(Pkarr.Address(id)));
        var record = Pkarr.Create(key, "https://relay.example.org/", Pkarr.NowMicros);
        var (_, target) = Pkarr.Read(id, record);
        Assert.AreEqual("https://relay.example.org/", target.Relay);
        Assert.IsEmpty(target.Addresses);
        var other = IrohEndpoint.PublicId(RandomNumberGenerator.GetBytes(32));
        Assert.Throws<IOException>(() => Pkarr.Read(other, record));
        record[^1] ^= 1;
        Assert.Throws<IOException>(() => Pkarr.Read(id, record));
    }

    [TestMethod]
    public async Task EncryptedLoopbackUsesAuthenticatedIdsAndIndependentStreams()
    {
        using var stop = new CancellationTokenSource(TimeSpan.FromSeconds(15));
        var cancel = stop.Token;
        await using var host = await IrohEndpoint.BindAsync(RandomNumberGenerator.GetBytes(32), 0, [], true, cancel);
        await using var client = await IrohEndpoint.BindAsync(RandomNumberGenerator.GetBytes(32), null, [], false, cancel);
        var accepting = host.AcceptAsync(cancel);
        using var outbound = await client.ConnectAsync(new(host.Id, null, [$"127.0.0.1:{host.Port}"]), IrohEndpoint.Main, cancel);
        using var inbound = await accepting;
        Assert.IsNotNull(inbound);
        Assert.AreEqual(client.Id, inbound.RemoteId);
        Assert.AreEqual(host.Id, outbound.RemoteId);
        Assert.IsTrue(inbound.Path.Direct && inbound.Path.Lan);
        using var first = await outbound.OpenAsync(cancel);
        await first.WriteAsync("alpha"u8.ToArray(), cancel);
        using var second = await outbound.OpenAsync(cancel);
        await second.WriteAsync("beta"u8.ToArray(), cancel);
        using var firstIn = await inbound.AcceptAsync(cancel);
        using var secondIn = await inbound.AcceptAsync(cancel);
        var buffer = new byte[4];
        await secondIn.ReadExactlyAsync(buffer, cancel);
        CollectionAssert.AreEqual("beta"u8.ToArray(), buffer);
        await firstIn.WriteAsync("done"u8.ToArray(), cancel);
        await firstIn.FinishAsync(cancel);
        await first.ReadExactlyAsync(buffer, cancel);
        CollectionAssert.AreEqual("done"u8.ToArray(), buffer);
        Assert.AreEqual(0, await first.ReadAsync(buffer, cancel));
        using var stopped = new CancellationTokenSource(TimeSpan.FromMilliseconds(100));
        await Assert.ThrowsAsync<OperationCanceledException>(() => inbound.AcceptAsync(stopped.Token));
    }
}
