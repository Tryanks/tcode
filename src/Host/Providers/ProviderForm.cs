using System.Globalization;
using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed class ProviderForm
{
    private sealed record Field(string Name, string Type, bool Required, Dictionary<string, string> Options,
        FormConstraints? Constraints = null);
    private readonly bool typed;
    private readonly List<Field> fields = [];
    internal JsonArray Questions { get; } = [];

    internal static ProviderForm ForAcp(JsonObject parameters, string agent) => new(parameters, true, agent);

    internal ProviderForm(JsonObject parameters, bool typed) : this(parameters, typed, null) { }

    private ProviderForm(JsonObject parameters, bool typed, string? agent)
    {
        this.typed = typed;
        var server = agent ?? (typed ? parameters.Trimmed("serverName") ?? "MCP" : parameters.Text("mcp_server_name") ?? "");
        var message = parameters.Text("message") ?? "";
        var mode = parameters.Text("mode");
        if (mode == "url" && typed && agent is null)
        {
            fields.Add(new Field("url", "url", false, []));
            Questions.Add(ProviderContent.Question("url", message + "\n\n" + parameters.Text("url"), server + ": open link",
                new JsonArray("I've opened the link", "Cancel")));
            return;
        }
        var schema = parameters.Object(typed ? "requestedSchema" : "requested_schema");
        if (mode is not (null or "form") || schema.Object("properties") is not { Count: > 0 } properties)
            throw new NotSupportedException($"The MCP server {server} requested an unsupported form. {message}");
        var required = schema.Strings("required").ToHashSet();
        if (agent != null && (schema.Text("type") is not (null or "object") || !required.IsSubsetOf(properties.Select(p => p.Key))))
            throw new NotSupportedException("The agent requested an invalid form.");
        IEnumerable<string> names = !typed && parameters["property_order"] is JsonArray
            ? parameters.Strings("property_order") : properties.Select(pair => pair.Key);
        foreach (var name in names)
        {
            if (properties[name] is not JsonObject property || ParseField(name, property, required.Contains(name)) is not { } field)
            {
                if (typed && agent is null) continue;
                throw new NotSupportedException($"The form field {name} uses an unsupported schema.");
            }
            if (agent != null)
            {
                if (field.Type is "choice" or "array" && field.Options.Count == 0)
                    throw new NotSupportedException($"The form field {name} has no supported choices.");
                field = field with { Constraints = new FormConstraints(property) };
            }
            fields.Add(field);
            var title = (typed ? property.Trimmed("title") : property.Text("title")) ?? name;
            var description = property.Text("description");
            var content = typed ? property.Trimmed("description") ?? parameters.Trimmed("message") ?? name :
                server + ": " + message + (description is null ? "" : "\n\n" + description);
            var initial = typed && agent is null ? null : Default(field, property["default"]);
            var question = ProviderContent.Question(name, content, typed ? server + ": " + title : title,
                StringArray(field.Options.Keys), field.Type == "array", !field.Required, initial);
            var variants = field.Type == "array" ? property.Object("items").Rows("anyOf") : property.Rows("oneOf");
            var hints = new Dictionary<string, string>();
            foreach (var option in variants)
                if (option.Text("title") is { } label && option.Trimmed("description") is { } hint) hints.TryAdd(label, hint);
            foreach (var row in question.Rows("options"))
                if (hints.TryGetValue(row.Required("label"), out var hint)) row["description"] = hint;
            if (agent != null && field.Type == "array" && property["default"] is JsonArray)
                question["selected"] = StringArray(field.Options.Where(pair => property.Strings("default").Contains(pair.Value))
                    .Select(pair => pair.Key));
            Questions.Add(question);
        }
        if (Questions.Count == 0) throw new NotSupportedException($"The MCP server {server} requested a form without supported fields.");
    }

    private Field? ParseField(string name, JsonObject property, bool required)
    {
        var type = property.Text("type");
        if (type is not ("string" or "number" or "integer" or "boolean" or "array")) return null;
        var options = new Dictionary<string, string>();
        if (type == "boolean")
        {
            options.Add(typed ? "Yes" : "true", "true");
            options.Add(typed ? "No" : "false", "false");
        }
        if (type == "array" || type == "string" && (property.ContainsKey("oneOf") || property.ContainsKey("enum")))
        {
            var array = type == "array";
            var values = array ? property.Object("items") : property;
            if (values is null) return null;
            if (values[array ? "anyOf" : "oneOf"] is JsonArray variants)
            {
                foreach (var entry in variants)
                {
                    if (entry.Text("const") is not { } value || entry.Text("title") is not { } title || typed && title.Length == 0)
                    {
                        if (!typed) return null;
                        options.Clear();
                        break;
                    }
                    options.TryAdd(title, value);
                }
            }
            else if (values["enum"] is JsonArray alternatives)
            {
                var labels = array ? [] : values.Strings("enumNames").ToArray();
                if (typed && labels.Length != alternatives.Count) labels = [];
                for (int i = 0; i < alternatives.Count; i++)
                {
                    if (alternatives[i] is not JsonValue entry || !entry.TryGetValue<string>(out var id))
                    {
                        if (typed) continue;
                        return null;
                    }
                    var label = i < labels.Length ? labels[i] : id;
                    if (!typed || label.Length > 0) options.TryAdd(label, id);
                }
            }
            else return null;
            if (!array) type = "choice";
        }
        return new(name, type, required, options);
    }

    private static string? Default(Field field, JsonNode? initial) => (field.Type, initial?.GetValueKind()) switch
    {
        ("choice", JsonValueKind.String) or ("boolean", JsonValueKind.True or JsonValueKind.False) =>
            field.Options.FirstOrDefault(pair => pair.Value == initial.ToString()).Key,
        ("string", JsonValueKind.String) or ("number" or "integer", JsonValueKind.Number)
            => initial.ToString(),
        _ => null
    };

    internal JsonObject Answer(JsonObject answers)
    {
        if (fields.Count == 1 && fields[0].Type == "url")
        {
            bool opened = ProviderContent.Answers(answers["url"]).Any(value => value.Length > 0 && value != "Cancel");
            return new JsonObject { ["action"] = opened ? "accept" : "cancel" };
        }
        if (answers.Count == 0) return new JsonObject { ["action"] = "decline" };
        var content = new JsonObject();
        var invalid = new HashSet<string>();
        foreach (var field in fields)
        {
            var raw = ProviderContent.Answers(answers[field.Name]).ToArray();
            if (raw.FirstOrDefault(value => value.Length > 0) is not { } first)
            {
                if (typed && field.Required) invalid.Add(field.Name);
                continue;
            }
            if (Decode(field, first, raw) is { } decoded && field.Constraints?.Allows(decoded) != false)
                content[field.Name] = decoded;
            else invalid.Add(field.Name);
        }
        if (invalid.Count > 0)
        {
            var labels = new List<string>();
            foreach (var question in Questions.OfType<JsonObject>())
            {
                string id = question.Required("id");
                question["prefill"] = answers.Text(id);
                if (question.Flag("multi_select") && answers[id] is JsonArray choices)
                    question["selected"] = choices.DeepClone();
                if (invalid.Contains(id)) labels.Add(question.Required("header"));
            }
            throw new ProtocolException("invalid_answer", "Check these answers and try again: " + string.Join(", ", labels));
        }
        return new JsonObject { ["action"] = "accept", ["content"] = content };
    }

    private JsonNode? Decode(Field field, string first, string[] raw)
    {
        string? Option(string label) => field.Options.TryGetValue(label, out var value) ? value :
            typed && field.Options.Count > 0 ? null : label;
        switch (field.Type)
        {
            case "integer" when typed:
                return long.TryParse(first, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out var n) ? JsonValue.Create(n) : null;
            case "number" when typed:
                return double.TryParse(first, NumberStyles.Float, CultureInfo.InvariantCulture, out var d) && double.IsFinite(d)
                    ? JsonValue.Create(d) : null;
            case "integer" or "number":
                try
                {
                    var value = JsonNode.Parse(first);
                    if (value?.GetValueKind() == JsonValueKind.Number) return value;
                }
                catch (JsonException) { }
                return first;
            case "boolean" when typed:
                return first.ToLowerInvariant() switch { "yes" or "true" => true, "no" or "false" => false, _ => null };
            case "boolean":
                return first switch { "true" => true, "false" => false, _ => first };
            case "choice": return Option(first);
            case "array":
                var values = new JsonArray();
                foreach (var item in raw)
                {
                    if (typed && item.Length == 0) continue;
                    if (Option(item) is not { } value) return null;
                    values.Add(value);
                }
                return values;
            default: return first;
        }
    }
}
