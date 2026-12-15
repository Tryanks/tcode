using System.Text.Json.Nodes;
using Fuju;
using Fuju.Testing;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class MachineConnectionTests
{
    [TestMethod]
    public void DeviceListAndWorkspaceUseTheSameSafeTransportDetails()
    {
        var locale = new Locale("en");
        string Path(string json) => MachineRoute.From(JsonNode.Parse(json)).Label(locale);
        Assert.AreEqual("Offline", Path("null"));
        Assert.AreEqual("LAN", Path("""{"direct":true,"lan":true}"""));
        Assert.AreEqual("Tunnel", Path("""{"direct":true}"""));
        Assert.AreEqual("Relay · trying direct", Path("""{"probing_direct":true}"""));
        Assert.AreEqual("Relay", Path("""{"relay":"invalid"}"""));
        Assert.AreEqual("Relay (fra)", Path("""{"relay":"https://fra.relay.n0.iroh.link.:8443/path?secret=yes"}"""));
        Assert.AreEqual("Relay (node.example)", Path("""{"relay":"https://node.example:334/path"}"""));
        Assert.AreEqual("Reconnecting", MachineConnection.Describe(locale, false, null, null));
        Assert.AreEqual("Offline · Protocol mismatch · Update the app",
            MachineConnection.Describe(locale, false, null, MachineConnection.Failure("ProtocolMismatch")));
        Assert.AreEqual("Offline · Machine unreachable",
            MachineConnection.Describe(locale, false, null, MachineConnection.Failure("network diagnostic")));
    }

    [TestMethod]
    public Task ConnectNamesTheRequestedHostBeforeTheMachinePickerOpens() => PairedHosts.Run((_, ids) =>
    {
        DevicePreferences.LastHost = ids[1];
        var machines = new Machines(["Tcode", "--connect", ids[0]]);
        var limit = TimeSpan.FromSeconds(30);
        using var app = UITest.Mount(() => machines, new Size(1200, 800));
        try
        {
            app.RunUntil(() => app.FindAll<Workspace>().Any(w => w.GroupThreads("Studio").Any()), limit);
            Assert.AreEqual(ids[0], machines.Selected);
            Assert.IsFalse(machines.Choosing);
            var selected = app.FindAll<Workspace>().Single(w => w.GroupThreads("Studio").Any());
            Assert.AreEqual("Studio", selected.HostLabel!());
            Assert.IsFalse(app.FindAll<TextNode>().Any(n => n.Content == ids[0]));
        }
        finally { app.Await(machines.ConfirmQuit(), limit); }
    });

    [TestMethod]
    public Task AReplacementInvitationRestoresTheRevokedWorkspaceEvenWhenParked() => PairedHosts.Run((hosts, ids) =>
    {
        var limit = TimeSpan.FromSeconds(30);
        var view = new Workspace(ids[0], () => { });
        using var app = UITest.Mount(() => view, new Size(1200, 800));
        JsonObject Hosting(JsonObject action) => app.Await(hosts[0].InvokeAsync(HostPeer.Local, "query", "hosting",
            new JsonObject { ["action"] = action }), limit);
        try
        {
            view.RequestThread("review", null);
            app.RunUntil(() => view.Online && view.GroupThreads("Studio").Any(), limit);
            var device = Hosting(Wire.Tag("state"))["content"]!["devices"]![0]!;
            Hosting(Wire.Tag("revoke_device", (string)device["id"]!));
            app.RunUntil(() => view.NeedsPairing, limit);
            Assert.AreEqual("Offline · Access rejected", view.MachineStatus);
            view.UpdateVisibility(AppState.Background);
            Assert.AreEqual(ids[0], app.Await(PairedHosts.Pair(hosts[0]), limit));
            view.PairedAgain();
            Assert.IsFalse(view.Online);
            view.UpdateVisibility(AppState.Active);
            app.RunUntil(() => view.Online && !view.NeedsPairing && view.GroupThreads("Studio").Any(), limit);
            Assert.AreEqual("LAN · Connected", view.MachineStatus);
            Assert.AreEqual("unit", (string?)app.Await(view.SendCommand("rename_session",
                new() { ["session_id"] = "review", ["title"] = "Paired again" }), limit)?["type"], view.Error);
            app.RunUntil(() => view.GroupThreads("Paired again").Any(), limit);
        }
        finally
        {
            app.Await(view.ShutDownForQuit(), limit);
        }
    });
}
