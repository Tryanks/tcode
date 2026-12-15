using System.Diagnostics;
using System.Security.Cryptography;
using System.Text.Json.Nodes;
using static Tcode.Remote.RemoteProtocol;

namespace Tcode.Remote;

internal sealed class RemoteDirectory(string root)
{
    private static readonly Lock Gate = new();
    internal string Root { get; } = Path.GetFullPath(root);

    private string FileName(string name) => Path.Combine(Root, name);

    internal JsonNode? Read(string name)
    {
        try
        {
            using var input = new FileStream(FileName(name), FileMode.Open, FileAccess.Read, FileShare.Read | FileShare.Delete);
            return JsonNode.Parse(input) ?? throw new InvalidDataException($"Invalid {name}.");
        }
        catch (FileNotFoundException) { return null; }
        catch (DirectoryNotFoundException) { return null; }
    }

    internal static FileStreamOptions PrivateOptions(FileMode mode)
    {
        var options = new FileStreamOptions { Mode = mode, Access = FileAccess.ReadWrite, Share = FileShare.None };
        if (!OperatingSystem.IsWindows()) options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
        return options;
    }

    private FileStream Acquire(string name)
    {
        Directory.CreateDirectory(Root);
        var started = Stopwatch.GetTimestamp();
        while (true)
        {
            try { return new FileStream(FileName(name), PrivateOptions(FileMode.OpenOrCreate)); }
            catch (IOException) when (Stopwatch.GetElapsedTime(started) < TimeSpan.FromSeconds(3)) { Thread.Sleep(25); }
        }
    }

    internal void Save(string name, JsonNode value)
    {
        Directory.CreateDirectory(Root);
        var path = FileName(name);
        var tmp = path + "." + Guid.NewGuid().ToString("N") + ".tmp";
        try
        {
            using (var file = new FileStream(tmp, PrivateOptions(FileMode.CreateNew)))
            {
                using (var writer = new System.Text.Json.Utf8JsonWriter(file, new() { Indented = true })) value.WriteTo(writer);
                file.Flush(flushToDisk: true);
            }
            File.Move(tmp, path, overwrite: true);
        }
        finally { File.Delete(tmp); }
    }

    internal static byte[] Key(JsonObject record)
    {
        if ((string?)record["secret_key"] is not string key || !ValidId(key))
            throw new InvalidDataException("The Tcode machine key is invalid.");
        return Convert.FromHexString(key);
    }

    internal static string NewKey() => Convert.ToHexStringLower(RandomNumberGenerator.GetBytes(32));

    internal (byte[] Key, JsonObject Claim) LoadDevice(string? name, string? platform)
    {
        lock (Gate)
        {
            using var lease = Acquire("device.lock");
            var saved = Read("device.json")?.AsObject();
            var device = saved ?? new JsonObject { ["v"] = 1, ["secret_key"] = NewKey() };
            if ((int?)device["v"] != 1) throw new InvalidDataException("Unknown device.json version.");
            var key = Key(device);
            var claim = Claim(name ?? (string?)device["name"] ?? Environment.MachineName,
                platform ?? (string?)device["platform"] ?? Platform());
            if (saved == null || !JsonNode.DeepEquals(saved["name"], claim["name"]) ||
                !JsonNode.DeepEquals(saved["platform"], claim["platform"]))
            {
                device["name"] = claim["name"]?.DeepClone();
                device["platform"] = claim["platform"]?.DeepClone();
                Save("device.json", device);
            }
            return (key, claim);
        }
    }

    private static string Platform() => OperatingSystem.IsIOS() ? "iOS" : OperatingSystem.IsAndroid() ? "Android"
        : OperatingSystem.IsWindows() ? "Windows" : OperatingSystem.IsMacOS() ? "macOS" : "Linux";

    internal string? LocalId()
        => Read("traverse.json") is JsonObject host ? IrohEndpoint.PublicId(Key(host)) : null;

    internal JsonArray Hosts()
    {
        try
        {
            var hosts = Read("hosts.json")?.AsArray() ?? new JsonArray();
            foreach (var item in hosts)
            {
                if (item is not JsonObject host || !ValidId((string?)host["host_id"]))
                    throw new InvalidDataException("A machine has no valid host ID.");
                if (host["traverse"] is JsonValue legacy) host["traverse"] = Array(Strings(legacy));
            }
            return hosts;
        }
        catch (Exception error) when (error is System.Text.Json.JsonException or InvalidOperationException
            or InvalidDataException or IOException or UnauthorizedAccessException)
        {
            throw new InvalidDataException("Could not read the saved machines in hosts.json.", error);
        }
    }

    internal void Update(Action<JsonArray> update) => UpdateIfChanged(hosts => { update(hosts); return true; });

    internal bool UpdateIfChanged(Func<JsonArray, bool> update)
    {
        lock (Gate)
        {
            using var lease = Acquire("hosts.lock");
            var hosts = Hosts();
            if (!update(hosts)) return false;
            Save("hosts.json", hosts);
            return true;
        }
    }

    internal static JsonObject? Find(JsonArray hosts, string id)
        => hosts.OfType<JsonObject>().FirstOrDefault(host => string.Equals((string?)host["host_id"], id, StringComparison.OrdinalIgnoreCase));

    internal static void Addresses(JsonObject host, IEnumerable<string> hints)
    {
        var merged = hints.Concat(Strings(host["addrs"])).Where(ValidAddress).Distinct().Take(AddressLimit).ToList();
        if (merged.Count != 0) host["addrs"] = Array(merged);
    }

    internal static void ApplyRoster(JsonArray hosts, string from, JsonObject? roster, string? local)
    {
        static void RemoveGroup(JsonObject entry)
        {
            entry.Remove("group_id");
            entry.Remove("group_name");
            entry.Remove("label");
        }

        if (roster == null)
        {
            if (Find(hosts, from) is { } host) RemoveGroup(host);
            return;
        }
        var groupId = roster.String("id");
        if (!ValidSecret(groupId) || !ValidText(roster.String("name")) || roster["machines"] is not JsonArray machines)
            throw new InvalidDataException("Invalid machine group roster.");
        foreach (var machine in machines.OfType<JsonObject>())
        {
            var id = machine.String("id").ToLowerInvariant();
            if (id == local || !ValidId(id)) continue;
            var host = Find(hosts, id);
            if (host?["space_id"] != null) continue;
            if ((bool?)machine["member"] != true)
            {
                if (host != null && (string?)host["group_id"] == groupId) RemoveGroup(host);
                continue;
            }
            if (host == null)
            {
                host = new JsonObject { ["host_id"] = id };
                hosts.Add(host);
            }
            host["group_id"] = groupId;
            host["group_name"] = roster.String("name");
            host["name"] = machine.String("name");
            host["label"] = machine["label"]?.DeepClone();
            if (Strings(host["traverse"]).Length == 0) host["traverse"] = machine["traverse"]?.DeepClone();
            if (host["relay"] == null && ValidUrl((string?)machine["relay"])) host["relay"] = machine["relay"]!.DeepClone();
            Addresses(host, Strings(host["addrs"]).Concat(Strings(machine["addrs"])));
        }
    }
}
