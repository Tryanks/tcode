using System.Diagnostics;
using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Host;

internal sealed partial class RemoteRegistry
{
    private const int FailureLimit = 5;
    private const string FileName = "traverse.json";
    private sealed record Ticket(string Secret, long Created, int Failures = 0)
    {
        internal int Seconds => Math.Max(0, 300 - (int)Stopwatch.GetElapsedTime(Created).TotalSeconds);
    }
    private Ticket? invitation;
    private readonly bool allowPairing;
    private readonly RemoteDirectory directory;
    private readonly JsonObject file;
    private sealed record LocalClient(string Id, JsonObject Claim);
    private LocalClient? local;
    internal string Id { get; }
    internal string Name => file.Required("host_name");
    internal byte[] Key => RemoteDirectory.Key(file);
    internal JsonArray Devices => file["devices"]!.AsArray();
    internal JsonArray Spaces => file["spaces"]!.AsArray();
    internal bool Pairing => allowPairing && (bool?)file["pairing_enabled"] == true;
    internal bool HasInvite => invitation is { Seconds: > 0 };

    private RemoteRegistry(RemoteDirectory directory, JsonObject file, bool allowPairing, LocalClient? local)
    {
        this.directory = directory;
        this.file = file;
        this.allowPairing = allowPairing;
        this.local = local;
        Id = IrohEndpoint.PublicId(Key);
    }

    internal static RemoteRegistry? Load(RemoteDirectory directory, string name, bool allowPairing, bool create)
    {
        if (!ValidText(name)) throw new InvalidDataException("Invalid machine name.");
        var file = directory.Read(FileName)?.AsObject();
        if (file == null && !create) return null;
        bool save = file == null;
        file ??= new JsonObject { ["v"] = 6, ["host_name"] = name, ["secret_key"] = RemoteDirectory.NewKey() };
        int version = (int?)file["v"] ?? -1;
        if (version is < 2 or > 6) throw new InvalidDataException($"Unsupported traverse.json version {version}.");
        file["devices"] ??= new JsonArray();
        file["spaces"] ??= new JsonArray();
        file["pairing_enabled"] ??= true;
        file["accept_threads"] ??= true;
        file["accept_projects"] ??= false;
        file["device_access"] ??= "operate";
        file["policy_revision"] ??= 0UL;
        if ((string?)file["device_access"] is not ("operate" or "view" or "none"))
            throw new InvalidDataException("Invalid machine access level.");
        if (version == 2)
        {
            foreach (var node in file["devices"]!.AsArray()) node!.AsObject()["access"] = Wire.Tag("full");
            file["spaces"] = new JsonArray();
            save = true;
        }
        foreach (var node in file["devices"]!.AsArray())
        {
            var device = node!.AsObject();
            if (device["access"] is not JsonObject access || (string?)access["type"] is not ("full" or "spaces")
                || (string?)access["type"] == "spaces" && access["content"] is not JsonArray)
                throw new InvalidDataException("Stored device is missing its access grant.");
        }
        foreach (var node in file["spaces"]!.AsArray())
        {
            var space = node!.AsObject();
            if (space["project_ids"] is not JsonArray || !ValidSecret((string?)space["secret"]))
                throw new InvalidDataException("Invalid saved space.");
            if (!space.ContainsKey("policy")) space["policy"] = SpacePolicy.Legacy();
            SpacePolicy.Validate(space["policy"]?.AsObject());
        }
        if (file["group"] is JsonObject group) ValidateGroup(group);
        if (create && name != (string?)file["host_name"])
        {
            file["host_name"] = name;
            save = true;
        }
        file["v"] = 6;
        var clientIdentity = directory.Read("device.json")?.AsObject();
        var result = new RemoteRegistry(directory, file, allowPairing, clientIdentity == null ? null :
            new LocalClient(IrohEndpoint.PublicId(RemoteDirectory.Key(clientIdentity)),
                Claim((string?)clientIdentity["name"] ?? "Tcode", (string?)clientIdentity["platform"])));
        if (save) result.Save();
        return result;
    }

    internal RemoteRegistry Copy()
        => new(directory, file.DeepClone().AsObject(), allowPairing, local) { invitation = invitation };

    private LocalClient GroupClient()
    {
        if (local != null) return local;
        var device = directory.LoadDevice(null, null);
        return local = new(IrohEndpoint.PublicId(device.Key), device.Claim);
    }

    internal void Save() => directory.Save(FileName, file);

    internal bool ChangedFrom(RemoteRegistry before) => !JsonNode.DeepEquals(before.file, file);

    internal void Revise(RemoteRegistry before)
    {
        if (before.GroupId != GroupId && HasInvite) Mint();
        if (ChangedFrom(before))
            file["policy_revision"] = checked(file["policy_revision"]!.GetValue<ulong>() + 1);
    }

    internal void Mint() => invitation = Pairing ? new Ticket(Secret(), Stopwatch.GetTimestamp()) : null;

    internal void Enable(bool enabled)
    {
        file["pairing_enabled"] = enabled;
        Mint();
    }

    private bool UseInvite(string? secret)
    {
        if (invitation is not { Seconds: > 0 } active) return false;
        if (EqualSecret(secret, active.Secret))
        {
            invitation = null;
            return true;
        }
        invitation = active.Failures + 1 >= FailureLimit ? null : active with { Failures = active.Failures + 1 };
        return false;
    }

    private static JsonObject? Find(JsonArray items, string id)
        => items.OfType<JsonObject>().FirstOrDefault(item => (string?)item["id"] == id);

    internal JsonObject? Space(string id) => Find(Spaces, id);

    private static string? MemberSpace(JsonObject device)
        => (string?)device["access"]?["type"] == "spaces" &&
           device["access"]?["content"] is JsonArray { Count: 1 } ids ? (string?)ids[0] : null;

    internal HostPeer? SpacePeer(string id, string? device = null, string? name = null, string? attachment = null)
    {
        var space = Space(id);
        if (space == null) return null;
        return new HostPeer(attachment ?? $"space:{id}", device, id, Strings(space["project_ids"]).ToHashSet(StringComparer.Ordinal),
            Policy: space["policy"]!.DeepClone().AsObject(), Name: name, SpaceName: (string?)space["name"]);
    }

    internal HostPeer? Admit(string id, string attachment)
    {
        var device = Find(Devices, id);
        if (device == null) return null;
        string? name = (string?)device["name"];
        if ((string?)device["access"]?["type"] == "full")
            return DeviceAccess == "none" ? null : new HostPeer(attachment, id, ViewOnly: DeviceAccess == "view", Name: name);
        return MemberSpace(device) is string space ? SpacePeer(space, id, name, attachment) : null;
    }

    internal bool HasDevice(string id) => Find(Devices, id) != null;

    internal static JsonObject DeviceClaim(JsonObject request)
    {
        var device = request["device"] as JsonObject ?? throw new InvalidDataException("Missing device details.");
        return Claim(device.String("name"), (string?)device["platform"]);
    }

    private static JsonObject Device(string id, JsonObject claim, string? space = null) => new()
    {
        ["id"] = id, ["name"] = claim.String("name"), ["platform"] = claim["platform"]?.DeepClone(),
        ["created_unix"] = Now, ["access"] = space == null ? Wire.Tag("full") : Wire.Tag("spaces", new JsonArray(space))
    };

    internal void RefreshDevice(string id, JsonObject claim)
    {
        if (Find(Devices, id) is not { } device) return;
        device["name"] = claim.String("name");
        device["platform"] = claim["platform"]?.DeepClone();
    }

    internal static JsonObject Rejected(string reason, string type = "pair_rejected")
        => new() { ["type"] = type, ["reason"] = reason };

    internal JsonObject Pair(string remote, JsonObject request)
    {
        if (!Pairing) return Rejected("disabled");
        var claim = DeviceClaim(request);
        var secret = (string?)request["secret"];
        var reply = new JsonObject { ["type"] = "paired", ["host_name"] = Name };
        if ((string?)request["space"] is { } spaceId)
        {
            var space = Space(spaceId);
            if (space == null || (bool?)space["link_enabled"] != true || (int?)space["link_failures"] >= FailureLimit)
                return Rejected("space_unavailable");
            if (HasDevice(remote)) return Rejected("already_member");
            if (!EqualSecret(secret, space.String("secret")))
            {
                space["link_failures"] = (int?)space["link_failures"] + 1 ?? 1;
                return Rejected("invalid");
            }
            Devices.Add(Device(remote, claim, spaceId));
            reply["space_name"] = space.String("name");
        }
        else
        {
            if (!UseInvite(secret)) return Rejected("invalid");
            if (HasDevice(remote)) RefreshDevice(remote, claim);
            else Devices.Add(Device(remote, claim));
            Introduce(Find(Devices, remote)!);
            if (RosterFor(remote) is { } roster) reply["group"] = roster;
        }
        return reply;
    }

    internal void Revoke(string id)
    {
        if (Find(Devices, id) is { } device) Devices.Remove(device);
        if (Group is JsonObject group && Find(group["devices"]!.AsArray(), id) is { } member && IsMember(member))
            SetMember(group["devices"]!.AsArray(), member.DeepClone().AsObject(), false);
    }

    private static void Renew(JsonObject space)
    {
        space["secret"] = Secret();
        space["link_failures"] = 0;
        space["link_enabled"] = true;
    }

    private static string Label(string value)
        => ValidText(value) ? value.Trim() : throw new InvalidDataException("Invalid name.");

    internal string? EditSpace(JsonObject action)
    {
        var kind = action.Required("type");
        var args = action["content"] as JsonObject ?? throw new InvalidDataException("Missing space details.");
        switch (kind)
        {
            case "create":
                var id = Guid.NewGuid().ToString();
                var created = new JsonObject
                {
                    ["id"] = id, ["name"] = Label(args.Required("name")), ["created_unix"] = Now,
                    ["project_ids"] = new JsonArray(), ["policy"] = SpacePolicy.New()
                };
                Renew(created);
                Spaces.Add(created);
                return id;
            case "move_member":
            case "remove_member":
                var device = Find(Devices, args.Required("device_id")) ?? throw new InvalidDataException("Unknown device.");
                if (kind == "move_member")
                {
                    var target = Space(args.Required("space_id")) ?? throw new InvalidDataException("Unknown space.");
                    device["access"] = Wire.Tag("spaces", new JsonArray(target.String("id")));
                }
                else
                {
                    if (MemberSpace(device) is not string old) throw new InvalidDataException("Unknown member space.");
                    if ((bool?)args["regenerate_link"] == true && Space(old) is { } previous) Renew(previous);
                    Devices.Remove(device);
                }
                return null;
        }

        string spaceId = args.Required("id");
        var space = Space(spaceId) ?? throw new InvalidDataException("Unknown space.");
        switch (kind)
        {
            case "rename": space["name"] = Label(args.Required("name")); break;
            case "delete":
                Spaces.Remove(space);
                foreach (var member in Devices.OfType<JsonObject>().ToArray())
                {
                    if (member["access"]?["content"] is not JsonArray ids) continue;
                    for (int i = ids.Count - 1; i >= 0; i--) if ((string?)ids[i] == spaceId) ids.RemoveAt(i);
                    if (ids.Count == 0) Devices.Remove(member);
                }
                break;
            case "set_projects":
                if (args["project_ids"] is not JsonArray projects || projects.Any(p => !ValidText((string?)p)))
                    throw new InvalidDataException("Invalid project list.");
                space["project_ids"] = RemoteProtocol.Array(Strings(projects).Distinct());
                break;
            case "regenerate_link": Renew(space); break;
            case "set_link_enabled": space["link_enabled"] = args["enabled"]!.GetValue<bool>(); break;
            case "set_policy":
                SpacePolicy.Validate(args["policy"] as JsonObject);
                space["policy"] = args["policy"]!.DeepClone();
                break;
            case "set_hidden_from_threads": space["hidden_from_threads"] = args["hidden"]!.GetValue<bool>(); break;
            default: throw new InvalidDataException("Unknown space action.");
        }
        return null;
    }

    internal JsonObject Snapshot(ushort port, string? relay, string[] sources, JsonArray traverse,
        Func<string, JsonObject?> path, string? created = null)
    {
        string Link(string secret, string? space) =>
            new Invitation(Id, secret, space, space == null ? GroupId : null, sources, relay, port).Url();

        var devices = new JsonArray();
        foreach (var item in Devices.OfType<JsonObject>())
        {
            var device = item.DeepClone().AsObject();
            var id = item.String("id");
            var scope = MemberSpace(item);
            device["access"] = scope == null ? Wire.Tag("full") : Wire.Tag("space", new JsonObject { ["space_id"] = scope });
            if (path(id) is { } active) device["path"] = active;
            devices.Add(device);
        }
        var spaces = new JsonArray();
        foreach (var record in Spaces.OfType<JsonObject>())
        {
            var id = record.String("id");
            var space = record.DeepClone().AsObject();
            space.Remove("secret");
            space.Remove("link_failures");
            var dead = (int?)record["link_failures"] >= FailureLimit;
            space["link_dead"] = dead;
            if (Pairing && !dead && (bool?)record["link_enabled"] == true)
                space["link"] = Link(record.String("secret"), id);
            var members = new JsonArray();
            foreach (var device in devices.OfType<JsonObject>())
                if ((string?)device["access"]?["content"]?["space_id"] == id) members.Add(device.DeepClone());
            space["members"] = members;
            spaces.Add(space);
        }
        var result = new JsonObject
        {
            ["enabled"] = Pairing, ["expires_in_secs"] = invitation?.Seconds ?? 0, ["host_id"] = Id,
            ["host_name"] = Name, ["devices"] = devices, ["spaces"] = spaces, ["traverse"] = traverse
        };
        if (Pairing && HasInvite) result["invite"] = Link(invitation!.Secret, null);
        if (created != null) result["created_space_id"] = created;
        if (GroupInfo() is { } info) result["group"] = info;
        return result;
    }
}
