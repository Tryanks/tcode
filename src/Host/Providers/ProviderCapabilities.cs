using System.Text.Json.Nodes;

namespace Tcode.Host;

public static class ProviderCapabilities
{
    public const string PreviewBrowserInstructions = """
    ## tcode preview browser

    You are running inside tcode. The `tcode_preview` MCP server is the embedded preview browser shared with the user. When it exposes `preview_*` tools, prefer those tools for browser navigation, inspection, interaction, screenshots, and recordings.

    For browser work, first call `preview_status`. If no automation-capable preview is attached, call `preview_open` before concluding that the browser is unavailable. Then use `preview_navigate`, `preview_snapshot`, and the focused interaction tools. Prefer snapshot-provided locators over coordinates.

    Do not switch to global browser skills, Chrome, Node REPL browser automation, standalone Playwright, or agent-browser merely because the preview is initially closed or a first call fails. Use an alternative browser system only when the tcode preview tools are absent, the user explicitly requests another browser, or `preview_open` returns an explicit unsupported/unavailable error. A failed tcode preview tool call should be inspected and retried with corrected arguments when the error is actionable.
    """;

    public static IReadOnlyList<string> Native { get; } = Array.AsReadOnly<string>(
        ["claude_code", "codex", "pi", "open_code", "cursor", "grok", "antigravity"]);

    public static string Key(string provider) => provider switch
    {
        "claude_code" => "claude",
        "open_code" => "opencode",
        _ => provider
    };

    public static string Builtin(string provider)
        => provider is "cursor" or "grok" or "antigravity" ? "native:" + provider : Key(provider);

    public static bool Confirms(string provider, string optionId) => provider switch
    {
        "claude_code" => optionId is "permissionMode" or "fastMode" or "reasoningEffort",
        "codex" => optionId is "reasoningEffort" or "serviceTier" or "permissions",
        "open_code" => optionId is "reasoningEffort" or "agent" or "permission_mode",
        "pi" => optionId == "reasoningEffort",
        "grok" => optionId != "permissionMode",
        "cursor" => optionId != "approvalMode",
        "acp" or "antigravity" => true,
        _ => false
    };

    public static bool PushesLive(string provider, string optionId) => provider switch
    {
        "pi" => optionId == "reasoningEffort",
        "open_code" => optionId == "agent",
        "cursor" or "grok" or "antigravity" or "acp" => true,
        _ => false
    };

    public static JsonObject For(string provider)
    {
        if (!Native.Contains(provider) && provider != "acp")
            throw new ProtocolException("unknown_provider", $"Unknown harness {provider}.");
        bool wire = provider is "cursor" or "grok" or "antigravity" or "acp";
        JsonObject? rewind = provider is "acp" or "cursor" ? null : new JsonObject
        {
            ["modes"] = provider switch
            {
                "codex" or "pi" => new JsonArray("conversation"),
                "open_code" => new JsonArray("files_and_conversation", "conversation"),
                _ => new JsonArray("files_and_conversation", "conversation", "files")
            },
            ["first_turn_conversation"] = true,
            ["steer_targets"] = provider == "claude_code",
            ["later_history"] = provider switch
            {
                "pi" => "branch",
                "open_code" => "hidden_until_next_send",
                _ => "truncated"
            },
            ["preview"] = provider switch
            {
                "claude_code" => "files",
                "grok" or "antigravity" => "conflicts",
                _ => "none"
            },
            ["restores_command_edits"] = provider == "open_code"
        };
        return new JsonObject
        {
            ["supports_steering"] = provider is not ("cursor" or "acp"),
            ["supports_fork"] = provider is not ("cursor" or "acp" or "pi"),
            ["fork_at"] = rewind is not null,
            ["rewind"] = rewind,
            ["manual_compaction"] = !wire,
            ["goals"] = provider is "claude_code" or "codex"
                ? new JsonObject { ["pause"] = provider == "codex", ["live"] = provider == "codex" } : null,
            ["per_turn_effort"] = provider is "codex" or "open_code",
            ["options_apply_live"] = wire,
            ["background"] = provider is "pi" or "cursor" or "acp" ? null : new JsonObject
            {
                ["stop"] = provider switch { "codex" => "each_and_all", "claude_code" or "open_code" => "each", _ => "none" },
                ["move_running"] = provider == "claude_code"
            },
            ["live_settings"] = provider is not ("cursor" or "grok"),
            ["mcp_servers"] = true,
            ["mcp_server_instructions"] = provider != "pi",
            ["native_computer_use"] = provider == "codex",
            ["launch_args"] = provider != "codex",
            ["option_descriptors"] = wire ? "wire" : "catalog",
            ["home_path"] = provider is not ("open_code" or "antigravity"),
            ["trust_project_extensions"] = provider == "pi",
            ["plugin_management"] = Plugins(provider),
            ["instruction_channel"] = provider switch
            {
                "codex" => "developer_context",
                "cursor" or "grok" or "acp" => "per_prompt_user_block",
                _ => "session_append"
            },
            ["account_login"] = provider is "claude_code" or "codex" or "antigravity",
            ["session_transfer"] = provider == "claude_code",
            ["session_move"] = provider is "codex" or "open_code",
            ["relayed_history"] = provider == "antigravity"
        };
    }

    internal static JsonObject Plugins(string provider) => new()
    {
        ["actions"] = provider switch
        {
            "claude_code" => new JsonArray("install", "uninstall", "enable", "disable", "update"),
            "pi" or "open_code" or "grok" => new JsonArray("install", "uninstall", "update"),
            "codex" or "antigravity" => new JsonArray("install", "uninstall", "enable", "disable"),
            _ => new JsonArray()
        },
        ["marketplaces"] = provider is "claude_code" or "codex" or "grok",
        ["scopes"] = provider switch
        {
            "claude_code" => new JsonArray("user", "project", "local"),
            "pi" => new JsonArray("user", "project"),
            "acp" or "cursor" => new JsonArray(),
            _ => new JsonArray("user")
        },
        ["source_install"] = provider is "antigravity" or "pi" or "open_code",
        ["unmanaged"] = provider == "cursor" ? "editor_only" : null
    };

    public static JsonObject? Permission(string provider) => provider switch
    {
        "claude_code" => PermissionOptions("permissionMode", "live", "default", "auto", "bypassPermissions",
            ("default", "Manual", "Ask before edits, commands that change state and network access.", "manual"),
            ("acceptEdits", "Accept edits", "Allow reads, file edits and common filesystem commands.", "manual"),
            ("auto", "Auto", "Review actions with the Claude Code safety classifier when supported.", "reviewed"),
            ("dontAsk", "Don't ask", "Deny operations that would require approval.", "reviewed"),
            ("bypassPermissions", "Bypass permissions", "Skip prompts while honoring protected paths and deny rules.", "unrestricted")),
        "codex" => PermissionOptions("permissions", "next_turn", "ask", "auto_review", "full_access",
            ("ask", "Ask for approval", "Ask before going outside the workspace sandbox.", "manual"),
            ("auto_review", "Approve for me", "Let the Codex reviewer assess sandbox exceptions.", "reviewed"),
            ("read_only", "Read Only", "Ask before editing files or using the network.", "manual"),
            ("full_access", "Full Access", "Run without sandbox or approval prompts.", "unrestricted")),
        "grok" => PermissionOptions("permissionMode", "restart", "default", "auto", "bypassPermissions",
            ("default", "Ask", "Ask before edits and commands.", "manual"),
            ("acceptEdits", "Accept edits", "Accept edits and ask before commands.", "manual"),
            ("auto", "Auto", "Review routine actions with a safety classifier.", "reviewed"),
            ("bypassPermissions", "Always approve", "Allow tool calls unless a deny rule applies.", "unrestricted"),
            ("dontAsk", "Don't ask", "Deny actions that require approval.", "reviewed")),
        "cursor" => PermissionOptions("approvalMode", "restart", "unrestricted", "unrestricted", "unrestricted",
            ("unrestricted", "Run everything", "Run every tool call without asking.", "unrestricted")),
        "open_code" => PermissionOptions("permission_mode", "live", "normal", "auto", "auto",
            ("normal", "Normal", "Use the configured OpenCode permission rules.", "manual"),
            ("auto", "Auto-approve", "Approve each ask once. Explicit deny rules still apply.", "unrestricted")),
        "antigravity" => PermissionOptions("mode", "live", "default", "auto", "full-access",
            ("default", "Default", "Apply your permission settings for edits and commands.", "manual"),
            ("accept-edits", "Accept edits", "Allow workspace edits.", "manual"),
            ("auto", "Auto", "Ask before irreversible actions.", "reviewed"),
            ("plan", "Plan", "Plan before executing the task.", "manual"),
            ("full-access", "Full access", "Approve all tool permission requests.", "unrestricted")),
        _ => null
    };

    private static JsonObject PermissionOptions(string id, string timing, string initial, string recommended,
        string permissive, params (string Value, string Label, string Description, string Class)[] values)
    {
        var options = new JsonArray();
        foreach (var (value, label, description, classification) in values)
        {
            var choice = new JsonObject
            {
                ["value"] = value, ["label"] = label, ["description"] = description, ["approval"] = classification
            };
            if (value == "full-access") choice["apply"] = "restart";
            options.Add(choice);
        }
        return new JsonObject
        {
            ["kind"] = "select", ["id"] = id, ["label"] = "Permissions", ["options"] = options,
            ["default_value"] = initial, ["role"] = "permission", ["apply"] = timing,
            ["recommended"] = recommended, ["permissive"] = permissive
        };
    }
}
