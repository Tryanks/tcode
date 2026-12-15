using System.Net;
using System.Net.Sockets;
using System.Security.Claims;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;
using Microsoft.DevTunnels.Ssh;
using Microsoft.DevTunnels.Ssh.Algorithms;
using Microsoft.DevTunnels.Ssh.Events;
using Microsoft.DevTunnels.Ssh.Messages;
using Tcode.Remote;

namespace Tcode.Host.Tests;

[TestClass]
public partial class NativeHostingTests
{
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory();
    private readonly CancellationTokenSource deadline = new(TimeSpan.FromSeconds(20));
    private CancellationToken Cancel => deadline.Token;
    private string Folder(string name) => Path.Combine(root.FullName, name);

    [TestCleanup]
    public void Cleanup()
    {
        deadline.Dispose();
        root.Delete(true);
    }

    private async Task<HostRuntime> StartAsync(string name, bool enabled = true, ushort port = 0)
    {
        var host = new HostRuntime(Folder(name));
        host.Settings = new JsonObject
        {
            ["remote_hosting_enabled"] = enabled, ["remote_host_name"] = name,
            ["traverse"] = new JsonObject { ["mode"] = "off" }
        };
        host.Register(new HistoryModule());
        host.Register(new RemoteModule(port: port, advertise: false));
        host.Query("ping", _ => Wire.Tag("pong"));
        await host.StartAsync();
        return host;
    }

    private async Task<JsonObject> Hosting(HostRuntime host, JsonObject action)
    {
        var result = await host.InvokeAsync(HostPeer.Local, "query", "hosting", new JsonObject { ["action"] = action }, Cancel);
        return result["content"]!.AsObject();
    }

    private async Task<string> Invite(HostRuntime host)
        => (await Hosting(host, Wire.Tag("new_invitation"))).Required("invite");

    private async Task<JsonObject> Call(RemoteConnection connection, int id, string query, JsonObject? args = null)
    {
        var line = new JsonObject { ["id"] = id, ["payload"] = Wire.Tag("query", Wire.Tag(query, args)) };
        await connection.Output.WriteAsync(Encoding.UTF8.GetBytes(line.ToJsonString() + "\n"), Cancel);
        await connection.Output.FlushAsync(Cancel);
        using var reader = new StreamReader(connection.Input, leaveOpen: true);
        var reply = JsonNode.Parse((await reader.ReadLineAsync(Cancel))!)!;
        Assert.AreEqual(id, (int?)reply["content"]?["id"]);
        return reply["content"]!["result"]!.AsObject();
    }

    [TestMethod]
    public async Task BrowserOnlyHostReportsWhyPairingIsOffWithoutCreatingAnIdentity()
    {
        await using var host = new HostRuntime(Folder("web"));
        host.Settings = new JsonObject { ["remote_hosting_enabled"] = true };
        host.Register(new RemoteModule(port: 0, enabled: false, advertise: false));
        await host.StartAsync();
        var state = await host.InvokeAsync(HostPeer.Local, "subscribe", "hosting", new JsonObject(), Cancel);
        Assert.AreEqual("hosting_replaced", (string?)state["type"]);
        Assert.AreEqual("browser_only", (string?)state["content"]?["unavailable"]);
        Assert.AreEqual(false, (bool?)state["content"]?["enabled"]);
        Assert.IsNull(state["content"]?["invite"]);
        Assert.IsFalse(File.Exists(Path.Join(host.DataDirectory, "traverse.json")));
    }

    [TestMethod]
    public async Task OccupiedPortReportsThePortAndRecoveryRetainsIdentityAndPairingPolicy()
    {
        using var busy = new UdpClient(new IPEndPoint(IPAddress.Any, 0));
        var port = (ushort)((IPEndPoint)busy.Client.LocalEndPoint!).Port;
        await using var host = new HostRuntime(Folder("occupied"));
        host.Settings = new JsonObject
        {
            ["remote_hosting_enabled"] = true, ["remote_host_name"] = "Terrace",
            ["traverse"] = new JsonObject { ["mode"] = "off" }
        };
        host.Register(new RemoteModule(port: port, advertise: false));
        await host.StartAsync();
        var failed = (await host.InvokeAsync(HostPeer.Local, "subscribe", "hosting", new(), Cancel))["content"]!;
        Assert.AreEqual("start_failed", (string?)failed["unavailable"]);
        Assert.AreEqual((int)port, (int?)failed["failed_port"]);
        var error = await Assert.ThrowsAsync<ProtocolException>(() => Invite(host));
        StringAssert.Contains(error.Message, $"UDP port {port}");
        busy.Close();
        async Task Set(string key, JsonNode value) => await host.OnHostAsync(() =>
        {
            host.Settings[key] = value;
            host.NotifySettingsChanged();
        });
        await Set("remote_hosting_enabled", false);
        await Set("remote_hosting_enabled", true);
        var before = Invitation.Parse(await Invite(host));
        Assert.AreEqual(port, before.Port);
        Assert.AreEqual((string?)failed["host_id"], before.HostId);
        await Hosting(host, Wire.Tag("set_enabled", false));
        await Set("remote_host_name", "Garden");
        var after = await Hosting(host, Wire.Tag("state"));
        Assert.AreEqual(before.HostId, (string?)after["host_id"]);
        Assert.AreEqual("Garden", (string?)after["host_name"]);
        Assert.AreEqual(false, (bool?)after["enabled"]);
        Assert.IsNull(after["invite"]);
        await Hosting(host, Wire.Tag("set_enabled", true));
        Assert.AreEqual(port, Invitation.Parse(await Invite(host)).Port);
    }

    [TestMethod]
    public async Task DamagedRosterCannotConsumeAnInvitationOrDiscardAnotherMachine()
    {
        await using var host = await StartAsync("laptop");
        string invite = await Invite(host);
        string folder = Directory.CreateDirectory(Folder("mobile")).FullName;
        string roster = Path.Combine(folder, "hosts.json");
        await using var client = new RemoteClient(folder);
        foreach (string invalid in new[] { "{", "null", "{}", """[{"host_id":"unknown"}]""" })
        {
            File.WriteAllText(roster, invalid);
            StringAssert.Contains(Assert.Throws<InvalidDataException>(() => client.List()).Message, "hosts.json");
            await Assert.ThrowsAsync<InvalidDataException>(() => client.PairAsync(invite, "127.0.0.1", Cancel));
            Assert.Throws<InvalidDataException>(() => client.Forget(Invitation.Parse(invite).HostId));
            Assert.AreEqual(invalid, File.ReadAllText(roster));
            Assert.IsFalse(File.Exists(Path.Combine(folder, "device.json")));
            Assert.AreEqual(invite, (string?)(await Hosting(host, Wire.Tag("state")))["invite"]);
        }
        File.WriteAllText(roster, "[]");
        await client.PairAsync(invite, "127.0.0.1", Cancel);
        Assert.AreEqual(1, client.List().Count);
    }

    [TestMethod]
    public async Task NoEndpointOrIdentityUntilHostingEnabled()
    {
        await using var host = await StartAsync("disabled", false);
        await Assert.ThrowsAsync<ProtocolException>(() => Invite(host));
        Assert.IsFalse(File.Exists(Path.Combine(host.DataDirectory, "traverse.json")));
        await host.OnHostAsync(() =>
        {
            host.Settings["remote_hosting_enabled"] = true;
            host.NotifySettingsChanged();
        });
        var invite = Invitation.Parse(await Invite(host));
        Assert.AreNotEqual(0, (int)invite.Port);
        Assert.IsTrue(File.Exists(Path.Combine(host.DataDirectory, "traverse.json")));
        var disabled = new TaskCompletionSource<JsonObject>(TaskCreationOptions.RunContinuationsAsynchronously);
        var subscription = await host.OnHostAsync(() => host.Subscribe(new HostCall(HostPeer.Local, "hosting", new(), Cancel),
            message =>
            {
                if ((string?)message["content"]?["unavailable"] == "disabled") disabled.TrySetResult(message);
            }));
        await host.OnHostAsync(() =>
        {
            host.Settings["remote_hosting_enabled"] = false;
            host.NotifySettingsChanged();
        });
        var update = await disabled.Task.WaitAsync(Cancel);
        await host.OnHostAsync(subscription.Dispose);
        Assert.AreEqual("hosting_replaced", (string?)update["type"]);
        Assert.AreEqual(false, (bool?)update["content"]?["enabled"]);
        Assert.IsNull(update["content"]?["invite"]);
        Assert.IsEmpty(update["content"]!["devices"]!.AsArray());
        await Assert.ThrowsAsync<ProtocolException>(() => Invite(host));
    }

    [TestMethod]
    public async Task FirstSessionUsesTheNetworkMappingEstablishedByPairing()
    {
        await using var host = await StartAsync("studio");
        var invitation = Invitation.Parse(await Invite(host));
        using var gateway = new UdpClient(new IPEndPoint(IPAddress.Loopback, 0));
        using var stop = CancellationTokenSource.CreateLinkedTokenSource(Cancel);
        var port = checked((ushort)((IPEndPoint)gateway.Client.LocalEndPoint!).Port);
        var server = new IPEndPoint(IPAddress.Loopback, invitation.Port);
        var moved = new TaskCompletionSource<IPEndPoint>(TaskCreationOptions.RunContinuationsAsynchronously);
        async Task Forward()
        {
            IPEndPoint? phone = null;
            while (!stop.IsCancellationRequested)
            {
                var packet = await gateway.ReceiveAsync(stop.Token);
                var from = packet.RemoteEndPoint;
                if (!server.Equals(from) && !(phone ??= from).Equals(from))
                {
                    moved.TrySetResult(from);
                    return;
                }
                var target = server.Equals(from) ? phone! : server;
                await gateway.SendAsync(packet.Buffer, target, stop.Token);
            }
        }
        var forwarding = Forward();
        try
        {
            await using var client = new RemoteClient(Folder("phone"));
            var paired = await client.PairAsync((invitation with { Port = port }).Url(), "127.0.0.1", Cancel);
            var dial = client.ConnectAsync(paired.Required("host_id"), Cancel);
            var first = await Task.WhenAny(dial, moved.Task, forwarding);
            if (first == forwarding) await forwarding;
            Assert.IsFalse(moved.Task.IsCompleted, "A fresh socket discarded the working UDP mapping after pairing.");
            await using var connection = await dial;
            Assert.AreEqual("pong", (string?)(await Call(connection, 1, "ping"))["Ok"]?["type"]);
        }
        finally
        {
            await stop.CancelAsync();
            try { await forwarding; }
            catch (OperationCanceledException) when (stop.IsCancellationRequested) { }
        }
    }

    [TestMethod]
    public async Task ParkAndRecreateTheTransportKeepsThePairedHostAndItsDirectRoute()
    {
        await using var host = await StartAsync("desk");
        var profile = Folder("phone");
        string id;
        await using (var first = new RemoteClient(profile, "Phone"))
            id = (await first.PairAsync(await Invite(host), "127.0.0.1", Cancel)).Required("host_id");
        for (int cycle = 1; cycle <= 10; cycle++)
        {
            await using var device = new RemoteClient(profile);
            var known = device.List().Single();
            Assert.AreEqual(id, (string?)known?["host_id"]);
            await using var connection = await device.ConnectAsync(id, Cancel);
            Assert.AreEqual("pong", (string?)(await Call(connection, cycle, "ping"))["Ok"]?["type"]);
            Assert.IsTrue((bool?)connection.Path["lan"]);
        }
    }

    [TestMethod]
    public async Task PairCompressedProtocolOriginalAndTunnelThenRevoke()
    {
        await using var host = await StartAsync("desk");
        await using var client = new RemoteClient(Folder("phone"), "Phone");
        var link = await Invite(host);
        var saved = await client.PairAsync(link, "127.0.0.1", Cancel);
        var id = saved.Required("host_id");
        var expired = await Assert.ThrowsAsync<IOException>(() => client.PairAsync(link, "127.0.0.1", Cancel));
        Assert.AreEqual("invalid or expired invitation", expired.Message);
        await using var connection = await client.ConnectAsync(id, Cancel);
        Assert.AreEqual("pong", (string?)(await Call(connection, 1, "ping"))["Ok"]?["type"]);
        var state = await Call(connection, 2, "hosting", new JsonObject { ["action"] = Wire.Tag("state") });
        var device = state["Ok"]!["content"]!["devices"]![0]!.AsObject();
        Assert.AreEqual("Phone", device.Required("name"));
        Assert.IsTrue((bool?)device["path"]!["lan"]);
        var bytes = RandomNumberGenerator.GetBytes(350000);
        var file = Folder("original.bin");
        await File.WriteAllBytesAsync(file, bytes, Cancel);
        await using (var original = await connection.OpenOriginalAsync(new JsonObject { ["type"] = "file", ["path"] = file }, Cancel))
        {
            Assert.AreEqual(bytes.LongLength, original.Length);
            using var output = new MemoryStream();
            await original.Input.CopyToAsync(output, Cancel);
            CollectionAssert.AreEqual(bytes, output.ToArray());
        }
        using (var socket = new TcpListener(IPAddress.Loopback, 0))
        {
            socket.Start();
            var port = (ushort)((IPEndPoint)socket.LocalEndpoint).Port;
            await using var tunnel = await connection.OpenTunnelAsync("127.0.0.1", port, Cancel);
            using var local = await socket.AcceptTcpClientAsync(Cancel);
            await tunnel.WriteAsync("hi"u8.ToArray(), Cancel);
            var data = new byte[2];
            await local.GetStream().ReadExactlyAsync(data, Cancel);
            CollectionAssert.AreEqual("hi"u8.ToArray(), data);
            await local.GetStream().WriteAsync("ok"u8.ToArray(), Cancel);
            await tunnel.ReadExactlyAsync(data, Cancel);
            CollectionAssert.AreEqual("ok"u8.ToArray(), data);
        }
        await Hosting(host, Wire.Tag("revoke_device", device.Required("id")));
        var rejected = await Assert.ThrowsAsync<IOException>(() => client.ConnectAsync(id, Cancel));
        Assert.AreEqual("AuthenticationRejected", rejected.Message);
    }

    [TestMethod]
    public async Task RestrictedSpaceRejectsAdministrationOriginalAndTunnelStreams()
    {
        await using var host = await StartAsync("desk");
        await using var client = new RemoteClient(Folder("tablet"), "Tablet");
        var state = await Hosting(host, Wire.Tag("spaces", Wire.Tag("create", new JsonObject { ["name"] = "Reader" })));
        var saved = await client.PairAsync((string)state["spaces"]![0]!["link"]!, "127.0.0.1", Cancel);
        await using var connection = await client.ConnectAsync(saved.Required("host_id"), Cancel);
        Assert.AreEqual("pong", (string?)(await Call(connection, 1, "ping"))["Ok"]?["type"]);
        var denied = await Call(connection, 2, "hosting", new JsonObject { ["action"] = Wire.Tag("state") });
        Assert.AreEqual("out_of_scope", (string?)denied["Err"]?["code"]);
        await Assert.ThrowsAsync<IOException>(() => connection.OpenSshAsync(Cancel));
        await Assert.ThrowsAsync<IOException>(() => connection.OpenTunnelAsync("127.0.0.1", 65534, Cancel));
        var file = Folder("unshared");
        await File.WriteAllTextAsync(file, "private", Cancel);
        await Assert.ThrowsAsync<IOException>(() => connection.OpenOriginalAsync(
            new JsonObject { ["type"] = "file", ["path"] = file }, Cancel));
        Assert.AreEqual("pong", (string?)(await Call(connection, 3, "ping"))["Ok"]?["type"]);
    }

    [TestMethod]
    public async Task ViewOnlyDevicesCannotReadSideStreamsAndNoneRejectsReconnect()
    {
        await using var host = await StartAsync("viewer");
        await using var client = new RemoteClient(Folder("guest"));
        await Hosting(host, Wire.Tag("group", Wire.Tag("create", new JsonObject { ["name"] = "View" })));
        var saved = await client.PairAsync(await Invite(host), "127.0.0.1", Cancel);
        var id = saved.Required("host_id");
        await Hosting(host, Wire.Tag("group", Wire.Tag("set_device_access", "view")));
        await using var connection = await client.ConnectAsync(id, Cancel);
        var file = Folder("visible");
        await File.WriteAllTextAsync(file, "visible", Cancel);
        await Assert.ThrowsAsync<IOException>(() => connection.OpenOriginalAsync(
            new JsonObject { ["type"] = "file", ["path"] = file }, Cancel));
        await Assert.ThrowsAsync<IOException>(() => connection.OpenSshAsync(Cancel));
        Assert.AreEqual("pong", (string?)(await Call(connection, 1, "ping"))["Ok"]?["type"]);
        await Hosting(host, Wire.Tag("group", Wire.Tag("set_device_access", "none")));
        var closed = await Assert.ThrowsAsync<IOException>(() => client.ConnectAsync(id, Cancel));
        Assert.AreEqual("AccessClosed", closed.Message);
    }

    [TestMethod]
    public async Task AReturningMachinePicksUpOfflineEditsAndPreservesLaterDirectPairing()
    {
        deadline.CancelAfter(TimeSpan.FromSeconds(60));
        Task<JsonObject> Change(HostRuntime server, string operation, JsonNode value) =>
            Hosting(server, Wire.Tag("group", Wire.Tag(operation, value)));
        async Task Until(HostRuntime server, Func<JsonObject, bool> visible)
        {
            while (!visible(await Hosting(server, Wire.Tag("state")))) await Task.Delay(40, Cancel);
        }
        await using var desktop = await StartAsync("desktop");
        await using var phone = new RemoteClient(Folder("phone"), "Study phone");
        var group = await Change(desktop, "create", new JsonObject { ["name"] = "Office" });
        string first = group.Required("host_id");
        string second, device;
        ushort port;
        await using (var studio = await StartAsync("studio"))
        {
            var link = await Invite(studio);
            port = Invitation.Parse(link).Port;
            second = (await phone.PairAsync(link, "127.0.0.1", Cancel)).Required("host_id");
            var joined = await Change(studio, "join", new JsonObject
            {
                ["link"] = await Invite(desktop), ["address"] = "127.0.0.1"
            });
            device = joined["devices"]!.AsArray().OfType<JsonObject>().Single(d => (string?)d["name"] == "Study phone").Required("id");
            await using var connected = await phone.ConnectAsync(second, Cancel);
            Assert.AreEqual(2, phone.List().Count);
        }
        JsonNode? Label(JsonObject state) => state["group"]!["machines"]!.AsArray().Single(x => (string?)x!["id"] == second)!["label"];
        bool Admitted(JsonObject state) => state["devices"]!.AsArray().Any(x => (string?)x!["id"] == device);
        await Change(desktop, "set_label", new JsonObject { ["machine"] = second, ["label"] = "Recording room" });
        await Hosting(desktop, Wire.Tag("revoke_device", device));
        await using var returned = await StartAsync("studio", port: port);
        await Until(returned, state => (string?)Label(state) == "Recording room" && !Admitted(state));
        var refused = await Assert.ThrowsAsync<IOException>(() => phone.ConnectAsync(second, Cancel));
        Assert.AreEqual("AuthenticationRejected", refused.Message);
        await phone.PairAsync(await Invite(returned), "127.0.0.1", Cancel);
        await Change(returned, "set_label", new JsonObject { ["machine"] = second, ["label"] = "" });
        await Until(desktop, state => Label(state) == null && Admitted(state));
        await using (var other = await phone.ConnectAsync(first, Cancel))
            Assert.AreEqual("pong", (string?)(await Call(other, 1, "ping"))["Ok"]?["type"]);
        await Change(desktop, "remove_machine", second);
        await Until(returned, state => state["group"] == null);
        await using var direct = await phone.ConnectAsync(second, Cancel);
        Assert.AreEqual("pong", (string?)(await Call(direct, 2, "ping"))["Ok"]?["type"]);
        Assert.IsNull(phone.List().Single(h => (string?)h!["host_id"] == second)!["group_id"]);
    }

    [TestMethod]
    public async Task TwoHostsJoinOverIrohAndDissolveMembership()
    {
        await using var first = await StartAsync("first");
        await using var second = await StartAsync("second");
        await Hosting(first, Wire.Tag("group", Wire.Tag("create", new JsonObject { ["name"] = "Office" })));
        var invite = await Invite(first);
        var joined = await Hosting(second, Wire.Tag("group", Wire.Tag("join", new JsonObject
        {
            ["link"] = invite, ["address"] = "127.0.0.1"
        })));
        Assert.AreEqual("Office", (string?)joined["group"]?["name"]);
        Assert.AreEqual(2, joined["group"]!["machines"]!.AsArray().Count);
        var caller = new SessionState("lead");
        await first.OnHostAsync(() => first.Sessions.Add(caller.Id, caller));
        var group = await first.Remote!.InvokeControlAsync(caller, "list_machines", new(), Cancel);
        var remote = group["machines"]!.AsArray().OfType<JsonObject>().Single(m => (bool?)m["this_machine"] == false);
        Assert.AreEqual("second", remote.Required("name"));
        Assert.IsTrue((bool)remote["reachable"]!);
        Assert.IsTrue((bool)remote["same_version"]!);
        var machine = remote.Required("id");
        await Hosting(second, Wire.Tag("group", Wire.Tag("set_accept_threads", false)));
        var blocked = await Assert.ThrowsAsync<ProtocolException>(() => first.Remote.InvokeControlAsync(caller,
            "list_projects", new JsonObject { ["machine"] = machine }, Cancel));
        Assert.AreEqual("machine_refuses", blocked.Code);
        await first.OnHostAsync(() => caller.Extras["turn_space"] = "restricted");
        var scope = await Assert.ThrowsAsync<ProtocolException>(() => first.Remote.InvokeControlAsync(caller,
            "list_machines", new(), Cancel));
        Assert.AreEqual("refused", scope.Code);
        await first.OnHostAsync(() =>
        {
            caller.Extras.Remove("turn_space");
            caller.Meta["remote_children"] = new JsonArray(new JsonObject
            {
                ["machine"] = machine, ["thread_id"] = "child", ["state"] = "reported", ["subagent"] = true
            });
        });
        var operation = new JsonObject
        {
            ["session_id"] = "lead", ["machine"] = machine, ["thread_id"] = "child", ["op"] = "settle"
        };
        var refused = await Assert.ThrowsAsync<ProtocolException>(() =>
            first.InvokeAsync(HostPeer.Local, "command", "control_remote_child", operation, Cancel));
        Assert.AreEqual("machine_refuses", refused.Code);
        Assert.IsNull(caller.Meta["remote_children"]![0]!["pending"]);
        var left = await Hosting(second, Wire.Tag("group", Wire.Tag("leave")));
        Assert.IsNull(left["group"]);
        var state = await Hosting(first, Wire.Tag("state"));
        Assert.AreEqual(1, state["group"]!["machines"]!.AsArray().Count);
        Assert.AreEqual("machine_left", (string?)caller.Meta["remote_children"]![0]!["state"]);
    }

    private async Task WithEditorAsync(Func<EditorClient, Task> test)
    {
        await using var host = await StartAsync("editor");
        await using var client = new RemoteClient(Folder("peer"));
        var saved = await client.PairAsync(await Invite(host), "127.0.0.1", Cancel);
        await using var connection = await client.ConnectAsync(saved.Required("host_id"), Cancel);
        await using var stream = await connection.OpenSshAsync(Cancel);
        using var expected = await EditorHostKey.LoadAsync(host.DataDirectory, Cancel);
        var config = new SshSessionConfiguration();
        config.PublicKeyAlgorithms.Clear();
        config.PublicKeyAlgorithms.Add(new EditorHostKey.Ed25519());
        config.Messages[95] = typeof(ExtendedData);
        using var session = new EditorClient(config);
        session.Authenticating += (_, e) =>
        {
            if (e.AuthenticationType == SshAuthenticationType.ServerPublicKey &&
                expected.GetPublicKeyBytes().Equals(e.PublicKey!.GetPublicKeyBytes()))
                e.AuthenticationTask = Task.FromResult<ClaimsPrincipal?>(new ClaimsPrincipal(new ClaimsIdentity("iroh")));
        };
        await session.ConnectAsync(stream, Cancel);
        Assert.IsTrue(await session.AuthenticateAsync(new SshClientCredentials("tcode", new IKeyPair[0]), Cancel));
        await test(session);
    }

    [TestMethod]
    public Task InnerEditorSessionVerifiesPersistentEd25519HostKey() => WithEditorAsync(async session =>
    {
        using var channel = await session.OpenChannelAsync(Cancel);
        await using var shell = new SshStream(channel);
        var command = OperatingSystem.IsWindows() ? "echo hello" : "printf hello";
        Assert.IsTrue(await channel.RequestAsync(new CommandRequestMessage(command) { WantReply = true }, Cancel));
        var bytes = new byte[5];
        await shell.ReadExactlyAsync(bytes, Cancel);
        CollectionAssert.AreEqual("hello"u8.ToArray(), bytes);
    });
}
