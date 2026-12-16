using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    internal readonly record struct OptionState(JsonNode? Running, JsonNode? Pending, bool Unconfirmed)
    {
        internal JsonNode? Shown => Pending ?? Running;

        internal static OptionState From(JsonNode? status, string id)
        {
            JsonNode? Selected(string key) => Elements(status?[key]).FirstOrDefault(option => Field(option, "id") == id)?["value"];
            var running = Selected("provider_option_selections");
            var requested = Selected("provider_option_requested_selections");
            return new(running, JsonNode.DeepEquals(requested, running) ? null : requested,
                Elements(status?["provider_option_unconfirmed"]).Any(item => item.ToString() == id));
        }
    }

    internal sealed record FastMode(string Id, JsonNode Off, JsonNode Fast, JsonNode? Ultra, JsonNode? Default)
    {
        internal int Level(JsonNode? value) => JsonNode.DeepEquals(value ?? Default, Fast) ? 1 :
            Ultra != null && JsonNode.DeepEquals(value ?? Default, Ultra) ? 2 : 0;

        internal JsonNode Next(JsonNode? value) => Level(value) switch
        {
            0 => Fast,
            1 when Ultra != null => Ultra,
            _ => Off
        };

        internal static FastMode? From(JsonNode descriptor)
        {
            if (Field(descriptor, "role") != "speed") return null;
            string id = Field(descriptor, "id");
            var preset = descriptor["default_value"];
            if (Field(descriptor, "kind") == "boolean")
                return new(id, JsonValue.Create(false), JsonValue.Create(true), null, preset);
            var options = Elements(descriptor["options"]).ToArray();
            JsonNode? Speed(string name) => options.FirstOrDefault(o => Field(o, "speed") == name)?["value"];
            var normal = Speed("");
            var fast = Speed("fast");
            if (normal == null || fast == null) return null;
            var ultra = Speed("ultrafast");
            if (preset != null && !JsonNode.DeepEquals(preset, fast) && !JsonNode.DeepEquals(preset, ultra)) normal = preset;
            return new(id, normal, fast, ultra, preset);
        }
    }

    internal static bool AllowedPermission(JsonNode? scope, JsonNode choice) => Field(scope, "type") != "space" ||
        (Field(scope?["content"]?["policy"], "approval") switch
        {
            "any" => true,
            "reviewed_only" => Field(choice, "approval") == "reviewed",
            "no_unrestricted" => Field(choice, "approval") is "manual" or "reviewed",
            _ => false
        });

    internal static bool CanSelectOption(JsonNode? scope, JsonNode descriptor, JsonNode? value)
    {
        if (Field(descriptor, "kind") == "boolean")
            return value is JsonValue boolean && boolean.TryGetValue<bool>(out _);
        var choice = Elements(descriptor["options"]).FirstOrDefault(item => JsonNode.DeepEquals(item["value"], value));
        if (choice != null) return Field(choice, "unavailable").Length == 0 &&
            (Field(descriptor, "role") != "permission" || AllowedPermission(scope, choice));
        if (Field(descriptor, "role") != "context_window") return false;
        if (value == null) return true;
        var min = (ulong?)descriptor["minimum"];
        var max = Elements(descriptor["options"]).Select(item => ParseContextTokens(item["value"])).Max();
        return ParseContextTokens(value) is ulong tokens && !(tokens < min || tokens > max);
    }

    private void SetProviderOption(string key, JsonNode? value)
    {
        if (!ComposerEditable || SessionId.Length == 0) return;
        var descriptor = Elements(SessionStatus?["provider_option_descriptors"]).FirstOrDefault(item => Field(item, "id") == key);
        if (descriptor == null || !CanSelectOption(Scope, descriptor, value)) return;
        Command("set_active_option", new() { ["session_id"] = SessionId, ["id"] = key, ["value"] = value?.DeepClone() });
    }
}
