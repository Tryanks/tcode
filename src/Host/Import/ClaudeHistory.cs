using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Import;

internal static class ClaudeHistory
{
    private static bool Message(JsonObject row) => row.Text("type") is "user" or "assistant" or "system" or "attachment";

    private static HashSet<string> Branch(List<JsonObject> rows)
    {
        var parents = new Dictionary<string, string?>(StringComparer.Ordinal);
        string? named = null, last = null;
        bool rewind = false, empty = false;
        foreach (var row in rows)
        {
            if (row.Text("type") == "last-prompt")
            {
                if (row.Trimmed("leafUuid") is { } leaf)
                {
                    rewind = row.Flag("explicit") || rewind && named == leaf;
                    named = leaf;
                    empty = false;
                }
                else if (row.Flag("explicit") && row.ContainsKey("leafUuid") && row["leafUuid"] == null)
                {
                    named = null;
                    rewind = false;
                    empty = true;
                }
                continue;
            }
            if (row.Text("uuid") is not { } id) continue;
            parents[id] = row.Text("parentUuid") ?? row.Text("logicalParentUuid");
            if (!Message(row) || row.Flag("isSidechain")) continue;
            if (row.Text("subtype") == "compact_boundary") named = null;
            last = id;
            rewind = empty = false;
        }
        HashSet<string> Walk(string? id)
        {
            var seen = new HashSet<string>(StringComparer.Ordinal);
            while (id != null && parents.TryGetValue(id, out var parent) && seen.Add(id)) id = parent;
            return seen;
        }
        if (empty) return [];
        var branch = Walk(last);
        return named != null && parents.ContainsKey(named) && (rewind || !branch.Contains(named)) ? Walk(named) : branch;
    }

    internal static Transcript Read(ExternalThread source, CancellationToken cancel)
    {
        var rows = new List<JsonObject>();
        using (var input = new StreamReader(ExternalHistory.Open(source.File)))
        {
            while (input.ReadLine() is { } line)
            {
                cancel.ThrowIfCancellationRequested();
                if (ParseObject(line) is { } row) rows.Add(row);
            }
        }
        var branch = Branch(rows);
        var result = new Transcript();
        var plan = new ClaudePlan();
        var pending = new Dictionary<string, Transcript.Entry>(StringComparer.Ordinal);
        long fallback = ExternalHistory.Modified(source.File);
        string? agent = null, custom = null, ai = null;
        foreach (var row in rows)
        {
            cancel.ThrowIfCancellationRequested();
            long ts = result.Stamp(row, fallback);
            if (row.Flag("isMeta") || row.Flag("isSidechain") ||
                Message(row) && !branch.Contains(row.Text("uuid") ?? "")) continue;
            var message = row.Object("message");
            switch (row.Text("type"))
            {
                case "agent-name": agent = row.Trimmed("agentName"); break;
                case "custom-title": custom = row.Trimmed("customTitle"); break;
                case "ai-title": ai = row.Trimmed("aiTitle"); break;
                case "system" when row.Text("subtype") == "compact_boundary":
                    result.Compact(ts);
                    break;
                case "user":
                    if (message.Text("content") is { } user) User(result, ts, user);
                    foreach (var block in message.Rows("content"))
                    {
                        if (block.Text("type") == "text" && block.Text("text") is { } text) User(result, ts, text);
                        else if (block.Text("type") == "tool_result" && block.Text("tool_use_id") is { } id &&
                            pending.Remove(id, out var call))
                        {
                            var output = row.Object("toolUseResult") ?? row.Object("tool_use_result");
                            string status = block.Flag("is_error") ? "failed" : "completed";
                            if (output.Flag("interrupted") || Interrupted(block.Text("content") ?? "")) status = "interrupted";
                            if (status == "completed" && plan.Apply(call.Content, output) is { } steps) result.Plan(ts, steps);
                            call.Content = ClaudeSession.FinishContent(call.Content, block, output, status);
                            call.End = ts;
                            if (call.Content.Text("kind") == "command_execution" && output.Object("bashEditDiff") is { } edit)
                                CommandChanges(result, ts, id, edit);
                        }
                    }
                    break;
                case "assistant":
                    foreach (var block in message.Rows("content"))
                    {
                        switch (block.Text("type"))
                        {
                            case "text" when block.Text("text") is { } text:
                                result.Text(ts, "assistant_message", text, block.Text("id"));
                                break;
                            case "thinking" when block.Text("thinking") is { } thinking:
                                result.Text(ts, "reasoning", thinking, block.Text("id"));
                                break;
                            case "tool_use":
                                var name = block.Text("name") ?? "tool";
                                var data = block.Object("input") ?? new();
                                if (name is "TodoWrite" or "TodoRead" && data["todos"] is JsonArray)
                                {
                                    result.Plan(ts, ProviderContent.Steps(data, "todos"));
                                    break;
                                }
                                var item = result.Item(ts, ClaudeSession.StartContent(name, data), block.Text("id"));
                                if (block.Trimmed("id") is { } id) pending[id] = item;
                                break;
                        }
                    }
                    break;
            }
        }
        foreach (var call in pending.Values)
            if (call.Content.ContainsKey("status")) call.Content["status"] = "interrupted";
        result.Title = agent ?? custom ?? ai;
        return result;
    }

    private static void CommandChanges(Transcript result, long ts, string id, JsonObject edit)
    {
        var files = new JsonArray();
        foreach (var file in edit.Rows("files"))
        {
            if (file.Text("filePath") is not { } path) continue;
            var hunks = new List<string>();
            foreach (var hunk in file.Rows("hunks"))
            {
                hunks.Add($"@@ -{hunk["oldStart"]},{hunk["oldLines"]} +{hunk["newStart"]},{hunk["newLines"]} @@");
                hunks.AddRange(hunk.Strings("lines"));
            }
            files.Add(new JsonObject
            {
                ["path"] = path, ["kind"] = file.Flag("created") ? "create" : file.Flag("deleted") ? "delete" : "modify",
                ["diff"] = hunks.Count > 0 ? string.Join('\n', hunks) : null
            });
        }
        foreach (var path in edit.Strings("changedFiles"))
            if (!files.Any(file => file.Text("path") == path)) files.Add(new JsonObject { ["path"] = path, ["kind"] = "changed" });
        if (files.Count > 0)
            result.Item(ts, new() { ["kind"] = "file_change", ["changes"] = files, ["status"] = "completed", ["command"] = id },
                id + ":changes");
    }

    private static bool Interrupted(string text) =>
        text.StartsWith("[Request interrupted by user]", StringComparison.Ordinal)
        || text.StartsWith("[Request interrupted: the session ended", StringComparison.Ordinal)
        || text.StartsWith("[Agent call interrupted: the process running", StringComparison.Ordinal)
        || text.StartsWith("[Tool call did not complete: the turn was ended", StringComparison.Ordinal)
        || text.StartsWith("[Tool call interrupted: the session ended", StringComparison.Ordinal)
        || text.StartsWith("[Tool call skipped: the turn was stopped", StringComparison.Ordinal)
        || text.StartsWith("[Tool call skipped: the turn ended", StringComparison.Ordinal);

    private static void User(Transcript result, long ts, string text)
    {
        if (Interrupted(text)) return;
        string? Value(string tag)
        {
            var start = text.IndexOf($"<{tag}>", StringComparison.Ordinal);
            if (start < 0) return null;
            start += tag.Length + 2;
            var end = text.IndexOf($"</{tag}>", start, StringComparison.Ordinal);
            return end < start ? null : text[start..end].Trim();
        }
        if (Value("command-name") is { } command)
        {
            var args = Value("command-args");
            result.Text(ts, "user_message", string.IsNullOrEmpty(args) ? command : $"{command} {args}");
            return;
        }
        if (text.Contains("<local-command-caveat>", StringComparison.Ordinal)) return;
        bool local = false;
        foreach (var tag in new[] { "local-command-stdout", "local-command-stderr" })
        {
            if (Value(tag) is not { } value) continue;
            local = true;
            if (value is "" or "(no content)") continue;
            result.Item(ts, new() { ["kind"] = "other", ["provider_kind"] = tag, ["summary"] = value });
        }
        if (!local) result.Text(ts, "user_message", text);
    }
}
