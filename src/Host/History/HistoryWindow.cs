using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal static class HistoryWindow
{
    private const int MaxPage = 2000;
    private const int Baseline = 400;
    private const int WindowBytes = 512 * 1024;
    private const int OutputBytes = 4096;

    internal static JsonObject Window(SessionState session, SessionTimeline timeline, HostCall request, bool page)
    {
        var history = session.Records;
        var limit = page ? Math.Clamp((int?)request.Args["limit"] ?? MaxPage, 1, MaxPage) : Baseline;
        int end = page ? (int)Math.Clamp((long?)request.Args["before"] ?? history.Count, 0, history.Count) : history.Count;
        int target = Math.Max(0, end - limit);
        int start = timeline.Turns.LastOrDefault(t => t.StartRow <= target)?.StartRow ?? target;
        if (!page && request.After is ulong after && after <= (ulong)end) start = Math.Min(start, (int)after);
        var records = new List<JsonObject>();
        int size = 0;
        int from = end;
        while (from > start)
        {
            var record = ForClient(history[from - 1], from - 1);
            var bytes = Encoding.UTF8.GetByteCount(record.ToJsonString()) + 1;
            if (records.Count != 0 && size + bytes > WindowBytes - 384) break;
            from--;
            size += bytes;
            records.Add(record);
        }
        if (!page && request.After is ulong cursor && cursor >= (ulong)from && cursor <= (ulong)end)
        {
            int trim = (int)cursor - from;
            records.RemoveRange(records.Count - trim, trim);
            start = from = (int)cursor;
        }
        records.Reverse();
        var data = new JsonObject
        {
            ["from"] = from, ["end"] = end, ["records"] = Coalesce(records), ["truncated"] = from > start
        };
        if (page) return Wire.Tag("session_history_page", data);
        data["total"] = history.Count;
        data["total_turns"] = timeline.Turns.Count;
        return Wire.Tag("session_snapshot", data);
    }

    private static JsonArray Coalesce(IEnumerable<JsonObject> rows)
    {
        var merged = new JsonArray();
        JsonObject? previous = null;
        foreach (var record in rows)
        {
            var message = record["event"]!;
            if ((string?)message["type"] == "delta" && previous?["event"] is JsonObject last
                && (string?)last["type"] == "delta" && JsonNode.DeepEquals(last["item_id"], message["item_id"])
                && JsonNode.DeepEquals(last["kind"], message["kind"]))
            {
                var left = (string?)last["text"] ?? "";
                var right = (string?)message["text"] ?? "";
                if ((string?)message["kind"] == "command_output")
                {
                    long length = ((long?)previous["elided"] ?? Encoding.UTF8.GetByteCount(left))
                        + ((long?)record["elided"] ?? Encoding.UTF8.GetByteCount(right));
                    if (length > OutputBytes) previous["elided"] = length;
                    last["text"] = Edge(left + right, tail: true);
                }
                else last["text"] = left + right;
                continue;
            }
            merged.Add((JsonNode)record);
            previous = record;
        }
        return merged;
    }

    private static string Edge(string text, bool tail)
    {
        var bytes = Encoding.UTF8.GetBytes(text);
        if (bytes.Length <= OutputBytes) return text;
        int start = tail ? bytes.Length - OutputBytes : 0;
        int end = tail ? bytes.Length : OutputBytes;
        while (start < end && (bytes[start] & 0xc0) == 0x80) start++;
        while (end < bytes.Length && end > start && (bytes[end] & 0xc0) == 0x80) end--;
        return Encoding.UTF8.GetString(bytes, start, end - start);
    }

    internal static JsonObject ForClient(JsonObject source, int row)
    {
        var record = (JsonObject)source.DeepClone();
        record.Remove("recovery");
        var data = SessionTimeline.ReadEvent(record);
        if (data.Parent == null) record["event"] = data;
        if (data["content"] is JsonObject content && (string?)data["type"] is "item_started" or "item_updated" or "item_completed")
        {
            string? kind = (string?)content["kind"];
            var output = (string?)content["output"];
            var projected = output;
            if (kind == "tool_call" && content["image_reads"] is JsonArray pictures)
            {
                foreach (var image in pictures.OfType<JsonObject>())
                {
                    if ((string?)image["data_base64"] is not { Length: > 0 } value) continue;
                    projected = projected?.Replace(value, "[image]", StringComparison.Ordinal);
                    image["data_base64"] = "";
                }
            }
            if (kind == "image_read" && content["image"] is JsonObject inline) inline["data_base64"] = "";
            if (kind is "command_execution" or "tool_call" && output != null && projected != null)
            {
                projected = Edge(projected, kind == "command_execution");
                if (projected != output)
                {
                    record["elided"] = (long)Encoding.UTF8.GetByteCount(output);
                    content["output"] = projected;
                }
            }
        }
        if ((string?)data["type"] == "delta" && (string?)data["kind"] == "command_output" &&
            (string?)data["text"] is { } text && Encoding.UTF8.GetByteCount(text) > OutputBytes)
        {
            record["elided"] = (long)Encoding.UTF8.GetByteCount(text);
            data["text"] = Edge(text, tail: true);
        }
        var length = Encoding.UTF8.GetByteCount(record.ToJsonString());
        if (length > Frames.MaxBytes - 2048)
            record["event"] = new JsonObject { ["type"] = "record_withheld", ["row"] = row, ["bytes"] = length };
        return record;
    }
}
