using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode.Host.Providers;

internal sealed partial class PiSession
{
    private readonly Dictionary<string, (string Name, JsonNode? Input)> tools = [];

    private void Tool(JsonObject data, bool done)
    {
        if ((data.Text("toolCallId") ?? data.Text("id")) is not { } id) return;
        var known = tools.GetValueOrDefault(id);
        var name = data.Text("toolName") ?? data.Text("name") ?? known.Name ?? "tool";
        var input = data["args"] ?? data["arguments"] ?? known.Input;
        if (done) tools.Remove(id);
        else tools[id] = (name, input);
        var result = data.Object("result") ?? data.Object("partialResult");
        var status = done ? data.Flag("isError") ? "failed" : "completed" : "in_progress";
        Item(id, ToolContent(name, input, result, status), done);
    }

    internal static JsonObject ToolContent(string name, JsonNode? input, JsonObject? result, string status)
    {
        var item = ToolItem(name, input, result?["content"], status);
        var output = item.Text("output");
        if (name == "bash")
            return CommandItem(input.Text("command") ?? "", output ?? "", status, result.Object("structuredContent").Number("exit_code"));
        if (string.IsNullOrEmpty(output)) item["output"] = null;
        var details = result.Object("details");
        if (name is "edit" or "write")
        {
            var changes = new JsonArray();
            if (input.Text("path") is { } path)
            {
                var diff = name == "write" ? ProviderContent.LineDiff([(null, input.Text("content"))]) : details.Text("patch");
                changes.Add(new JsonObject { ["path"] = path, ["kind"] = name == "write" ? "create" : "modify", ["diff"] = diff });
            }
            return new JsonObject
            {
                ["kind"] = "file_change", ["status"] = status, ["output"] = item["output"]?.DeepClone(), ["changes"] = changes
            };
        }
        if (name == "tool_search" && input.Text("query") is { } query)
        {
            item["family"] = new JsonObject
            {
                ["type"] = "load_tools", ["query"] = query,
                ["tools"] = details?["loaded"] is JsonArray ? ProviderJson.StringArray(details.Strings("loaded")) : null
            };
        }
        if (status != "completed" || item.Object("family") is not { } family) return item;
        if (name == "read" && output?.StartsWith("Read image file [", StringComparison.Ordinal) != true)
        {
            family["first_line"] = Math.Max(1, input.Number("offset") ?? 1);
            bool paged = details?.ContainsKey("truncation") == true || input is JsonObject args && args.ContainsKey("limit");
            if (paged && output is not null && Notice(output) is { } index)
            {
                family["note"] = output[(index + 2)..];
                item["output"] = output[..index];
            }
        }
        if (name is "grep" or "find" or "ls" && !string.IsNullOrEmpty(output))
            family["hits"] = Found(name, input.Text("path"), output);
        return item;
    }

    private static int? Notice(string output)
    {
        int index = output.LastIndexOf("\n\n[", StringComparison.Ordinal);
        return index >= 0 && output.EndsWith(']') && !output.AsSpan(index + 2).Contains('\n') ? index : null;
    }

    private static JsonArray Found(string name, string? directory, string output)
    {
        var text = Notice(output) is { } index ? output[..index] : output;
        if (text.Trim() is "No matches found" or "No files found matching pattern" or "(empty directory)") return [];
        var hits = new JsonArray();
        using var reader = new StringReader(text);
        while (reader.ReadLine() is { } line)
        {
            if (name != "grep")
            {
                hits.Add(new JsonObject { ["path"] = directory is null ? line : Path.Combine(directory, line) });
                continue;
            }
            for (int end = line.IndexOf(": ", StringComparison.Ordinal); end > 0; end = line.IndexOf(": ", end + 2, StringComparison.Ordinal))
            {
                var start = line.LastIndexOf(':', end - 1);
                if (start < 0 || !long.TryParse(line.AsSpan(start + 1, end - start - 1), NumberStyles.None,
                        CultureInfo.InvariantCulture, out var number)) continue;
                var relative = line[..start];
                string path = directory is null ? relative : Path.GetFileName(directory) == relative ? directory : Path.Combine(directory, relative);
                hits.Add(new JsonObject { ["path"] = path, ["line"] = number, ["text"] = line[(end + 2)..] });
                break;
            }
        }
        return hits;
    }
}
