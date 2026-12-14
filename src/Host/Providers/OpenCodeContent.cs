using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed partial class OpenCodeSession
{
    private static JsonArray FileDiffs(IEnumerable<JsonObject> files)
        => files.Where(file => file.Text("file") is not null).Select(file => new JsonObject
        {
            ["path"] = file.Text("file"), ["diff"] = file.Text("patch"),
            ["kind"] = file.Text("status") switch { "added" => "create", "deleted" => "delete", _ => "modify" }
        }).Copies();

    internal static JsonArray Changes(string name, JsonObject input, string? output, JsonObject? metadata)
    {
        if (metadata?["files"] is JsonArray files) return FileDiffs(files.OfType<JsonObject>());
        var result = new JsonArray();
        if (name == "patch")
        {
            foreach (var line in (input.Text("patchText") ?? "").Split('\n'))
            {
                var parts = line.Split(": ", 2);
                if (parts.Length != 2) continue;
                var kind = parts[0] switch
                {
                    "*** Add File" => "create", "*** Update File" => "modify", "*** Delete File" => "delete",
                    "*** Move to" => "rename", _ => null
                };
                if (kind is null) continue;
                if (kind == "rename")
                {
                    if (result.Count == 0) continue;
                    result.RemoveAt(result.Count - 1);
                }
                result.Add(new JsonObject { ["kind"] = kind, ["path"] = parts[1].Trim() });
            }
        }
        else if (input.Text("path") is { } path)
        {
            var created = name == "write" && output?.StartsWith("Created file", StringComparison.Ordinal) == true;
            var change = new JsonObject { ["path"] = path, ["kind"] = created ? "create" : "modify" };
            if (created && input.Text("content") is { Length: > 0 } content)
                change["diff"] = string.Join('\n', content.TrimEnd('\n').Split('\n').Select(line => "+" + line));
            result.Add(change);
        }
        return result;
    }

    internal static void NormalizeResult(JsonObject item, string name, JsonObject input, JsonObject? metadata)
    {
        var output = item.Text("output");
        var family = item.Object("family");
        switch (name)
        {
            case "read" when input.Text("path") is { } path && output is not null:
                ReadResult(item, output, path);
                break;
            case "grep" when family is not null && output is not null:
                family["glob"] = input.Text("include");
                var matches = new JsonArray();
                string? file = null;
                foreach (var line in output.Split('\n'))
                {
                    if (line.StartsWith("  Line ", StringComparison.Ordinal) && file is not null &&
                        line[7..].Split(": ", 2) is [var number, var text] && long.TryParse(number, out var position))
                        matches.Add(new JsonObject { ["path"] = file, ["line"] = position, ["text"] = text });
                    else if (line.EndsWith(':') && Path.IsPathRooted(line)) file = line[..^1];
                }
                family["hits"] = matches;
                break;
            case "glob" when family is not null && output is not null:
                family["hits"] = output.Split('\n').Where(Path.IsPathRooted).Select(path => new JsonObject { ["path"] = path }).Copies();
                break;
            case "skill" when family is not null:
                family["name"] = metadata.Text("name") ?? input.Text("id") ?? family.Text("name");
                break;
            case "websearch" when family is not null && output is not null:
                var links = new JsonArray();
                foreach (var line in output.Split('\n'))
                {
                    var split = line.LastIndexOf("](", StringComparison.Ordinal);
                    if (line.StartsWith("## [", StringComparison.Ordinal) && split >= 4 && line.EndsWith(')'))
                        links.Add(new JsonObject { ["title"] = line[4..split], ["url"] = line[(split + 2)..^1] });
                }
                family["links"] = links;
                break;
            case "question" when input["questions"] is JsonArray:
                var answers = metadata?["answers"] as JsonArray;
                item["family"] = new JsonObject
                {
                    ["type"] = "question",
                    ["questions"] = input.Rows("questions").Select((question, index) => new JsonObject
                    {
                        ["question"] = question.Text("question") ?? "",
                        ["options"] = ProviderContent.Question("", "", choices: question["options"])["options"]!.DeepClone(),
                        ["answers"] = answers is not null && index < answers.Count ? StringArray(ProviderContent.Answers(answers[index])) : new JsonArray()
                    }).Copies()
                };
                break;
        }
    }

    private static void ReadResult(JsonObject item, string output, string path)
    {
        var rows = output.Split('\n').ToList();
        var header = rows[0];
        rows.RemoveAt(0);
        string? note = null;
        if (rows.Count > 0 && rows[^1].StartsWith("[Output truncated. Continue reading with offset: ", StringComparison.Ordinal))
        {
            note = rows[^1];
            rows.RemoveAt(rows.Count - 1);
        }
        bool directory = header.StartsWith("Read directory ", StringComparison.Ordinal);
        if (!directory && !header.StartsWith("Read file ", StringComparison.Ordinal)) return;
        var delimiter = directory ? ", entries " : ", lines ";
        var index = header.LastIndexOf(delimiter, StringComparison.Ordinal);
        if (index < 0 || header[(index + delimiter.Length)..].Split('-', 2) is not [var first, var last] ||
            !long.TryParse(first, out var start) || !long.TryParse(last, out var end) || end - start + 1 != rows.Count) return;
        if (directory)
        {
            item["family"] = new JsonObject
            {
                ["type"] = "search", ["scope"] = "entries", ["path"] = path,
                ["hits"] = rows.Select(name => new JsonObject { ["path"] = Path.Combine(path, name) }).Copies()
            };
            return;
        }
        for (int i = 0; i < rows.Count; i++)
        {
            var prefix = $"{start + i}: ";
            if (!rows[i].StartsWith(prefix, StringComparison.Ordinal)) return;
            rows[i] = rows[i][prefix.Length..];
        }
        item["family"] = new JsonObject { ["type"] = "read", ["path"] = path, ["first_line"] = start, ["note"] = note };
        item["output"] = string.Join('\n', rows);
    }
}
