using System.Text.Json;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed record McpTool(string Name, string Description, JsonObject Input, bool OnMachine = false)
{
    public JsonObject Definition()
        => new() { ["name"] = Name, ["description"] = Description, ["inputSchema"] = Input.DeepClone() };

    public McpTool WithMachine()
    {
        if (!OnMachine) return this;
        var schema = (JsonObject)Input.DeepClone();
        schema["properties"]!["machine"] = new JsonObject
        {
            ["type"] = "string",
            ["description"] = "Target machine id from list_machines. Omit it for this machine."
        };
        return this with { Input = schema };
    }

    public void Validate(JsonObject args)
    {
        if (McpInput.Check(Input, args, "arguments") is string error)
            throw new ProtocolException("invalid_argument", error);
    }
}

internal static class McpInput
{
    internal readonly record struct Field(string Key, JsonObject Schema, bool Required);
    public static Field Need(string name, JsonObject type, string? help = null)
        => MakeField(name, type, true, help);
    public static Field May(string name, JsonObject type, string? help = null)
        => MakeField(name, type, false, help);

    private static Field MakeField(string name, JsonObject type, bool required, string? help)
    {
        if (help is not null) type["description"] = help;
        return new(name, type, required);
    }

    public static JsonObject Word => new() { ["type"] = "string" };
    public static JsonObject Toggle => new() { ["type"] = "boolean" };
    public static JsonObject Whole => new() { ["type"] = "integer", ["minimum"] = 0 };
    public static JsonObject Numeric => new() { ["type"] = "number" };
    public static JsonObject Map => new() { ["type"] = "object" };
    public static JsonObject Anything => new();
    public static JsonObject Choices(params string[] names)
        => new() { ["type"] = "string", ["enum"] = TextList(names) };
    public static JsonObject Either(params JsonObject[] types) => new() { ["oneOf"] = List(types) };
    public static JsonObject Sequence(JsonObject items) => new() { ["type"] = "array", ["items"] = items };
    public static JsonObject VariantOf(string name, params Field[] fields) => Parameters(Need(name, Parameters(fields)));

    public static JsonObject Parameters(params Field[] fields)
    {
        var properties = new JsonObject();
        var required = new JsonArray();
        foreach (var (name, schema, mandatory) in fields)
        {
            properties.Add(name, schema);
            if (mandatory) required.Add(name);
        }
        var parameters = new JsonObject
        {
            ["type"] = "object", ["properties"] = properties, ["additionalProperties"] = false
        };
        if (required.Count > 0) parameters["required"] = required;
        return parameters;
    }

    public static string? Check(JsonObject schema, JsonNode? value, string path)
    {
        if (schema["oneOf"] is JsonArray options)
            return options.OfType<JsonObject>().Any(option => Check(option, value, path) is null)
                ? null : $"Unsupported choice for {path}.";
        switch (Text(schema["type"]))
        {
            case "object":
                if (value is not JsonObject obj) return $"{path} must be an object.";
                if (schema["properties"] is not JsonObject properties) break;
                foreach (var name in Strings(schema["required"]))
                    if (obj[name] is null) return $"Missing {path}.{name}.";
                foreach (var (key, child) in obj)
                {
                    if (properties[key] is not JsonObject field) return $"Unknown field {path}.{key}.";
                    if (child is not null && Check(field, child, $"{path}.{key}") is string error) return error;
                }
                break;
            case "array":
                if (value is not JsonArray list) return $"{path} must be an array.";
                for (var i = 0; i < list.Count; i++)
                    if (Check(schema["items"]!.AsObject(), list[i], $"{path}[{i}]") is string error) return error;
                break;
            case "string":
                if (Text(value) is not string text) return $"{path} must be a string.";
                if (schema["enum"] is JsonArray names && !Strings(names).Contains(text))
                    return $"{path} must be one of {string.Join(", ", Strings(names))}.";
                break;
            case "integer":
                if (value?.GetValueKind() != JsonValueKind.Number || Number(value, -1) < 0)
                    return $"{path} must be a nonnegative integer.";
                break;
            case "number":
                if (value?.GetValueKind() != JsonValueKind.Number) return $"{path} must be a number.";
                break;
            case "boolean":
                if (value?.GetValueKind() is not (JsonValueKind.True or JsonValueKind.False))
                    return $"{path} must be a boolean.";
                break;
        }
        return null;
    }
}
