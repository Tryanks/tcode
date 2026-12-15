using System.Text;
using System.Text.Encodings.Web;
using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed record SearchableEntry(string Id, int Turn, string Kind, string Text)
{
    private static readonly JsonSerializerOptions Json = new() { Encoder = JavaScriptEncoder.UnsafeRelaxedJsonEscaping };

    internal static SearchableEntry? From(SessionEntry entry)
    {
        var content = entry.Content;
        string Read(string key) => content[key] is JsonValue v && v.TryGetValue<string>(out var s) ? s : "";
        string WithFiles() => content["attachments"] is JsonArray files
            ? Read("text") + " " + string.Join(' ', files.Select(item => item?.ToString()))
            : Read("text");

        (string kind, string text) = entry.Kind switch
        {
            "user_message" => ("user_message", WithFiles()),
            "feedback" => ("user_message", Read("text")),
            "steer_requested" or "steer_accepted" or "steer_rejected" => ("steer", WithFiles()),
            "assistant_message" => ("assistant_message", Read("text")),
            "plan" => ("assistant_message", Read("markdown")),
            "plan_mode_entered" => ("other", Read("reason")),
            "command_execution" => ("command_execution", Read("command")),
            "file_change" when content["changes"] is JsonArray changes =>
                ("file_change", string.Join(' ', changes.OfType<JsonObject>().Select(change => change["path"]?.ToString()))),
            "tool_call" => ("tool_call", $"{Read("name")} {content["input"]?.ToJsonString(Json)}"),
            "subagent" => ("other", $"{Read("agent_type")} {Read("description")} {Read("summary")}"),
            "image_read" => ("other", Read("path")),
            "web_search" => ("other", Read("query")),
            "other" => ("other", $"{Read("provider_kind")} {Read("summary")}"),
            _ => ("", "")
        };
        return string.IsNullOrWhiteSpace(text) ? null : new(entry.Id, entry.Turn, kind, Collapse(text));
    }

    private static string Collapse(string value)
    {
        int cursor = 0;
        StringBuilder? result = null;
        for (int i = 0; i < value.Length; i++)
        {
            if (!char.IsWhiteSpace(value[i])) continue;
            int end = i + 1;
            while (end < value.Length && char.IsWhiteSpace(value[end])) end++;
            if (i > 0 && end < value.Length && value[i] == ' ' && end == i + 1) continue;
            result ??= new(value.Length);
            result.Append(value, cursor, i - cursor);
            if (i > 0 && end < value.Length) result.Append(' ');
            cursor = end;
            i = end - 1;
        }
        return result == null ? value : result.Append(value, cursor, value.Length - cursor).ToString();
    }

    internal static string Fold(string query) => query.Trim().Replace("\u0130", "i\u0307").ToLowerInvariant();

    internal int Find(string folded)
    {
        if (!Text.Contains('\u0130')) return Text.IndexOf(folded, StringComparison.OrdinalIgnoreCase);
        var expanded = Fold(Text);
        int index = expanded.IndexOf(folded, StringComparison.Ordinal);
        if (index < 0) return -1;
        int offset = 0;
        for (int i = 0; i < Text.Length; i++)
        {
            if (offset == index) return i;
            if (offset > index)
            {
                index = expanded.IndexOf(folded, offset, StringComparison.Ordinal);
                if (index < 0) return -1;
                if (offset == index) return i;
            }
            offset += Text[i] == '\u0130' ? 2 : 1;
        }
        return -1;
    }

    internal string Snippet(int index, string query)
    {
        const int length = 140;
        if (Text.Length <= length) return Text;
        int start = index, end = index;
        int left = Math.Max(0, length - query.EnumerateRunes().Count()) / 2;
        int remaining = length;
        void Prepend()
        {
            start--;
            if (start > 0 && char.IsLowSurrogate(Text[start])) start--;
            remaining--;
        }
        while (start > 0 && left-- > 0) Prepend();
        while (end < Text.Length && remaining > 0)
        {
            end += char.IsSurrogatePair(Text, end) ? 2 : 1;
            remaining--;
        }
        while (start > 0 && remaining > 0) Prepend();
        return (start > 0 ? "…" : "") + Text[start..end] + (end < Text.Length ? "…" : "");
    }
}
