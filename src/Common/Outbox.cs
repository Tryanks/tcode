using System.Text;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed class Outbox(JsonArray entries)
{
    internal bool Dirty { get; private set; }
    internal JsonArray Entries => entries;

    internal JsonObject Handle(JsonObject request)
    {
        string key = (string?)request["key"] ?? "";
        string? operation = (string?)request["op"];
        if (operation == "list") return new() { ["entries"] = entries.DeepClone() };
        if (key.Length is 0 or > 256) throw new InvalidDataException("Invalid delivery key.");
        var index = entries.IndexOf(entries.FirstOrDefault(entry => (string?)entry?["key"] == key));
        if (operation == "retire")
        {
            if (index >= 0)
            {
                entries.RemoveAt(index);
                Dirty = true;
            }
            return new() { ["retired"] = true };
        }
        if (operation != "put" || request["command"] is not JsonObject command ||
            (string?)command["type"] is not { Length: > 0 } type)
            throw new InvalidDataException("Invalid outbox request.");
        if (!DeliveryPolicy.Save(type)) return new() { ["saved"] = false };
        if (index >= 0)
        {
            if (!JsonNode.DeepEquals(entries[index]?["command"], command))
                throw new InvalidDataException("This delivery key was already used for a different request.");
        }
        else
        {
            entries.Add((JsonNode)new JsonObject { ["key"] = key, ["command"] = command.DeepClone() });
            if (entries.Count > DeliveryPolicy.MaxItems || Encoding.UTF8.GetByteCount(entries.ToJsonString()) > DeliveryPolicy.MaxBytes)
            {
                entries.RemoveAt(entries.Count - 1);
                throw new IOException("The offline queue is full. Reconnect before sending another command.");
            }
            Dirty = true;
        }
        return new() { ["saved"] = true };
    }
}
