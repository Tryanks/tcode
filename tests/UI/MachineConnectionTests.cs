using System.Net;
using System.Net.Sockets;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Testing;
using Tcode.Host;

namespace Tcode.Tests;

[TestClass, DoNotParallelize]
public sealed class MachineConnectionTests
{
    [TestMethod]
    public async Task TheLastSiblingReturnsOnlyAfterTheSharedChildReleasesTheProfile()
    {
        var directory = Directory.CreateTempSubdirectory("tcode-shared-window-");
        var previous = Environment.GetEnvironmentVariable("TCODE_DATA_DIR");
        try
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", directory.FullName);
            await using var owner = new Connection();
            await using var sibling = new Connection();
            await owner.StartAsync(null, _ => { }, _ => { });
            await sibling.StartAsync(null, _ => { }, _ => { });
            await owner.DisposeAsync();
            var result = await sibling.RequestAsync("query", "ping", null);
            Assert.AreEqual("pong", (string?)result?["type"]);
            await sibling.DisposeAsync();
            await using var reopened = await ApplicationHost.OpenAsync(directory.FullName);
        }
        finally
        {
            Environment.SetEnvironmentVariable("TCODE_DATA_DIR", previous);
            directory.Delete(true);
        }
    }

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
    public Task PairingPassesTheEndpointOnceAndOnlyToTheMatchingWorkspace() => PairedHosts.RunAsync(async (hosts, ids) =>
    {
        using var deadline = new CancellationTokenSource(TimeSpan.FromSeconds(30));
        using var invitation = CancellationTokenSource.CreateLinkedTokenSource(deadline.Token);
        await using var pending = new Connection.Pairing();
        async Task<string> Fresh(int index) => (string)(await hosts[index].InvokeAsync(HostPeer.Local, "query", "hosting",
            new() { ["action"] = Wire.Tag("new_invitation") }, deadline.Token))["content"]!["invite"]!;
        var one = await pending.PairAsync(await Fresh(0), "127.0.0.1", invitation.Token);
        Assert.AreEqual(ids[0], one);
        await invitation.CancelAsync();
        Assert.IsNull(pending.Take(one));
        var two = await pending.PairAsync(await Fresh(1), "127.0.0.1", deadline.Token);
        Assert.IsNull(pending.Take(one));
        await using var client = pending.Take(two);
        Assert.IsNotNull(client);
        Assert.IsNull(pending.Take(two));
        await pending.DisposeAsync();
        await using var session = await client.ConnectAsync(two, deadline.Token);
        Assert.AreEqual(ids[1], session.HostId);
    });

    [TestMethod]
    public Task AReplacementInvitationCancelsThePendingLookupBeforeOpeningTheSelectedMachine() => PairedHosts.Run((hosts, ids) =>
    {
        using var lookup = new TcpListener(IPAddress.Loopback, 0);
        lookup.Start();
        var limit = TimeSpan.FromSeconds(30);
        using var deadline = new CancellationTokenSource(limit);
        var request = lookup.AcceptTcpClientAsync(deadline.Token).AsTask();
        string Fresh(int index) => (string)hosts[index].InvokeAsync(HostPeer.Local, "query", "hosting",
            new() { ["action"] = Wire.Tag("new_invitation") }, deadline.Token).GetAwaiter().GetResult()["content"]!["invite"]!;
        string original = Fresh(0);
        string delayed = original.Replace("traverse=off", "traverse=" + Uri.EscapeDataString($"http://{lookup.LocalEndpoint}/slow"));
        string selected = Fresh(1);
        var machines = new Machines(["Tcode", "--pair", delayed, "--address", "127.0.0.1"]);
        using var app = UITest.Mount(() => machines, new Size(1200, 800));
        try
        {
            using var waiting = app.Await(request, limit);
            using var reader = new StreamReader(waiting.GetStream());
            StringAssert.StartsWith(app.Await(reader.ReadLineAsync(), limit)!, "GET /slow/relays.json ");
            while (app.Await(reader.ReadLineAsync(), limit) is { Length: > 0 }) { }
            PairLinks.Receive(selected);
            app.RunUntil(() => machines.Invitation == selected, limit);
            Assert.IsNull(app.Await(reader.ReadLineAsync(), limit));
            app.Click(app.FindByLabel("Connect"));
            app.RunUntil(() => app.FindAllContainingText("Machine's IP address").Count != 0, limit);
            var address = (TextEditorNode)app.FindByRole(SemanticRole.TextInput, "Machine's IP address");
            app.Fill(address, "127.0.0.1");
            app.Click(app.FindByLabel("Connect"));
            app.RunUntil(() => machines.Selected == ids[1] && app.FindAll<Workspace>().Any(w => w.Online), limit);
            Assert.IsFalse(machines.Choosing);
            Assert.AreEqual("", machines.Failure);
            var state = app.Await(hosts[0].InvokeAsync(HostPeer.Local, "query", "hosting",
                new() { ["action"] = Wire.Tag("state") }, deadline.Token), limit);
            Assert.AreEqual(original, (string?)state["content"]?["invite"]);
            var roster = app.Await(Connection.ListHostsAsync(), limit);
            Assert.AreEqual(2, roster.Count);
            Assert.IsFalse(roster.ToJsonString().Contains("/slow", StringComparison.Ordinal));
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
