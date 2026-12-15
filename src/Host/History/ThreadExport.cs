using System.Text;
using System.Text.Json.Nodes;
using Tcode.Host.Providers;

namespace Tcode.Host;

internal static class ThreadExport
{
    private const int MaximumBytes = 8 * 1024 * 1024;

    internal static JsonObject Render(JsonObject meta, JsonObject[] records, string format, CancellationToken cancel)
    {
        if (records.Any(record => record["missing_blobs"] != null))
            throw new ProtocolException("missing_attachment", "An attachment is missing. Restore it before exporting the thread.");
        using var output = new MemoryStream();
        string mime, extension;
        switch (format)
        {
            case "jsonl":
                mime = "application/x-ndjson";
                extension = "jsonl";
                Write(new JsonObject
                {
                    ["type"] = "tcode_thread", ["version"] = 1, ["meta"] = meta,
                    ["attachments"] = "references_only", ["redaction"] = "none"
                }.ToJsonString());
                foreach (var record in records) Write(record.ToJsonString());
                break;
            case "markdown":
                mime = "text/markdown";
                extension = "md";
                var timeline = new SessionTimeline();
                foreach (var record in records)
                {
                    cancel.ThrowIfCancellationRequested();
                    timeline.Apply(record);
                }
                Markdown(meta, timeline, Write);
                break;
            default: throw new ProtocolException("invalid_format", "Use markdown or jsonl.");
        }
        string stem = new(((string?)meta["title"] ?? "thread")
            .Select(c => char.IsControl(c) || "/\\:*?\"<>|".Contains(c) ? '-' : c).ToArray());
        stem = string.Concat(stem.Trim().Trim('.').EnumerateRunes().Take(120));
        if (stem.Length == 0) stem = "thread";
        return Wire.Tag("thread_export", new JsonObject
        {
            ["bytes"] = Convert.ToBase64String(output.GetBuffer(), 0, (int)output.Length),
            ["suggested_name"] = $"{stem}.{extension}", ["mime"] = mime
        });

        void Write(string text)
        {
            cancel.ThrowIfCancellationRequested();
            if (output.Length + Encoding.UTF8.GetByteCount(text) + 1 > MaximumBytes)
                throw new ProtocolException("export_too_large", "The thread export exceeds 8 MiB.");
            output.Write(Encoding.UTF8.GetBytes(text));
            output.WriteByte(10);
        }
    }

    private static void Markdown(JsonObject meta, SessionTimeline timeline, Action<string> write)
    {
        var provider = Harness.Get(meta.Required("provider"));
        write($"""
            # {meta["title"]}

            - Format: Tcode Markdown export v1
            - Session ID: {Code(meta["id"])}
            - Provider/model: {provider.Name} / {(string?)meta["model"] ?? "provider default"}
            - Workspace: {Code(meta["cwd"])}
            - Created: {meta["created_at"]} (Unix seconds)
            - Updated: {meta["updated_at"]} (Unix seconds)
            - Attachments are referenced by recorded local path.
            - Messages and tool output may contain sensitive information. Tcode does not redact them.

            ## Conversation
            """);
        if (timeline.Entries.Count == 0) write("\n_No completed turns._");
        var files = new HashSet<string>(StringComparer.Ordinal);
        foreach (var turn in timeline.Entries.GroupBy(item => item.Turn))
        {
            bool incomplete = timeline.Turns.ElementAtOrDefault(turn.Key)?.Closed != true;
            write($"\n### Turn {turn.Key + 1}{(incomplete ? " (incomplete)" : "")}");
            foreach (var item in turn)
            {
                JsonObject data = item.Content;
                if (data["attachments"] is JsonArray attachments)
                    foreach (var path in attachments.OfType<JsonValue>()) files.Add(path.ToString());
                string? heading = item.Kind switch
                {
                    "user_message" or "steer_requested" or "feedback" => "User",
                    "assistant_message" => "Assistant",
                    "plan" => "Plan",
                    "command_execution" => "Command",
                    "tool_call" => "Tool",
                    "reasoning" => null,
                    "image_read" => "Image",
                    "file_change" => "File changes",
                    "subagent" => "Subagent",
                    "web_search" => "Search",
                    _ => item.Kind.Replace('_', ' ')
                };
                if (heading == null) continue;
                var text = data["text"] ?? data["markdown"] ?? data["summary"] ?? data["query"] ??
                    data["path"] ?? data["command"] ?? data["name"] ?? data["description"] ?? data["message"];
                if (text == null && data["changes"] is JsonArray changes)
                    text = string.Join("\n", changes.Select(c => "- " + Code(c?["path"])));
                if (text == null) continue;
                write($"\n#### {heading}\n\n{text}");
                if ((string?)data["output"] is { Length: > 0 } output)
                {
                    int run = 0, longest = 2;
                    foreach (char c in output)
                    {
                        run = c == '~' ? run + 1 : 0;
                        longest = Math.Max(longest, run);
                    }
                    string fence = new('~', longest + 1);
                    write("\n" + fence);
                    write(output);
                    write(fence);
                }
            }
        }
        if (files.Count == 0) return;
        write("\n## Attachment references\n");
        foreach (var path in files) write("- " + Code(path));
    }

    private static string Code(JsonNode? field) => "\u0060" + (field?.ToString() ?? "").Replace("\u0060", "\\\u0060") + "\u0060";
}
