using System.Runtime.InteropServices.JavaScript;
using System.Text.Json.Nodes;

namespace Tcode;

internal static partial class BrowserStorage
{
    [JSImport("globalThis.localStorage.getItem")]
    internal static partial string? Get(string key);
    [JSImport("globalThis.localStorage.setItem")]
    internal static partial void Set(string key, string value);
    [JSImport("globalThis.localStorage.removeItem")]
    internal static partial void Remove(string key);
    [JSImport("globalThis.localStorage.key")]
    private static partial string? Key(int index);

    private static string Prefix => $"tcode.pending.{BrowserSession.HostId}.{BrowserSession.DeviceId}.";
    private static IEnumerable<string> Pending()
    {
        var prefix = Prefix;
        int count = JSHost.GlobalThis.GetPropertyAsJSObject("localStorage")!.GetPropertyAsInt32("length");
        for (var i = 0; i < count; i++)
            if (Key(i) is { } name && name.StartsWith(prefix, StringComparison.Ordinal)) yield return name;
    }

    internal static void ClearOutbox()
    {
        foreach (var name in Pending().ToArray()) Remove(name);
    }

    internal static JsonObject Deliver(JsonObject request)
    {
        if (!BrowserSession.SignedIn) throw new IOException("Browser sign-in required.");
        var entries = new JsonArray();
        var key = (string?)request["key"] ?? "";
        var operation = (string?)request["op"];
        var name = Prefix + key;
        if (operation == "retire")
        {
            Remove(name);
            return new() { ["retired"] = true };
        }
        long sequence = 0;
        foreach (var record in Pending().Select(Get).OfType<string>().Select(item => JsonNode.Parse(item)!.AsObject())
                     .OrderBy(item => (long)item["sequence"]!))
        {
            sequence = (long)record["sequence"]!;
            entries.Add(record["entry"]!.DeepClone());
        }
        var queue = new Outbox(entries);
        var response = queue.Handle(request);
        if (queue.Dirty)
        {
            // Different tabs must not overwrite unrelated, unacknowledged commands.
            var record = new JsonObject { ["sequence"] = checked(sequence + 1), ["entry"] = entries[^1]!.DeepClone() };
            Set(name, record.ToJsonString());
        }
        return response;
    }
}
