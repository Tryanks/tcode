using System.Text.Json.Nodes;
using Microsoft.VisualStudio.TestTools.UnitTesting;
using Tcode.Remote;

namespace Tcode.Host.Tests;

[TestClass]
public class RemoteRegistryTests
{
    private static readonly string[] Off = ["off"];
    private readonly DirectoryInfo root = Directory.CreateTempSubdirectory();
    private static NetworkPath PathInfo => new(true, true, null, false, "127.0.0.1:3210", 1);
    private RemoteDirectory DirectoryFor(string sub = "A") => new(Path.Combine(root.FullName, sub));
    private RemoteRegistry Identity(string name = "A") => RemoteRegistry.Load(DirectoryFor(name), name, true, true)!;
    private static JsonObject State(RemoteRegistry identity)
        => identity.Snapshot(3210, null, Off, new JsonArray(), _ => null);
    private static Invitation Invite(RemoteRegistry identity)
    {
        identity.Mint();
        return Invitation.Parse(State(identity).Required("invite"));
    }

    private static JsonObject Request(Invitation invite) => new()
    {
        ["type"] = "pair", ["device"] = new JsonObject { ["name"] = "Phone", ["platform"] = "Test" },
        ["secret"] = invite.Secret, ["space"] = invite.Space
    };

    [TestCleanup]
    public void Cleanup() => root.Delete(true);

    [TestMethod]
    public void MigrationReadsV2AndPreservesKnownKeysButRejectsMissingV3Grant()
    {
        var directory = DirectoryFor();
        var id = RemoteDirectory.NewKey();
        var key = RemoteDirectory.NewKey();
        var v2 = new JsonObject
        {
            ["v"] = 2, ["secret_key"] = key, ["host_name"] = "Desk",
            ["devices"] = new JsonArray(new JsonObject { ["id"] = id, ["name"] = "Travel", ["created_unix"] = 100 })
        };
        directory.Save("traverse.json", v2);
        var identity = Identity();
        Assert.AreEqual(IrohEndpoint.PublicId(Convert.FromHexString(key)), identity.Id);
        Assert.IsTrue(identity.Admit(id, "test")?.Full);
        Assert.AreEqual(6, (int?)directory.Read("traverse.json")?["v"]);
        v2["v"] = 3;
        directory.Save("traverse.json", v2);
        Assert.Throws<InvalidDataException>(() => Identity());
        Assert.AreEqual(3, (int?)directory.Read("traverse.json")?["v"]);
    }

    [TestMethod]
    public void OneUseAndSharedLinksHaveIndependentBudgetsAndLifecycle()
    {
        var host = Identity();
        var a = RemoteDirectory.NewKey();
        var b = RemoteDirectory.NewKey();
        var request = Request(Invite(host));
        Assert.AreEqual("paired", (string?)host.Pair(a, request)["type"]);
        Assert.AreEqual("invalid", (string?)host.Pair(b, request)["reason"]);
        var id = host.EditSpace(Wire.Tag("create", new JsonObject { ["name"] = "Research" }))!;
        var link = Invitation.Parse((string)State(host)["spaces"]![0]!["link"]!);
        Assert.AreEqual("already_member", (string?)host.Pair(a, Request(link))["reason"]);
        var wrong = Request(link with { Secret = RemoteProtocol.Secret() });
        for (int i = 0; i < 5; i++) Assert.AreEqual("invalid", (string?)host.Pair(b, wrong)["reason"]);
        Assert.AreEqual("space_unavailable", (string?)host.Pair(b, Request(link))["reason"]);
        Assert.IsTrue((bool?)State(host)["spaces"]![0]!["link_dead"]);
        host.EditSpace(Wire.Tag("regenerate_link", new JsonObject { ["id"] = id }));
        var renewed = Invitation.Parse((string)State(host)["spaces"]![0]!["link"]!);
        Assert.AreNotEqual(renewed.Secret, link.Secret);
        Assert.AreEqual("paired", (string?)host.Pair(b, Request(renewed))["type"]);
        Assert.AreEqual(id, host.Admit(b, "peer")?.SpaceId);
        Assert.AreEqual("paired", (string?)host.Pair(RemoteDirectory.NewKey(), Request(renewed))["type"]);
        host.Enable(false);
        Assert.AreEqual("disabled", (string?)host.Pair(RemoteDirectory.NewKey(), Request(renewed))["reason"]);
        Assert.IsNotNull(host.Admit(a, "peer"));
        host.EditSpace(Wire.Tag("remove_member", new JsonObject { ["device_id"] = b, ["regenerate_link"] = true }));
        Assert.IsNull(host.Admit(b, "peer"));
        host.Save();
        var restored = Identity();
        Assert.AreEqual(2, restored.Devices.Count);
        Assert.IsFalse(restored.Pairing);
        Assert.IsFalse(restored.HasInvite);
    }

    [TestMethod]
    public void ANewGroupCarriesTheLocalClientAndFullDevicesButNeverProjectGuests()
    {
        var desk = Identity();
        var laptop = Identity("B");
        Assert.IsNull(DirectoryFor().Read("device.json"));
        var phone = RemoteDirectory.NewKey();
        var guest = RemoteDirectory.NewKey();
        Assert.AreEqual("paired", (string?)desk.Pair(phone, Request(Invite(desk)))["type"]);
        _ = desk.EditSpace(Wire.Tag("create", new JsonObject { ["name"] = "Readers" }));
        var link = Invitation.Parse((string)State(desk)["spaces"]![0]!["link"]!);
        Assert.AreEqual("paired", (string?)desk.Pair(guest, Request(link))["type"]);
        desk.EditGroup(Wire.Tag("create", new JsonObject { ["name"] = "Notes" }), Off, null);
        var before = desk.Copy();
        var invite = Invite(desk);
        var joining = laptop.JoinRequest(invite, Off, null);
        laptop.Joined(invite, desk.ReceiveGroup(laptop.Id, joining, PathInfo), PathInfo);
        desk.UpdateRoster(before);
        desk.Save();
        laptop.Save();
        string Client(string folder) => IrohEndpoint.PublicId(DirectoryFor(folder).LoadDevice(null, null).Key);
        var a = Client("A");
        var b = Client("B");
        Assert.IsFalse(desk.HasDevice(a));
        Assert.IsFalse(laptop.HasDevice(b));
        Assert.AreEqual(laptop.Id, (string?)DirectoryFor().Hosts().Single()?["host_id"]);
        Assert.IsTrue(Identity().Admit(b, "desk")?.Full);
        var restored = Identity("B");
        Assert.IsTrue(restored.Admit(a, "laptop")?.Full);
        Assert.IsTrue(restored.Admit(phone, "phone")?.Full);
        Assert.IsNull(restored.Admit(guest, "guest"));
        Assert.IsFalse(restored.GroupLine().ToJsonString().Contains("secret_key", StringComparison.Ordinal));
        Assert.AreEqual(a, Client("A"));
    }

    [TestMethod]
    public void GroupSyncMergesLabelsAndMembershipAndPersistsDeclinesUntilAdmitted()
    {
        var a = Identity();
        var b = Identity("B");
        a.EditGroup(Wire.Tag("create", new JsonObject { ["name"] = "Team" }), Off, null);
        var invite = Invite(a);
        var line = b.JoinRequest(invite, Off, null);
        var joined = a.ReceiveGroup(b.Id, line, PathInfo);
        b.Joined(invite, joined, PathInfo);
        Assert.AreEqual(a.GroupId, b.GroupId);
        Assert.AreEqual(2, b.Members().Length);
        b.Enable(false);
        b.EditGroup(Wire.Tag("set_label", new JsonObject { ["machine"] = a.Id, ["label"] = "Studio" }), Off, null);
        var device = RemoteDirectory.NewKey();
        Assert.AreEqual("paired", (string?)a.Pair(device, Request(Invite(a)))["type"]);
        var merged = a.ReceiveGroup(b.Id, b.GroupLine(), PathInfo);
        b.Absorb(a.Id, merged["state"]!.AsObject(), PathInfo);
        Assert.IsNull(b.Admit(device, "guest"));
        Assert.AreEqual("Studio", (string?)a.Machine(a.Id)!["label"]!["text"]);
        b.Enable(true);
        b.Save();
        b = Identity("B");
        b.Absorb(a.Id, a.GroupLine()["state"]!.AsObject(), PathInfo);
        Assert.IsNull(b.Admit(device, "guest"));
        b.EditGroup(Wire.Tag("admit", device), Off, null);
        Assert.IsTrue(b.Admit(device, "guest")?.Full);
        b.EditGroup(Wire.Tag("set_accept_projects", true), Off, null);
        Assert.IsTrue(b.AcceptProjects);
        b.EditGroup(Wire.Tag("set_device_access", "view"), Off, null);
        Assert.IsTrue(b.Admit(device, "guest")?.ViewOnly);
        Assert.IsFalse(b.AcceptThreads);
        Assert.IsFalse(b.AcceptProjects);
        b.EditGroup(Wire.Tag("set_device_access", "none"), Off, null);
        Assert.IsNull(b.Admit(device, "guest"));
        a.Absorb(b.Id, b.GroupLine()["state"]!.AsObject(), PathInfo);
        a.EditGroup(Wire.Tag("remove_machine", b.Id), Off, null);
        var notice = a.ReceiveGroup(b.Id, b.GroupLine(), PathInfo);
        b.Absorb(a.Id, notice["state"]!.AsObject(), PathInfo);
        Assert.IsNull(b.Group);
        Assert.IsNull(a.Machine(b.Id));
        Assert.IsTrue(b.Admit(device, "guest")?.Full);
    }

    [TestMethod]
    public async Task LiveGrantRevisionRejectsOldConnectionsAndEnforcesReviewedModelSelection()
    {
        var identity = Identity();
        var id = identity.EditSpace(Wire.Tag("create", new JsonObject { ["name"] = "Shared" }))!;
        var device = RemoteDirectory.NewKey();
        var invite = Invitation.Parse((string)State(identity)["spaces"]![0]!["link"]!);
        identity.Pair(device, Request(invite));
        var old = identity.Admit(device, "iroh:old")!;
        await using var host = new HostRuntime(root.FullName);
        var access = new RemoteAccess(host, () => identity);
        host.Authorizing += access.Authorize;
        host.Query("ping", _ => Wire.Unit());
        host.Query("hosting", _ => Wire.Unit());
        host.Command("send_turn", _ => Wire.Unit());
        host.Command("set_active_option", _ => Wire.Unit());
        var session = new SessionState("one")
        {
            Meta = new JsonObject
            {
                ["provider"] = "codex", ["model"] = "alpha", ["project_id"] = "project", ["cwd"] = root.FullName,
                ["option_selections"] = new JsonArray(new JsonObject { ["id"] = "permissions", ["value"] = "full_access" })
            }
        };
        host.Sessions.Add(session.Id, session);
        host.Projects.Add("project", new JsonObject { ["root"] = root.FullName });
        identity.EditSpace(Wire.Tag("set_projects", new JsonObject { ["id"] = id, ["project_ids"] = new JsonArray("project") }));
        await Assert.ThrowsAsync<ProtocolException>(() => host.InvokeAsync(old, "query", "ping", new JsonObject()));
        var peer = identity.Admit(device, "iroh:active")!;
        var args = new JsonObject { ["session_id"] = "one" };
        await Assert.ThrowsAsync<ProtocolException>(() => host.InvokeAsync(peer, "command", "send_turn", args));
        var policy = SpacePolicy.New();
        policy["approval"] = "reviewed_only";
        policy["agents"] = Wire.Tag("only", new JsonArray(new JsonObject
        {
            ["profile_id"] = "codex", ["models"] = Wire.Tag("only", new JsonArray("alpha"))
        }));
        identity.EditSpace(Wire.Tag("set_policy", new JsonObject { ["id"] = id, ["policy"] = policy }));
        peer = identity.Admit(device, "iroh:renewed")!;
        Assert.IsFalse(access.AllowsTurn(session, id));
        SpacePolicy.Fit(host, policy, session);
        Assert.IsTrue(access.AllowsTurn(session, id));
        await host.InvokeAsync(peer, "command", "send_turn", args);
        await Assert.ThrowsAsync<ProtocolException>(() => host.InvokeAsync(peer, "query", "hosting", new JsonObject()));
        await Assert.ThrowsAsync<ProtocolException>(() => host.InvokeAsync(peer, "command", "set_active_option",
            new JsonObject { ["session_id"] = session.Id, ["id"] = "permissions", ["value"] = "ask" }));
        session.Meta["model"] = "other";
        Assert.IsFalse(access.AllowsTurn(session, id));
        identity.Revoke(device);
        await Assert.ThrowsAsync<ProtocolException>(() => host.InvokeAsync(peer, "query", "ping", new JsonObject()));
    }
}
