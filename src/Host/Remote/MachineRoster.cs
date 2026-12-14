using System.Text.Json.Nodes;
using Tcode.Remote;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Host;

internal sealed partial class RemoteRegistry
{
    internal JsonObject? Group => file["group"] as JsonObject;
    internal string? GroupId => (string?)Group?["id"];
    internal string DeviceAccess => Group == null ? "operate" : file.String("device_access");
    internal bool AcceptThreads => DeviceAccess == "operate" && (bool?)file["accept_threads"] == true;
    internal bool AcceptProjects => DeviceAccess == "operate" && (bool?)file["accept_projects"] == true;
    private JsonObject RequiredGroup => Group ?? throw new InvalidDataException("This machine is not in a group.");
    private JsonArray Machines => RequiredGroup["machines"]!.AsArray();
    private JsonArray GroupDevices => RequiredGroup["devices"]!.AsArray();
    private JsonArray Declined => (RequiredGroup["declined"] ??= new JsonArray()).AsArray();

    private static bool IsMember(JsonObject record) => (string?)record["entry"]?["state"] == "member";
    private static long Counter(JsonNode? stamp) => (long?)stamp?["counter"] ?? 0;
    private JsonObject Stamp(JsonNode? previous)
        => new() { ["by"] = Id, ["counter"] = checked(Counter(previous) + 1) };

    internal string[] Members()
        => Group == null ? [] : Machines.OfType<JsonObject>().Where(IsMember).Select(item => item.String("id")).ToArray();

    internal IEnumerable<JsonObject> OtherMachines()
        => Group == null ? [] : Machines.OfType<JsonObject>().Where(m => IsMember(m) && m.String("id") != Id);

    internal JsonObject? Machine(string id)
        => Group != null && Find(Machines, id) is { } member && IsMember(member) ? member : null;

    internal static DialTarget Target(JsonObject machine) =>
        new(machine.String("id"), (string?)machine["relay"], Strings(machine["addrs"]));

    private static void ValidateMachine(JsonObject machine)
    {
        var sources = Strings(machine["traverse"]);
        var addresses = Strings(machine["addrs"]);
        if (!ValidText((string?)machine["name"]) || sources.Length > 8 || addresses.Length > AddressLimit ||
            addresses.Any(a => !ValidAddress(a)) || sources.Any(s => s.Length > 512 || s is not ("off" or "official") && !ValidUrl(s))
            || machine["relay"] != null && !ValidUrl((string?)machine["relay"]))
            throw new InvalidDataException("Invalid machine details.");
    }

    private static void ValidateGroup(JsonObject state)
    {
        if (!ValidSecret((string?)state["id"]) || !ValidText((string?)state["name"]))
            throw new InvalidDataException("Invalid group name or id.");
        foreach (var field in new[] { "devices", "machines" })
        {
            var ids = new HashSet<string>();
            foreach (var node in state[field]?.AsArray() ?? throw new InvalidDataException("Missing group entries."))
            {
                var item = node?.AsObject() ?? throw new InvalidDataException("Missing group entry.");
                var entry = item["entry"] as JsonObject;
                if (!ValidId((string?)item["id"]) || !ids.Add(item.String("id")) || !ValidText((string?)item["name"])
                    || entry == null || (string?)entry["state"] is not ("member" or "removed")
                    || !ValidId((string?)entry["by"]) || Counter(entry) < 1 || (long?)entry["changed_unix"] == null)
                    throw new InvalidDataException("Invalid group entry.");
                if (field == "machines")
                {
                    ValidateMachine(item);
                    if (item["label"] is JsonObject label && (!ValidId((string?)label["by"])
                        || Counter(label) < 1 || label["text"] != null && !ValidText((string?)label["text"])))
                        throw new InvalidDataException("Invalid machine label.");
                }
            }
        }
    }

    private void SetMember(JsonArray entries, JsonObject record, bool joining)
    {
        var known = Find(entries, record.String("id"));
        var stamp = Stamp(known?["entry"]);
        stamp["state"] = joining ? "member" : "removed";
        stamp["changed_unix"] = Now;
        record["entry"] = stamp;
        if (known == null) entries.Add(record);
        else
        {
            if (known["label"] != null) record["label"] = known["label"]!.DeepClone();
            entries[entries.IndexOf(known)] = record;
        }
    }

    private static JsonObject DeviceSummary(JsonObject device)
        => new() { ["id"] = device.String("id"), ["name"] = device.String("name"), ["platform"] = device["platform"]?.DeepClone() };

    private void Introduce(JsonObject device)
    {
        if (Group != null && (string?)device["access"]?["type"] == "full")
            SetMember(GroupDevices, DeviceSummary(device), true);
    }

    private JsonArray CarriedDevices()
    {
        var devices = new JsonArray();
        foreach (var device in Devices.OfType<JsonObject>())
            if ((string?)device["access"]?["type"] == "full") devices.Add(DeviceSummary(device));
        if (localId != null && local != null && Find(devices, localId) == null)
            devices.Add(new JsonObject
            {
                ["id"] = localId, ["name"] = (string?)local["name"] ?? "Tcode", ["platform"] = local["platform"]?.DeepClone()
            });
        return devices;
    }

    private void ApplyMembers()
    {
        foreach (var member in GroupDevices.OfType<JsonObject>())
        {
            var id = member.String("id");
            if (id == localId) continue;
            var existing = Find(Devices, id);
            var counter = Counter(member["entry"]);
            var declined = Find(Declined, id);
            if (declined != null && (Counter(declined) != counter || !IsMember(member)))
            {
                Declined.Remove(declined);
                declined = null;
            }
            if (!IsMember(member))
            {
                if (existing != null) Devices.Remove(existing);
            }
            else if (existing == null && declined == null)
            {
                if (Pairing) Devices.Add(Device(id, member));
                else Declined.Add(new JsonObject { ["id"] = id, ["counter"] = counter });
            }
        }
    }

    private static JsonObject Roster(JsonObject group, bool leaving = false)
    {
        var machines = new JsonArray();
        foreach (var item in group["machines"]!.AsArray().OfType<JsonObject>())
        {
            var machine = item.DeepClone().AsObject();
            machine["member"] = !leaving && IsMember(item);
            machine["label"] = item["label"]?["text"]?.DeepClone();
            machine.Remove("accepts");
            machine.Remove("entry");
            machines.Add(machine);
        }
        return new JsonObject { ["id"] = group.String("id"), ["name"] = group.String("name"), ["machines"] = machines };
    }

    internal JsonObject? RosterFor(string deviceId)
        => Group != null && Find(GroupDevices, deviceId) is { } member && IsMember(member) ? Roster(Group) : null;

    internal void UpdateRoster(RemoteRegistry before)
    {
        if (localId == null) return;
        var active = RosterFor(localId);
        var old = before.RosterFor(localId);
        if (JsonNode.DeepEquals(old, active)) return;
        if (active == null && before.Group != null) active = Roster(before.Group, leaving: true);
        directory.Update(hosts => RemoteDirectory.ApplyRoster(hosts, Id, active, Id));
    }

    private JsonObject? GroupInfo()
    {
        if (Group == null) return null;
        var machines = new JsonArray();
        foreach (var item in Machines.OfType<JsonObject>().Where(IsMember))
            machines.Add(new JsonObject
            {
                ["id"] = item.String("id"), ["name"] = item.String("name"), ["this_machine"] = item.String("id") == Id,
                ["label"] = item["label"]?["text"]?.DeepClone(), ["accepts_threads"] = item["accepts"]?["threads"]?.DeepClone(),
                ["accepts_projects"] = item["accepts"]?["projects"]?.DeepClone()
            });
        var declined = new JsonArray();
        foreach (var rejection in (Group["declined"] as JsonArray ?? []).OfType<JsonObject>())
        {
            if (Find(GroupDevices, rejection.String("id")) is not { } item) continue;
            var device = DeviceSummary(item);
            device["access"] = Wire.Tag("full");
            device["created_unix"] = item["entry"]!["changed_unix"]!.DeepClone();
            declined.Add(device);
        }
        return new JsonObject
        {
            ["id"] = GroupId, ["name"] = Group.String("name"), ["machines"] = machines, ["declined"] = declined,
            ["accept_threads"] = AcceptThreads, ["accept_projects"] = AcceptProjects, ["device_access"] = DeviceAccess
        };
    }

    private JsonObject ThisMachine(string[] sources, string? relay) => new()
    {
        ["id"] = Id, ["name"] = Name, ["traverse"] = RemoteProtocol.Array(sources), ["relay"] = relay,
        ["accepts"] = new JsonObject { ["threads"] = AcceptThreads, ["projects"] = AcceptProjects }
    };

    internal void RefreshMachine(string[] sources, string? relay)
    {
        if (Machine(Id) is not { } previous) return;
        var item = ThisMachine(sources, relay);
        if (!item.All(pair => JsonNode.DeepEquals(previous[pair.Key], pair.Value)))
            SetMember(Machines, item, true);
    }

    internal JsonObject? EditGroup(JsonObject action, string[] sources, string? relay)
    {
        JsonObject? tell = null;
        var value = action["content"];
        switch (action.String("type"))
        {
            case "create":
                if (Group != null) throw new InvalidDataException("This machine is already in a group.");
                file["group"] = new JsonObject
                {
                    ["id"] = Secret(), ["name"] = Label(value!["name"]!.GetValue<string>()),
                    ["machines"] = new JsonArray(), ["devices"] = new JsonArray()
                };
                SetMember(Machines, ThisMachine(sources, relay), true);
                foreach (var node in CarriedDevices().OfType<JsonObject>()) SetMember(GroupDevices, node.DeepClone().AsObject(), true);
                break;
            case "remove_machine":
                var member = Machine(value!.GetValue<string>()) ?? throw new InvalidDataException("Unknown machine.");
                if (member.String("id") == Id) throw new InvalidDataException("Leave the group to remove this machine.");
                tell = member.DeepClone().AsObject();
                SetMember(Machines, member.DeepClone().AsObject(), false);
                break;
            case "admit":
                var deviceId = value!.GetValue<string>();
                if (Find(GroupDevices, deviceId) is not { } memberDevice || !IsMember(memberDevice))
                    throw new InvalidDataException("Unknown group device.");
                if (Find(Declined, deviceId) is { } declined) Declined.Remove(declined);
                if (!HasDevice(deviceId)) Devices.Add(Device(deviceId, memberDevice));
                break;
            case "set_label":
                var machine = Machine(value!["machine"]!.GetValue<string>()) ?? throw new InvalidDataException("Unknown machine.");
                var label = Stamp(machine["label"]);
                var text = ((string?)value["label"])?.Trim();
                if (!string.IsNullOrEmpty(text)) label["text"] = Label(text);
                machine["label"] = label;
                break;
            case "set_accept_threads": _ = RequiredGroup; file["accept_threads"] = value!.GetValue<bool>(); break;
            case "set_accept_projects": _ = RequiredGroup; file["accept_projects"] = value!.GetValue<bool>(); break;
            case "set_device_access":
                _ = RequiredGroup;
                if ((string?)value is not ("operate" or "view" or "none")) throw new InvalidDataException("Invalid access level.");
                file["device_access"] = value!.GetValue<string>();
                break;
            default: throw new InvalidDataException("Unknown group action.");
        }
        RefreshMachine(sources, relay);
        return tell;
    }

    internal JsonObject JoinRequest(Invitation invite, string[] sources, string? relay)
    {
        if (invite.Group == null || invite.HostId == Id || Group != null)
            throw new InvalidDataException("A different machine's group invitation is required.");
        var machine = ThisMachine(sources, relay);
        machine.Remove("id");
        machine.Remove("accepts");
        machine["devices"] = CarriedDevices();
        return new JsonObject { ["type"] = "join", ["group"] = invite.Group, ["secret"] = invite.Secret, ["machine"] = machine };
    }

    internal void Joined(Invitation invite, JsonObject reply, NetworkPath path)
    {
        if (Group != null || (string?)reply["type"] != "joined" || reply["state"] is not JsonObject state
            || (string?)state["id"] != invite.Group)
            throw new InvalidDataException((string?)reply["reason"] ?? "Unexpected group reply.");
        ValidateGroup(state);
        file["group"] = state.DeepClone();
        RequiredGroup.Remove("declined");
        if (Machine(Id) == null || Machine(invite.HostId) == null) throw new InvalidDataException("Group membership was not granted.");
        LearnHints(invite.HostId, path);
        ApplyMembers();
    }

    internal JsonObject GroupLine(string type = "sync")
    {
        var state = RequiredGroup.DeepClone().AsObject();
        state.Remove("declined");
        return new JsonObject { ["type"] = type, ["state"] = state };
    }

    internal JsonObject Leaving()
    {
        var current = Machine(Id) ?? throw new InvalidDataException("This machine is not in the group.");
        SetMember(Machines, current.DeepClone().AsObject(), false);
        var line = GroupLine();
        file.Remove("group");
        return line;
    }

    internal JsonObject ReceiveGroup(string remote, JsonObject line, NetworkPath path)
    {
        static JsonObject Reject(string reason) => Rejected(reason, "rejected");
        if (Group == null || remote == Id) return Reject("not_member");
        if ((string?)line["type"] == "join")
        {
            if ((string?)line["group"] != GroupId || line["machine"] is not JsonObject joining) return Reject("not_member");
            if (!Pairing) return Reject("disabled");
            ValidateMachine(joining);
            var brought = joining["devices"]?.AsArray() ?? [];
            foreach (var item in brought)
                if (item is not JsonObject d || !ValidId((string?)d["id"]) || !ValidText((string?)d["name"])
                    || d["platform"] != null && !ValidText((string?)d["platform"])) return Reject("not_member");
            if (!UseInvite((string?)line["secret"])) return Reject("invalid");
            var machine = new JsonObject
            {
                ["id"] = remote, ["name"] = joining.String("name"), ["traverse"] = joining["traverse"]?.DeepClone(),
                ["relay"] = (string?)joining["relay"] ?? path.Relay, ["addrs"] = joining["addrs"]?.DeepClone()
            };
            if (machine["traverse"] == null) machine.Remove("traverse");
            if (machine["addrs"] == null) machine.Remove("addrs");
            SetMember(Machines, machine, true);
            LearnHints(remote, path);
            foreach (var device in brought.OfType<JsonObject>())
                if (Find(GroupDevices, device.String("id")) == null) SetMember(GroupDevices, DeviceSummary(device), true);
            ApplyMembers();
            return GroupLine("joined");
        }
        if ((string?)line["type"] != "sync" || line["state"] is not JsonObject state || (string?)state["id"] != GroupId ||
            Find(Machines, remote) is not { } peer) return Reject("not_member");
        if (!IsMember(peer))
            return new JsonObject
            {
                ["type"] = "sync", ["state"] = new JsonObject
                {
                    ["id"] = GroupId, ["name"] = Group.String("name"),
                    ["machines"] = new JsonArray(peer.DeepClone()), ["devices"] = new JsonArray()
                }
            };
        Absorb(remote, state, path);
        return Group == null ? Reject("not_member") : GroupLine();
    }

    private static bool Newer(JsonNode? candidate, JsonNode? current)
    {
        if (candidate == null) return false;
        if (current == null) return true;
        if (Counter(candidate) != Counter(current)) return Counter(candidate) > Counter(current);
        bool removed = (string?)candidate["state"] == "removed", wasRemoved = (string?)current["state"] == "removed";
        if (removed != wasRemoved) return removed;
        return string.CompareOrdinal((string?)candidate["by"], (string?)current["by"]) > 0;
    }

    internal void Absorb(string remote, JsonObject state, NetworkPath path)
    {
        if (Machine(remote) == null || (string?)state["id"] != GroupId) return;
        ValidateGroup(state);
        foreach (string field in new[] { "machines", "devices" })
        {
            var entries = RequiredGroup[field]!.AsArray();
            foreach (var item in state[field]!.AsArray().OfType<JsonObject>())
            {
                var known = Find(entries, item.String("id"));
                if (known == null)
                {
                    entries.Add(item.DeepClone());
                    continue;
                }
                if (field == "machines" && Newer(item["label"], known["label"])) known["label"] = item["label"]!.DeepClone();
                if (!Newer(item["entry"], known["entry"])) continue;
                var replacement = item.DeepClone().AsObject();
                if (field == "machines") replacement["label"] = known["label"]?.DeepClone();
                entries[entries.IndexOf(known)] = replacement;
            }
        }
        if (Machine(Id) == null) { file.Remove("group"); return; }
        LearnHints(remote, path);
        ApplyMembers();
    }

    private void LearnHints(string remote, NetworkPath path)
    {
        if (Machine(remote) is not { } machine) return;
        if (ValidUrl(path.Relay)) machine["relay"] = path.Relay;
        if (path.Address != null) RemoteDirectory.Addresses(machine, [path.Address]);
    }
}
