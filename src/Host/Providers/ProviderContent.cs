using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal static partial class ProviderContent
{
    internal static string? LineDiff(IEnumerable<(string? Old, string? New)> edits)
    {
        var lines = new List<string>();
        foreach (var (before, after) in edits)
        {
            Add(before, "-");
            Add(after, "+");
        }
        return lines.Count > 0 ? string.Join('\n', lines) : null;

        void Add(string? text, string marker)
        {
            if (text is null) return;
            using var reader = new StringReader(text);
            while (reader.ReadLine() is { } line) lines.Add(marker + line);
        }
    }

    internal sealed class Attachment(JsonObject file)
    {
        internal string MediaType { get; } = file.Required("media_type");
        internal string Data { get; } = file.Text("data_base64") ?? "";
        internal string? Source { get; } = file.Text("source_path");
        internal bool Image => MediaType is "image/jpeg" or "image/png" or "image/gif" or "image/webp" or "image/bmp" or "image/tiff";
        internal bool Audio => MediaType.StartsWith("audio/", StringComparison.Ordinal);
        internal bool Pdf => MediaType == "application/pdf";
        internal bool Text => MediaType.StartsWith("text/", StringComparison.Ordinal) || MediaType is
            "application/json" or "application/xml" or "application/javascript" or "application/toml" or "application/yaml" or "image/svg+xml";
        internal string? Contents
        {
            get
            {
                if (!Text) return null;
                try { return field ??= new UTF8Encoding(false, true).GetString(Convert.FromBase64String(Data)); }
                catch (Exception e) when (e is DecoderFallbackException or FormatException) { return null; }
            }
        }
    }

    internal static (string Text, Attachment[] Files) Fold(JsonObject args, Func<Attachment, bool> accepts, Action<string>? warn = null)
    {
        var text = args.Text("text") ?? "";
        var accepted = new List<Attachment>();
        var paths = new List<string>();
        foreach (var row in args.Rows("attachments"))
        {
            var file = new Attachment(row);
            if (accepts(file)) accepted.Add(file);
            else if (file.Source is { } path) paths.Add(path);
            else warn?.Invoke($"The provider cannot accept a {file.MediaType} attachment without a file path. It was left out.");
        }
        if (paths.Count > 0) text = (text.Length == 0 ? "" : text + "\n\n") + string.Join('\n', paths);
        return (text, accepted.ToArray());
    }

    internal static JsonObject Tool(string name, JsonNode? input, JsonNode? result, string status)
    {
        var images = new JsonArray();
        var text = new List<string>();
        if (result is not null) Read(result);
        var content = new JsonObject
        {
            ["kind"] = "tool_call", ["name"] = name, ["input"] = input?.DeepClone(), ["status"] = status,
            ["output"] = result is null ? null : string.Join('\n', text)
        };
        if (images.Count > 0) content["image_reads"] = images;
        var family = Family(name, input);
        if (family is not null) content["family"] = family;
        return content;

        void Read(JsonNode node)
        {
            if (node is JsonArray blocks)
            {
                foreach (var part in blocks.OfType<JsonNode>()) Read(part);
                return;
            }
            if (node is JsonObject wrapper && wrapper["content"] is JsonArray nested)
            {
                Read(nested);
                if (wrapper["structuredContent"] is { } structured)
                {
                    var printed = string.Join('\n', text);
                    bool Matches(string value)
                    {
                        if (string.IsNullOrWhiteSpace(value)) return false;
                        try { return JsonNode.DeepEquals(JsonNode.Parse(value), structured); }
                        catch (JsonException) { return false; }
                    }
                    if (!Matches(printed) && !printed.Split('\n').Any(Matches))
                    {
                        if (printed.Length == 0) text.Clear();
                        text.Add(structured.ToJsonString());
                    }
                }
                return;
            }
            if (node is JsonObject block)
            {
                if (ImageBlock(block) is { } image) { images.Add(image); return; }
                if (block.Text("type") is null or "text" or "input_text" or "inputText" or "output_text" &&
                    block.Text("text") is { } body) { text.Add(body); return; }
            }
            text.Add(node is JsonValue literal && literal.TryGetValue<string>(out var value) ? value : node.ToJsonString());
        }
    }

    private static JsonObject? Family(string name, JsonNode? input)
    {
        var path = input.Text("file_path") ?? input.Text("path") ?? input.Text("filePath");
        return name.ToLowerInvariant() switch
        {
            "read" or "read_file" or "view_file" when path is not null =>
                new JsonObject { ["type"] = "read", ["path"] = path },
            "grep" or "glob" or "find" or "search" or "list" or "ls" => new JsonObject
            {
                ["type"] = "search", ["path"] = path, ["pattern"] = input.Text("pattern") ?? input.Text("query"),
                ["glob"] = input.Text("glob"),
                ["scope"] = name.ToLowerInvariant() switch { "glob" or "find" => "files", "list" or "ls" => "entries", _ => "content" }
            },
            "websearch" or "web_search" => new JsonObject { ["type"] = "web_search", ["query"] = input.Text("query") ?? "" },
            "webfetch" or "web_fetch" => new JsonObject { ["type"] = "fetch", ["url"] = input.Text("url") ?? "", ["prompt"] = input.Text("prompt") },
            "skill" => new JsonObject { ["type"] = "skill", ["name"] = input.Text("skill") ?? input.Text("name") ?? "" },
            "toolsearch" => new JsonObject { ["type"] = "load_tools", ["query"] = input.Text("query") ?? "" },
            _ => null
        };
    }

    internal static (JsonArray Changes, List<string> Unread) Diff(string diff)
    {
        var changes = new JsonArray();
        var unread = new List<string>();
        for (int at = 0; at < diff.Length;)
        {
            int next = diff.IndexOf("\ndiff --git ", at, StringComparison.Ordinal);
            if (next < 0) next = diff.Length;
            else next++;
            string part = diff[at..next];
            at = next;
            if (string.IsNullOrWhiteSpace(part)) continue;
            const string header = "diff --git a/";
            if (!part.StartsWith(header, StringComparison.Ordinal)) { unread.Add(part); continue; }
            string? before = null, after = null;
            bool create = false, delete = false;
            foreach (var line in part.AsSpan().EnumerateLines())
            {
                if (line.StartsWith("@@ ")) break;
                if (line.StartsWith("rename from ")) before = line[12..].ToString();
                else if (line.StartsWith("rename to ")) after = line[10..].ToString();
                else if (line.StartsWith("--- a/")) before ??= line[6..].TrimEnd('\t').ToString();
                else if (line.StartsWith("+++ b/")) after ??= line[6..].TrimEnd('\t').ToString();
                else if (line.StartsWith("new file mode ") || line.SequenceEqual("--- /dev/null")) create = true;
                else if (line.StartsWith("deleted file mode ") || line.SequenceEqual("+++ /dev/null")) delete = true;
            }
            int end = part.IndexOf('\n');
            var title = part.AsSpan(header.Length, (end < 0 ? part.Length : end) - header.Length).TrimEnd('\r');
            int split = title.LastIndexOf(" b/");
            if (split >= 0)
            {
                before ??= title[..split].ToString();
                after ??= title[(split + 3)..].ToString();
            }
            string kind = create ? "create" : delete ? "delete" : before == after ? "modify" : "rename";
            var path = kind == "delete" ? before : after ?? before;
            if (string.IsNullOrEmpty(path)) { unread.Add(part); continue; }
            changes.Add(new JsonObject { ["path"] = path, ["kind"] = kind, ["diff"] = part });
        }
        return (changes, unread);
    }

    internal static JsonObject Question(string id, string prompt, string header = "", JsonNode? choices = null,
        bool multiple = false, bool optional = false, string? prefill = null)
    {
        var options = new JsonArray();
        if (choices is JsonArray list)
            foreach (var choice in list)
            {
                string? label = choice is JsonValue ? choice.ToString() : choice.Text("label") ?? choice.Text("title") ?? choice.Text("value");
                if (!string.IsNullOrWhiteSpace(label)) options.Add(new JsonObject
                {
                    ["label"] = label, ["description"] = choice.Text("description") ?? ""
                });
            }
        return new JsonObject
        {
            ["id"] = id, ["question"] = prompt, ["header"] = header, ["options"] = options, ["multi_select"] = multiple,
            ["optional"] = optional, ["prefill"] = prefill
        };
    }

    internal static IEnumerable<string> Answers(JsonNode? answer)
    {
        if (answer is JsonArray list) return list.OfType<JsonValue>().Select(item => item.ToString());
        if (answer is JsonObject obj) return obj.Strings("answers");
        return answer is null ? [] : [answer.ToString()];
    }

    internal static JsonArray Steps(JsonNode? fields, string key)
        => fields.Rows(key).Select(step => new JsonObject
        {
            ["step"] = step.Text("step") ?? step.Text("content") ?? step.Text("description") ?? step.Text("title") ?? "",
            ["status"] = step.Text("status") switch
            {
                "completed" or "done" => "completed", "in_progress" or "inProgress" or "active" => "inProgress", _ => "pending"
            }
        }).Copies();

    internal static JsonObject Usage(long? input, long? output, long? cached = null, long? context = null, long? window = null)
        => new()
        {
            ["freshness"] = "current", ["input_tokens"] = input, ["output_tokens"] = output,
            ["cached_input_tokens"] = cached, ["used_tokens"] = context ?? input + (output ?? 0),
            ["turn_processed_tokens"] = input + (output ?? 0), ["context_window"] = window
        };

    internal static JsonObject ClaudeServers(IEnumerable<McpEndpoint> endpoints)
    {
        var servers = new JsonObject();
        foreach (var server in endpoints)
            servers[server.Name] = new JsonObject
            {
                ["type"] = "http", ["url"] = server.Url.AbsoluteUri, ["headers"] = new JsonObject { ["Authorization"] = "Bearer " + server.Bearer }
            };
        return new JsonObject { ["mcpServers"] = servers };
    }
}

internal sealed class ProviderForm
{
    private sealed record Field(string Name, string Type, bool Required, Dictionary<string, string> Options);
    private readonly List<Field> fields = [];
    internal JsonArray Questions { get; } = [];

    internal ProviderForm(JsonObject parameters, bool codex)
    {
        string server = parameters.Text(codex ? "serverName" : "mcp_server_name") ?? "MCP";
        var message = parameters.Text("message") ?? "";
        if (parameters.Text("mode") == "url")
        {
            fields.Add(new Field("url", "url", true, []));
            Questions.Add(ProviderContent.Question("url", message + "\n\n" + parameters.Text("url"), server,
                new JsonArray("I've opened the link", "Cancel")));
            return;
        }
        var schema = parameters.Object(codex ? "requestedSchema" : "requested_schema");
        var required = schema.Strings("required").ToHashSet();
        foreach (var (name, value) in schema.Object("properties") ?? new JsonObject())
        {
            if (value is not JsonObject property || property.Text("type") is not { } type) continue;
            var options = new Dictionary<string, string>();
            if (type == "boolean")
            {
                options.Add(codex ? "Yes" : "true", "true");
                options.Add(codex ? "No" : "false", "false");
            }
            var values = type == "array" ? property.Object("items") : property;
            foreach (var entry in values.Rows(type == "array" ? "anyOf" : "oneOf"))
                if (entry.Text("const") is { } id) options[entry.Text("title") ?? id] = id;
            var labels = values.Strings("enumNames").ToArray();
            int index = 0;
            foreach (var choice in values.Strings("enum"))
                options[index < labels.Length ? labels[index++] : choice] = choice;
            if (type is not ("string" or "number" or "integer" or "boolean" or "array") || type == "array" && options.Count == 0)
                throw new NotSupportedException($"The form field {name} uses an unsupported schema.");
            var field = new Field(name, type, required.Contains(name), options);
            fields.Add(field);
            var title = property.Text("title") ?? name;
            var description = property.Text("description");
            var content = codex ? description ?? message : server + ": " + message + (description is null ? "" : "\n\n" + description);
            var initial = codex ? null : property["default"]?.ToString();
            if (initial is not null) initial = options.FirstOrDefault(pair => pair.Value == initial).Key ?? initial;
            Questions.Add(ProviderContent.Question(name, content, codex ? server + ": " + title : title,
                StringArray(options.Keys), type == "array", !field.Required, initial));
        }
    }

    internal JsonObject Answer(JsonObject answers)
    {
        var result = new JsonObject();
        foreach (var field in fields)
        {
            var input = ProviderContent.Answers(answers[field.Name]).ToArray();
            if (input.Length == 0 || input.All(string.IsNullOrWhiteSpace))
            {
                if (field.Required) return new JsonObject { ["action"] = "decline" };
                continue;
            }
            if (field.Type == "url") return new JsonObject { ["action"] = input[0] == "I've opened the link" ? "accept" : "cancel" };
            if (field.Options.Count != 0 && input.Any(label => !field.Options.ContainsKey(label)))
                throw new ProtocolException("invalid_answer", $"Select one of the offered choices for {field.Name}.");
            var selected = input.Select(label => field.Options.GetValueOrDefault(label, label)).ToArray();
            result[field.Name] = field.Type switch
            {
                "integer" => long.Parse(selected[0], CultureInfo.InvariantCulture),
                "number" => double.Parse(selected[0], CultureInfo.InvariantCulture),
                "boolean" => bool.Parse(selected[0]),
                "array" => StringArray(selected),
                _ => selected[0]
            };
        }
        return new JsonObject { ["action"] = "accept", ["content"] = result };
    }
}
