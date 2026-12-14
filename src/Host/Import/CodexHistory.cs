using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Import;

internal sealed class CodexHistory
{
    private readonly Transcript transcript = new();
    private readonly Dictionary<string, Transcript.Entry> pending = new(StringComparer.Ordinal);
    private readonly Dictionary<long, Transcript.Entry> running = [];
    private readonly Dictionary<string, Transcript.Entry> stdin = new(StringComparer.Ordinal);
    private readonly Dictionary<Transcript.Entry, StringBuilder> typing = [];

    internal static Transcript Read(ExternalThread source, ExternalHistory files, CancellationToken cancel)
    {
        var history = new CodexHistory();
        var fallback = ExternalHistory.Modified(source.File);
        foreach (var row in new CodexRollouts(files, cancel).Rows(source.File))
        {
            var time = history.transcript.Stamp(row, history.transcript.Updated ?? fallback);
            if (row.Object("payload") is not { } payload) continue;
            switch (row.Text("type"))
            {
                case "response_item": history.Response(time, payload); break;
                case "event_msg": history.Event(time, payload); break;
            }
        }
        foreach (var open in history.pending.Values.Concat(history.running.Values))
            open.Content["status"] = "interrupted";
        return history.transcript;
    }

    private static JsonObject Command(string command, string status = "in_progress") => new()
    {
        ["kind"] = "command_execution", ["command"] = command, ["input"] = new JsonArray(),
        ["output"] = "", ["exit_code"] = null, ["status"] = status
    };

    private static string Name(string? ns, string name)
        => ns?.StartsWith("mcp__", StringComparison.Ordinal) == true ? ns[5..] + "/" + name : name;

    private void Response(long ts, JsonObject data)
    {
        var key = data.Text("call_id") ?? "";
        var id = data.Text("id");
        switch (data.Text("type"))
        {
            case "message":
                var role = data.Text("role");
                if (role is not ("assistant" or "user")) break;
                bool user = role == "user";
                foreach (var part in data.Rows("content"))
                {
                    if (part.Text("type") != (user ? "input_text" : "output_text") || part.Text("text") is not { } text) continue;
                    if (user && (text.TrimStart().StartsWith("<environment_context", StringComparison.Ordinal) ||
                        text.TrimStart().StartsWith("<permissions", StringComparison.Ordinal))) continue;
                    transcript.Text(ts, user ? "user_message" : "assistant_message", text);
                }
                break;
            case "reasoning":
                var reasoning = string.Join('\n', data.Rows("summary").Select(part => part.Text("text")).OfType<string>());
                if (reasoning.Length > 0) transcript.Text(ts, "reasoning", reasoning);
                break;
            case "function_call" or "custom_tool_call":
                Begin(ts, key, data);
                break;
            case "function_call_output" or "custom_tool_call_output":
                Finish(ts, key, data["output"]);
                break;
            case "web_search_call":
                var action = data.Object("action");
                var url = action.Trimmed("url");
                var query = action.Text("type") switch
                {
                    "search" => action.Trimmed("query") ?? action.Strings("queries").FirstOrDefault(),
                    "open_page" => url,
                    "find_in_page" when action.Trimmed("pattern") is { } pattern => $"'{pattern}'" + (url != null ? " in " + url : ""),
                    "find_in_page" => url,
                    _ => null
                };
                transcript.Item(ts, new() { ["kind"] = "web_search", ["query"] = query ?? "" }, id);
                break;
            case "image_generation_call":
                string? prompt = data.Text("revised_prompt");
                var image = data.Trimmed("result");
                string state = data.Text("status") switch
                {
                    "failed" => "failed", "completed" => "completed", _ => image != null ? "completed" : "interrupted"
                };
                var item = ProviderContent.Tool("image_generation", new JsonObject { ["revised_prompt"] = prompt }, null, state);
                item["family"] = new JsonObject { ["type"] = "image_generation", ["prompt"] = prompt };
                if (image != null) item["image_reads"] = new JsonArray(new JsonObject
                {
                    ["media_type"] = "image/png", ["data_base64"] = image
                });
                transcript.Item(ts, item, id);
                break;
            case "tool_search_call":
                var args = data["arguments"];
                var tool = ProviderContent.Tool("tool_search", args, null, "in_progress");
                if (args.Text("query") is { } q)
                    tool["family"] = new JsonObject { ["type"] = "load_tools", ["query"] = q };
                var searchCall = transcript.Item(ts, tool, key);
                if (key != "") pending[key] = searchCall;
                break;
            case "tool_search_output" when pending.Remove(key, out var search):
                var found = new List<string>();
                foreach (var name in data.Rows("tools"))
                {
                    if (name.Text("name") is not { } group) continue;
                    if (name["tools"] is JsonArray)
                        found.AddRange(name.Rows("tools").Select(t => Name(group, t.Text("name") ?? "")));
                    else found.Add(group);
                }
                search.End = ts;
                search.Content["status"] = "completed";
                search.Content["output"] = string.Join('\n', found);
                if (search.Content.Object("family") is { } family) family["tools"] = StringArray(found);
                break;
            case "local_shell_call":
                transcript.Item(ts, Command(string.Join(' ', data.Object("action").Strings("command")), "completed"), id);
                break;
        }
    }

    private static JsonNode? Parsed(JsonNode? raw)
    {
        if (raw is not JsonValue value || !value.TryGetValue<string>(out var text)) return raw;
        try { return JsonNode.Parse(text) ?? raw; }
        catch (JsonException) { return raw; }
    }

    private void Begin(long ts, string key, JsonObject data)
    {
        var input = Parsed(data["arguments"] ?? data["input"]);
        var name = Name(data.Text("namespace"), data.Text("name") ?? "tool");
        if (name == "write_stdin" && input.Number("session_id") is { } session && running.TryGetValue(session, out var target))
        {
            if (!typing.TryGetValue(target, out var buffer)) typing[target] = buffer = new();
            foreach (char character in input.Text("chars") ?? "")
            {
                switch (character)
                {
                    case '\r': case '\n':
                        if (buffer.ToString().Trim() is { Length: > 0 } line) target.Content["input"]!.AsArray().Add(line);
                        buffer.Clear();
                        break;
                    case '\u0003': buffer.Clear(); break;
                    case '\b': case '\u007f':
                        if (buffer.Length > 0 && char.IsLowSurrogate(buffer[buffer.Length - 1]) && buffer.Length >= 2) buffer.Length -= 2;
                        else if (buffer.Length > 0) buffer.Length--;
                        break;
                    default: buffer.Append(character); break;
                }
            }
            stdin[key] = target;
            return;
        }
        if (name == "update_plan" && input is JsonObject plan && plan["plan"] is JsonArray)
        {
            transcript.Plan(ts, ProviderContent.Steps(input, "plan"), input.Text("explanation"));
            return;
        }
        var content = name == "exec_command" && input.Text("cmd") is { } cmd
            ? Command(cmd) : ProviderContent.Tool(name, input, null, "in_progress");
        if (name == "view_image" && input.Text("path") is { } path)
            content["family"] = new JsonObject { ["type"] = "read", ["path"] = path };
        else if (name == "sleep" && data.Text("namespace") == "clock" && input.Number("duration_ms") is { } ms)
            content["family"] = new JsonObject { ["type"] = "wait", ["duration_ms"] = ms };
        else if (Questions(name, input, null) is { } questions) content["family"] = questions;
        var entry = transcript.Item(ts, content, key);
        if (key.Length > 0) pending[key] = entry;
    }

    private static JsonObject? Questions(string name, JsonNode? input, string? output)
    {
        if (name is not ("request_user_input" or "request_user_input_async")) return null;
        var answers = ParseObject(output).Object("answers");
        var questions = new JsonArray();
        foreach (var question in input.Rows("questions"))
        {
            if ((question.Text("question") ?? question.Text("title")) is not { } text) continue;
            questions.Add(new JsonObject
            {
                ["question"] = text, ["options"] = question["options"]?.DeepClone() ?? new JsonArray(),
                ["answers"] = answers.Object(question.Text("id") ?? "")?["answers"]?.DeepClone() ?? new JsonArray()
            });
        }
        return new JsonObject { ["type"] = "question", ["questions"] = questions };
    }

    private static bool Interrupted(string text) => text == "aborted before dispatch" ||
        text.StartsWith("Wall time: ", StringComparison.Ordinal) && text.EndsWith(" seconds\naborted by user", StringComparison.Ordinal) ||
        text.StartsWith("aborted by user after ", StringComparison.Ordinal) && text.EndsWith('s');

    private static (string Text, int? Exit, long? Session) Printed(string output)
    {
        int marker = output.IndexOf("\nOutput:\n", StringComparison.Ordinal);
        if (marker < 0 && output.EndsWith("\nOutput:", StringComparison.Ordinal)) marker = output.Length - 8;
        if (marker < 0) return (output, null, null);
        int? code = null;
        long? session = null;
        foreach (var line in output[..marker].Split('\n'))
        {
            const string running = "Process running with session ID ";
            if (line.StartsWith(running, StringComparison.Ordinal) && long.TryParse(line[running.Length..], out long id))
                session = id;
            foreach (var tag in new[] { "Process exited with code ", "Exit code: " })
                if (line.StartsWith(tag, StringComparison.Ordinal) && int.TryParse(line[tag.Length..], out int exit)) code = exit;
        }
        return (output[Math.Min(marker + 9, output.Length)..], code, session);
    }

    private static JsonObject Output(JsonNode? raw)
    {
        var parsed = Parsed(raw);
        if (parsed is JsonArray || parsed is JsonObject obj && obj["content"] is JsonArray)
        {
            var result = parsed.DeepClone();
            foreach (var part in (result as JsonArray ?? result["content"]!.AsArray()).OfType<JsonObject>())
            {
                if (part.Text("type") is not ("image_url" or "input_image") ||
                    (part.Text("image_url") ?? part.Object("image_url").Text("url")) is not { } data) continue;
                var split = data.IndexOf(";base64,", StringComparison.Ordinal);
                if (!data.StartsWith("data:image/", StringComparison.Ordinal) || split < 5) continue;
                part["type"] = "image";
                part["mimeType"] = data[5..split];
                part["data"] = data[(split + 8)..];
            }
            return ProviderContent.Tool("", null, result, parsed.Flag("isError") ? "failed" : "completed");
        }
        return new()
        {
            ["output"] = parsed.Text("output") ?? parsed?.ToString() ?? "",
            ["status"] = parsed.Flag("isError") ? "failed" : "completed"
        };
    }

    private void Finish(long ts, string key, JsonNode? raw)
    {
        bool more = stdin.Remove(key, out var entry);
        if (!more && !pending.Remove(key, out entry)) return;
        var result = Output(raw);
        string output = result.Text("output") ?? "";
        var item = entry!.Content;
        if (item.Text("kind") == "command_execution")
        {
            if (Interrupted(output))
            {
                if (!more) { entry.End = ts; item["status"] = "interrupted"; }
                return;
            }
            var printed = Printed(output);
            item["output"] = (more ? item.Text("output") : "") + printed.Text;
            if (printed.Exit == null && (more || printed.Session != null))
            {
                if (printed.Session is { } id) running[id] = entry;
                return;
            }
            item["exit_code"] = printed.Exit;
            item["status"] = printed.Exit is not null and not 0 ? "failed" : "completed";
            foreach (var active in running.Where(p => p.Value == entry).ToArray()) running.Remove(active.Key);
            typing.Remove(entry);
        }
        else
        {
            var name = item.Text("name") ?? "";
            var images = result["image_reads"] as JsonArray;
            bool failed = result.Text("status") == "failed";
            if (name == "view_image" && !failed && images is { Count: > 0 })
                entry.Content = new() { ["kind"] = "image_read", ["path"] = item["input"].Text("path"), ["image"] = images[0]!.DeepClone() };
            else
            {
                item["status"] = failed ? "failed" : Interrupted(output) ? "interrupted" : "completed";
                if (images != null) item["image_reads"] = images.DeepClone();
                if (Questions(name, item["input"], output) is { } questions) item["family"] = questions;
                item["output"] = name.Contains('/') ? Printed(output).Text : output;
            }
        }
        entry.End = ts;
    }

    private void Event(long ts, JsonObject data)
    {
        switch (data.Text("type"))
        {
            case "context_compacted": transcript.Compact(ts); break;
            case "thread_rolled_back": Rollback(data.Number("num_turns") ?? 0); break;
            case "patch_apply_end": Record(ts, data.Text("call_id"), FileChanges(data)); break;
            case "item_completed" when data.Object("item") is { } item:
                var id = item.Text("id");
                switch (item.Text("type"))
                {
                    case "CommandExecution":
                        var command = item.Strings("command").ToArray();
                        var line = command is [_, "-c" or "-lc", var script] ? script : string.Join(' ', command);
                        var content = Command(line, Status(item));
                        content["output"] = item.Text("aggregated_output") ?? "";
                        content["exit_code"] = item.Number("exit_code");
                        Record(ts, id, content);
                        break;
                    case "FileChange": Record(ts, id, FileChanges(item)); break;
                }
                break;
        }
    }

    private static string Status(JsonObject item) => item.Text("status")?.ToLowerInvariant() switch
    {
        "completed" or "success" => "completed", "declined" or "rejected" => "declined",
        "failed" or "error" => "failed", _ => "interrupted"
    };

    private static JsonObject FileChanges(JsonObject item)
    {
        var changes = new JsonArray();
        foreach (var (path, change) in (item.Object("changes") ?? new()).OrderBy(c => c.Key, StringComparer.Ordinal))
        {
            var move = change.Text("move_path");
            string kind = change.Text("type") switch { "add" => "create", "delete" => "delete", _ => move == null ? "modify" : "rename" };
            string diff = change.Text("unified_diff") ?? change.Text("content") ?? "";
            if (move != null) diff += "\n\nMoved to: " + move;
            changes.Add(new JsonObject { ["path"] = path, ["kind"] = kind, ["diff"] = diff });
        }
        var output = string.Join('\n', new[] { item.Text("stdout"), item.Text("stderr") }.Where(s => !string.IsNullOrEmpty(s)));
        return new() { ["kind"] = "file_change", ["changes"] = changes, ["status"] = Status(item), ["output"] = output == "" ? null : output };
    }

    private void Record(long time, string? id, JsonObject content)
    {
        if (string.IsNullOrEmpty(id)) { transcript.Item(time, content); return; }
        pending.Remove(id);
        var call = transcript.Entries.LastOrDefault(e => e.Data.Text("id") == id);
        if (call == null) transcript.Item(time, content, id);
        else { call.Content = content; call.End = time; }
    }

    private void Rollback(long count)
    {
        if (count < 1) return;
        int first = -1;
        for (int i = transcript.Entries.Count - 1; i >= 0; i--)
        {
            if (!transcript.Entries[i].User) continue;
            first = i;
            if (--count == 0) break;
        }
        if (first < 0) return;
        var discarded = transcript.Entries.Skip(first).ToHashSet();
        transcript.Entries.RemoveRange(first, transcript.Entries.Count - first);
        foreach (var call in pending.Where(kv => discarded.Contains(kv.Value)).ToArray()) pending.Remove(call.Key);
        foreach (var call in stdin.Where(kv => discarded.Contains(kv.Value)).ToArray()) stdin.Remove(call.Key);
        foreach (var command in running.Where(kv => discarded.Contains(kv.Value)).ToArray()) running.Remove(command.Key);
        foreach (var entry in discarded) typing.Remove(entry);
    }
}
