using System.Globalization;
using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;

namespace Tcode;

internal static class IndexFingerprint
{
    internal static string Compute(JsonObject snapshot)
        => Compute(snapshot, (JsonArray?)snapshot["sessions"] ?? [], (JsonArray?)snapshot["projects"] ?? []);

    internal static string Compute(JsonObject snapshot, IEnumerable<JsonNode?> sessions, IEnumerable<JsonNode?> projects)
    {
        var json = new StringBuilder();
        json.Append('[');
        WriteObject(snapshot, summary: true);
        json.Append(',');
        WriteArray(sessions.OrderBy(row => (string?)row?["id"], StringComparer.Ordinal));
        json.Append(',');
        WriteArray(projects);
        json.Append(']');
        return Convert.ToBase64String(SHA256.HashData(Encoding.UTF8.GetBytes(json.ToString())))
            .TrimEnd('=').Replace('+', '-').Replace('/', '_');

        void WriteObject(JsonObject obj, bool summary)
        {
            json.Append('{');
            bool comma = false;
            foreach ((string key, JsonNode? value) in obj.OrderBy(pair => pair.Key, StringComparer.Ordinal))
            {
                if (summary && key is "archived_revision" or "sessions" or "projects") continue;
                if (comma) json.Append(',');
                WriteString(key);
                json.Append(':');
                if (summary && key is "worktree_shared" or "title_generating" && value is JsonArray set)
                    WriteArray(set.OrderBy(v => (string?)v, StringComparer.Ordinal));
                else Write(value);
                comma = true;
            }
            json.Append('}');
        }

        void WriteArray(IEnumerable<JsonNode?> items)
        {
            json.Append('[');
            bool comma = false;
            foreach (var item in items)
            {
                if (comma) json.Append(',');
                Write(item);
                comma = true;
            }
            json.Append(']');
        }

        void Write(JsonNode? value)
        {
            switch (value)
            {
                case JsonObject obj: WriteObject(obj, false); break;
                case JsonArray array: WriteArray(array); break;
                case JsonValue primitive when primitive.TryGetValue<string>(out var text): WriteString(text); break;
                default: json.Append(value?.ToJsonString() ?? "null"); break;
            }
        }

        void WriteString(string text)
        {
            json.Append('"');
            foreach (char c in text)
            {
                switch (c)
                {
                    case '"': json.Append("\\\""); break;
                    case '\\': json.Append("\\\\"); break;
                    case '\b': json.Append("\\b"); break;
                    case '\f': json.Append("\\f"); break;
                    case '\n': json.Append("\\n"); break;
                    case '\r': json.Append("\\r"); break;
                    case '\t': json.Append("\\t"); break;
                    case < ' ': json.Append("\\u").Append(((int)c).ToString("x4", CultureInfo.InvariantCulture)); break;
                    default: json.Append(c); break;
                }
            }
            json.Append('"');
        }
    }
}
