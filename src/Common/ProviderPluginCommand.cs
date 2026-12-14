using System.Text.Json.Nodes;

namespace Tcode;

internal static class ProviderPluginCommand
{
    internal static string? Preview(string provider, string? binary, string operation, JsonObject fields)
    {
        string? program = string.IsNullOrWhiteSpace(binary) ? provider switch
        {
            "claude_code" => "claude", "open_code" => "opencode", "antigravity" => "agy",
            "codex" or "pi" or "grok" => provider, _ => null
        } : binary;
        if (program is null || Arguments(provider, operation, fields) is not { } arguments) return null;
        return string.Join(' ', arguments.Prepend(program).Select(Quote));
    }

    private static string Quote(string part)
        => part.Length > 0 && part.All(c => char.IsAsciiLetterOrDigit(c) || "_@%+=:,./-".Contains(c))
            ? part : "'" + part.Replace("'", "'\\''") + "'";

    internal static string? EnabledKey(string id) => id.IndexOfAny(['"', '\\']) >= 0 ? null :
        id.Contains('.') ? $"plugins.\"{id}\".enabled" : $"plugins.{id}.enabled";

    internal static string[]? Arguments(string provider, string operation, JsonObject fields, string? accepted = null)
    {
        string? Text(string key) => fields[key] is JsonValue value && value.TryGetValue<string>(out var text) ? text : null;
        bool enabled = fields["enabled"] is JsonValue flag && flag.TryGetValue<bool>(out var state) && state;
        var action = operation switch
        {
            "install_provider_plugin" => "install", "uninstall_provider_plugin" => "uninstall",
            "update_provider_plugin" => "update", "set_provider_plugin_enabled" => enabled ? "enable" : "disable",
            "add_provider_marketplace" => "add", "remove_provider_marketplace" => "remove", _ => null
        };
        if (action is null) return null;
        if (accepted is not null && (accepted.Length == 0 || accepted.StartsWith('-') || accepted.Any(char.IsControl))) return null;
        string? target = Text(action switch { "add" => "source", "remove" => "name", _ => "entry_id" });
        if (action == "add") target = target?.Trim();
        if (string.IsNullOrWhiteSpace(target) || target.StartsWith('-') || target.IndexOfAny(['\0', '\r', '\n']) >= 0) return null;
        if (action is "add" or "remove")
            return provider switch
            {
                "codex" => ["app-server", "marketplace/" + action, target],
                "claude_code" when action == "add" => ["plugin", "marketplace", "add", target, "--scope", "user"],
                "claude_code" or "grok" => ["plugin", "marketplace", action, target],
                _ => null
            };
        var scope = Text("scope");
        if (scope != "user" && (provider, scope) is not (("claude_code", "project" or "local" or "managed") or ("pi", "project"))) return null;
        if (scope == "managed" && action != "update") return null;
        int at = target.LastIndexOf('@');
        var name = at > 0 ? target[..at] : target;
        return provider switch
        {
            "codex" when action is "install" or "uninstall" => ["app-server", "plugin/" + action, target],
            "codex" when action is "enable" or "disable" && EnabledKey(target) is { } key =>
                ["app-server", "config/value/write", $"{key}={(action == "enable" ? "true" : "false")}"],
            "claude_code" when accepted is not null && action is "install" or "update" =>
                ["plugin", action, target, "--scope", scope!, "--json", "--accept-command", accepted],
            "claude_code" => ["plugin", action, target, "--scope", scope!, "--json"],
            "antigravity" when action != "update" => ["plugin", action, action == "install" ? target : name],
            "grok" when action is "install" or "uninstall" or "update" => ["plugin", action, action == "install" ? target : name],
            "open_code" when action is "install" or "uninstall" or "update" =>
                ["plugin", action == "install" ? "add" : action == "uninstall" ? "remove" : "update", target],
            "pi" when action == "update" => scope == "project" ?
                ["update", "--extension", target, "--approve"] : ["update", "--extension", target],
            "pi" when action is "install" or "uninstall" => scope == "project" ?
                [action == "install" ? "install" : "remove", target, "-l", "--approve"] :
                [action == "install" ? "install" : "remove", target],
            _ => null
        };
    }
}
