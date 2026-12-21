using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class CodexSession
{
    private void Lifecycle(JsonObject source, bool done, string? parent)
    {
        if (source.Text("id") is not { } id) return;
        var body = ItemContent(source, done, Content(id), done && stoppedCommands.Remove(id));
        if (done)
        {
            inputBuffer.Remove(id);
            if (detachedCommands.Remove(id)) refreshTerminals?.TrySetResult();
        }
        Item(id, body, done, parent);
        if (done && parent is null && source.Text("type") == "agentMessage" && source["questions"] is JsonArray { Count: > 0 })
            AsyncQuestions(source);
    }

    internal static JsonObject ItemContent(JsonObject source, bool done, JsonObject? previous = null, bool stopped = false)
    {
        string status = source.Text("status") switch
        {
            "failed" or "error" => "failed", "declined" => "declined", "interrupted" => "interrupted",
            _ => done ? "completed" : "in_progress"
        };
        var type = source.Text("type");
        switch (type)
        {
            case "agentMessage" when source["questions"] is JsonArray { Count: > 0 }:
            {
                var body = ToolItem("request_user_input_async", new JsonObject { ["questions"] = source["questions"]!.DeepClone() }, status: status);
                var questions = new JsonArray();
                foreach (var row in source.Rows("questions").Where(row => row.Trimmed("title") is not null))
                {
                    var options = row.Strings("options").Select(label => new JsonObject { ["label"] = label, ["description"] = "" }).Copies();
                    questions.Add(new JsonObject { ["question"] = row.Text("title"), ["options"] = options, ["answers"] = new JsonArray() });
                }
                body["family"] = new JsonObject { ["type"] = "question", ["questions"] = questions };
                return body;
            }
            case "agentMessage": return TextItem(source.Text("text") ?? previous.Text("text") ?? "");
            case "reasoning":
                var segments = ProviderContent.Answers(source["summary"]).Concat(ProviderContent.Answers(source["content"])).ToArray();
                return TextItem(segments.Length > 0 ? string.Join('\n', segments) : previous.Text("text") ?? "", true);
            case "plan" or "proposed_plan":
                return new JsonObject { ["kind"] = "plan", ["markdown"] = source.Text("text") ?? previous.Text("markdown") ?? "" };
            case "commandExecution":
            {
                var body = CommandItem(ShellScript(source.Text("command") ?? previous.Text("command") ?? ""),
                    source.Text("aggregatedOutput") ?? previous.Text("output") ?? "", status, source.Number("exitCode"));
                if (stopped && status == "failed")
                {
                    body["status"] = "interrupted";
                    if (body.Number("exit_code") == -1) body["exit_code"] = null;
                }
                if (previous?["input"] is { } lines) body["input"] = lines.DeepClone();
                return body;
            }
            case "fileChange":
                return new JsonObject
                {
                    ["kind"] = "file_change", ["status"] = status,
                    ["changes"] = source.Rows("changes").Where(row => row.Text("path") is not null).Select(FileChange).Copies()
                };
            case "mcpToolCall" or "dynamicToolCall":
            {
                var name = (type == "mcpToolCall" ? source.Text("server") + "/" : "") + source.Text("tool");
                var result = ToolItem(name, source["arguments"], source["result"] ?? source["contentItems"], status);
                if (source.Object("error").Text("message") is { } error) result["output"] = error;
                return result;
            }
            case "collabAgentToolCall":
            {
                var input = new JsonObject();
                foreach (var key in new[] { "senderThreadId", "receiverThreadIds", "prompt", "model", "reasoningEffort" })
                    if (source[key] is { } value) input[key] = value.DeepClone();
                string summary = source.Trimmed("prompt") ?? string.Join(", ", source.Strings("receiverThreadIds"));
                if (summary.Length > 0) input["summary"] = summary;
                return ToolItem(source.Text("tool") ?? "agent", input, source.Object("agentsStates") is { Count: > 0 } states
                    ? states.ToJsonString() : null, status);
            }
            case "imageView":
                return new JsonObject { ["kind"] = "image_read", ["path"] = source.Text("path") ?? "", ["image"] = source["image"]?.DeepClone() };
            case "imageGeneration":
            {
                var prompt = source.Trimmed("revisedPrompt");
                var input = new JsonObject();
                if (prompt is not null) input["revised_prompt"] = prompt;
                var files = StringArray(source.Rows("inputImages").Select(row => row.Text("path")).OfType<string>());
                if (files.Count > 0) input["input_images"] = files;
                var picture = ProviderContent.ImageAttachment(source.Text("result"), "image/png", source.Trimmed("savedPath"));
                if (source["failure"] is not null) status = "failed";
                else if (picture is not null && status == "in_progress") status = "completed";
                var body = ToolItem("image_generation", input, source["failure"], status);
                if (picture is not null) body["image_reads"] = new JsonArray(picture);
                body["family"] = new JsonObject { ["type"] = "image_generation", ["prompt"] = prompt };
                return body;
            }
            case "webSearch":
            {
                var input = new JsonObject { ["query"] = source.Text("query") ?? "" };
                if (source["action"] is { } action) input["action"] = action.DeepClone();
                return ToolItem("webSearch", input, source["results"] is JsonArray { Count: > 0 } links ? links.ToJsonString() : null, status);
            }
            case "sleep":
            {
                var duration = source.Number("durationMs");
                var item = ToolItem("sleep", new JsonObject { ["duration_ms"] = duration }, status: status);
                if (duration is not null) item["family"] = new JsonObject { ["type"] = "wait", ["duration_ms"] = duration };
                return item;
            }
            default: return new JsonObject { ["kind"] = "other", ["provider_kind"] = type ?? "unknown", ["summary"] = source.ToJsonString() };
        }
    }

    internal static JsonObject FileChange(JsonObject row)
    {
        var change = row.Object("kind");
        var kind = (change.Text("type") ?? row.Text("kind")) switch
        {
            "add" => "create", "delete" => "delete",
            _ when change.Text("movePath") is not null || change.Text("move_path") is not null => "rename",
            _ => "modify"
        };
        string? diff = row.Text("diff");
        if (diff is { Length: > 0 } && kind is "create" or "delete")
        {
            var add = kind == "create";
            int lines = diff.AsSpan().Count('\n') + (diff.EndsWith('\n') ? 0 : 1);
            var patch = new StringBuilder(add ? $"@@ -0,0 +1,{lines} @@\n" : $"@@ -1,{lines} +0,0 @@\n");
            for (int at = 0; at < diff.Length;)
            {
                int end = diff.IndexOf('\n', at);
                end = end < 0 ? diff.Length : end + 1;
                patch.Append(add ? '+' : '-').Append(diff.AsSpan(at, end - at));
                at = end;
            }
            if (!diff.EndsWith('\n')) patch.Append("\n\\ No newline at end of file\n");
            diff = patch.ToString();
        }
        return new JsonObject { ["path"] = row.Text("path"), ["diff"] = diff, ["kind"] = kind };
    }

    internal static string ShellScript(string command)
    {
        try
        {
            if (HarnessCommand.SplitArguments(command) is [var shell, "-lc", var script] &&
                Path.GetFileName(shell) is "bash" or "sh" or "zsh") return script;
        }
        catch (ProtocolException) { }
        return command;
    }

    internal static (string Pending, List<string> Lines) TypedLines(string? pending, string input)
    {
        var entered = new List<string>();
        var row = new StringBuilder(pending);
        foreach (var key in input)
        {
            if (key is '\r' or '\n')
            {
                if (row.ToString().Trim() is { Length: > 0 } line) entered.Add(line);
                row.Clear();
            }
            else if (key == '\x03') row.Clear();
            else if (key is '\b' or '\x7f')
            {
                if (row.Length > 0 && char.IsLowSurrogate(row[^1])) row.Length--;
                if (row.Length > 0) row.Length--;
            }
            else row.Append(key);
        }
        return (row.ToString(), entered);
    }
}
