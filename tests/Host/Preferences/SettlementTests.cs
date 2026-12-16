using System.Text.Json.Nodes;

namespace Tcode.Host.Tests;

[TestClass]
public sealed class SettlementTests
{
    [TestMethod]
    public async Task PatchesPreserveTheV38PolicyAcrossRestartsAndRejectUnknownPolicyNames()
    {
        using var profile = new TemporaryProfile();
        await using (var first = await ApplicationHost.OpenAsync(profile.Root))
        {
            Task Change(string policy) => first.InvokeAsync(HostPeer.Local, "command", "patch_settings",
                new JsonObject { ["patch"] = Wire.Tag("settlement_automation", policy) });
            Assert.AreEqual("explicit_signals", (string?)first.Settings["settlement_automation"]);
            await Change("off");
            Assert.AreEqual("off", (string?)first.Settings["settlement_automation"]);
            await Change("suggest");
            await Assert.ThrowsAsync<ProtocolException>(() => Change("other"));
        }
        await using var next = await ApplicationHost.OpenAsync(profile.Root);
        Assert.AreEqual("suggest", (string?)next.Settings["settlement_automation"]);
    }
}
