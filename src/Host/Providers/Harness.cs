using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed record Harness(string Kind, string Name, string? Program, string? ConfigKey = null,
    string? DefaultHome = null, string? MinimumVersion = null, string? Install = null, string? SignIn = null,
    string? Doctor = null, bool NativeMcp = false)
{
    internal static Harness Get(string kind) => kind switch
    {
        "claude_code" => new(kind, "Claude Code", "claude", "CLAUDE_CONFIG_DIR", "~/.claude", "2.1.318",
            OperatingSystem.IsWindows() ? "irm https://claude.ai/install.ps1 | iex" : "curl -fsSL https://claude.ai/install.sh | bash",
            "claude auth login", "claude doctor", true),
        "codex" => new(kind, "Codex", "codex", "CODEX_HOME", "~/.codex", "0.148.0",
            "npm install -g @openai/codex", "codex login", "codex doctor", true),
        "pi" => new(kind, "pi", "pi", "PI_CODING_AGENT_DIR", "~/.pi/agent", "1.2.0",
            "npm install -g @earendil-works/pi-coding-agent", NativeMcp: true),
        "open_code" => new(kind, "OpenCode", "opencode", MinimumVersion: "2.0.6",
            Install: OperatingSystem.IsWindows() ? "npm install -g @opencode/cli" : "curl -fsSL https://opencode.ai/v2/install | bash",
            SignIn: "opencode auth login", NativeMcp: true),
        "cursor" => new(kind, "Cursor", "cursor-agent", "CURSOR_CONFIG_DIR", "~/.cursor",
            Install: OperatingSystem.IsWindows() ? "irm 'https://cursor.com/install?win32=true' | iex" : "curl https://cursor.com/install -fsS | bash",
            SignIn: "cursor-agent login"),
        "grok" => new(kind, "Grok", "grok", "GROK_HOME", "~/.grok", Install: "npm install -g @xai-official/grok", SignIn: "grok login"),
        "antigravity" => new(kind, "Antigravity", "agy", MinimumVersion: "1.5.0",
            Install: OperatingSystem.IsWindows() ? "irm https://antigravity.google/cli/install.ps1 | iex" : "curl -fsSL https://antigravity.google/cli/install.sh | bash",
            SignIn: "agy acp --login", NativeMcp: true),
        "acp" => new(kind, "ACP", null),
        _ => throw new ProtocolException("unknown_provider", $"Unknown harness {kind}.")
    };

    internal string Id => ProviderCapabilities.Builtin(Kind);
    internal string Key => ProviderCapabilities.Key(Kind);
    internal string? NpmPackage => Kind switch
    {
        "claude_code" => "@anthropic-ai/claude-code", "codex" => "@openai/codex",
        "pi" => "@earendil-works/pi-coding-agent", "open_code" => "@opencode/cli",
        "grok" => "@xai-official/grok", _ => null
    };
    internal string? ApiKey => Kind switch
    {
        "claude_code" => "ANTHROPIC_API_KEY", "codex" => "OPENAI_API_KEY", "antigravity" => "GEMINI_API_KEY", _ => null
    };

    internal string? EndpointVariable(string field) => (Kind, field) switch
    {
        ("claude_code", "base_url") => "ANTHROPIC_BASE_URL",
        ("codex", "base_url") => "OPENAI_BASE_URL",
        ("claude_code", "model") => "ANTHROPIC_MODEL",
        (_, "key") => ApiKey,
        _ => null
    };

    internal bool AccountAvailable(IEnumerable<JsonObject> rows)
    {
        if (ApiKey is null) return false;
        foreach (var row in rows.GroupBy(v => v.Text("name")).Select(group => group.Last()))
        {
            var value = row.Trimmed("value");
            if (value is null && !row.Flag("sensitive")) continue;
            var key = row.Text("name");
            if (key == ApiKey) return false;
            if (Kind == "codex" && (key == "CODEX_API_KEY" ||
                key == "OPENAI_BASE_URL" && !NativeUrl(value, "https://api.openai.com/v1"))) return false;
            if (Kind == "claude_code" && (key == "ANTHROPIC_AUTH_TOKEN" ||
                key == "ANTHROPIC_BASE_URL" && !NativeUrl(value, "https://api.anthropic.com"))) return false;
            if (value is not ("0" or "false") && (Kind == "antigravity" && key == "AGY_ADC_AUTH"
                || Kind == "claude_code" && key is "CLAUDE_CODE_USE_BEDROCK" or "CLAUDE_CODE_USE_VERTEX" or "CLAUDE_CODE_USE_FOUNDRY")) return false;
        }
        return true;

        static bool NativeUrl(string? url, string expected)
            => string.Equals(url?.TrimEnd('/'), expected, StringComparison.OrdinalIgnoreCase);
    }

    internal JsonObject Description(JsonObject? agent = null, string? latest = null)
    {
        var capabilities = ProviderCapabilities.For(Kind);
        var permission = ProviderCapabilities.Permission(Kind);
        if (permission?["options"] is not JsonArray { Count: > 1 }) permission = null;
        var launch = agent.Object("launch");
        var summary = launch is null ? null : string.Join(' ', new[]
        {
            launch.Text("command") ?? $"npx {launch.Text("package")}"
        }.Concat(launch.Strings("args")));
        return new JsonObject
        {
            ["provider"] = Kind, ["acp_agent_id"] = agent.Text("id"), ["binary_name"] = Program,
            ["launch_summary"] = summary, ["install_command"] = Install, ["doctor_command"] = Doctor,
            ["sign_in_command"] = SignIn, ["config_dir_env"] = ConfigKey, ["default_config_dir"] = DefaultHome,
            ["endpoint"] = ApiKey is null ? null : new JsonObject
            {
                ["base_url_env"] = EndpointVariable("base_url") ?? "", ["field_updates"] = true,
                ["key_env"] = ApiKey, ["model_env"] = EndpointVariable("model"),
                ["profiles"] = Kind == "claude_code",
                ["presets"] = Kind == "claude_code" ? new JsonArray(new JsonObject
                {
                    ["name"] = "Kimi", ["base_url"] = "https://api.kimi.com/coding/", ["model"] = "k3[1m]"
                }) : new JsonArray()
            },
            ["toggles"] = Kind == "pi" ? new JsonArray("trust_project_extensions") : new JsonArray(),
            ["account_login"] = capabilities.Flag("account_login"), ["launch_args"] = capabilities.Flag("launch_args"),
            ["plugins"] = capabilities["plugin_management"]!.DeepClone(), ["home_path"] = capabilities.Flag("home_path"),
            ["mcp_servers"] = capabilities.Flag("mcp_servers"), ["native_computer_use"] = capabilities.Flag("native_computer_use"),
            ["native_mcp_config"] = NativeMcp, ["permission"] = permission, ["registry_update"] = latest
        };
    }
}

internal sealed record HarnessProfile(Harness Harness, string Id, JsonObject Settings, JsonObject Shared, int Revision)
{
    internal string Kind => Harness.Kind;
    internal string Slot => Kind == "acp" ? $"acp:{Id}" : Id;
    internal bool Builtin => Kind != "acp" && Id == Harness.Id;
    internal bool Enabled => Settings.Flag("enabled", true);
    internal bool AccountAvailable => Harness.AccountAvailable(Shared.Rows("shared_env").Concat(Settings.Rows("env")));
    internal bool Endpoint => !Builtin && Settings.Rows("env").Any(row => Kind switch
    {
        "claude_code" => row.Text("name") is "ANTHROPIC_API_KEY" or "ANTHROPIC_AUTH_TOKEN" or "ANTHROPIC_BASE_URL",
        "codex" => row.Text("name") is "OPENAI_API_KEY" or "CODEX_API_KEY" or "OPENAI_BASE_URL",
        "antigravity" => row.Text("name") == "GEMINI_API_KEY",
        _ => false
    });
    internal string? DefaultPermission => Shared.Text("default_permission");

    internal JsonObject Configuration()
    {
        var result = new JsonObject();
        foreach (var field in new[] { "binary_path", "home_path", "launch_args", "env", "launch" })
            result[field] = Settings[field]?.DeepClone();
        result["shared_env"] = Shared["shared_env"]?.DeepClone();
        result["pi_trust_project_extensions"] = Shared.Flag("pi_trust_project_extensions");
        return result;
    }

    internal HarnessCommand Command(JsonObject secrets, string cwd, bool session)
    {
        var launch = Settings.Object("launch");
        var program = Settings.Trimmed("binary_path") ?? Harness.Program;
        var args = new List<string>();
        var env = new Dictionary<string, string>(OperatingSystem.IsWindows() ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal);
        var sensitive = new HashSet<string>();
        if (Kind == "acp")
        {
            if (launch is null) throw new ProtocolException("invalid_agent", "The ACP launch settings are missing.");
            if (launch.Text("kind") == "npx")
            {
                program = "npm";
                args.AddRange(["exec", "--yes", "--", launch.Required("package")]);
            }
            else program = launch.Required("command");
            args.AddRange(launch.Strings("args"));
            AddEnv(launch["env"] as JsonArray, null);
        }
        AddEnv(Shared["shared_env"] as JsonArray, secrets.Object("harness:" + Harness.Key));
        AddEnv(Settings["env"] as JsonArray, secrets.Object(Slot));
        if (Settings.Trimmed("home_path") is { } home && Harness.ConfigKey is { } homeKey)
        {
            env[homeKey] = home;
            if (Kind == "cursor") env["CURSOR_DATA_DIR"] = home;
        }
        if (session && Kind != "codex")
        {
            args.AddRange(HarnessCommand.SplitArguments(Settings.Text("launch_args")));
            if (Kind == "pi" && Shared.Flag("pi_trust_project_extensions")) args.Add("--approve");
        }
        return new(program ?? throw new ProtocolException("missing_cli", "The provider command is missing."), args, env, cwd, sensitive);

        void AddEnv(JsonArray? entries, JsonObject? saved)
        {
            if (entries is null) return;
            foreach (var entry in entries)
            {
                if (entry is JsonArray { Count: 2 } pair && pair[0] is { } key)
                {
                    env[key.GetValue<string>()] = (string?)pair[1] ?? "";
                    continue;
                }
                if (entry.Trimmed("name") is not { } name) continue;
                if (entry.Flag("sensitive"))
                {
                    if (saved.Text(name) is not { } value)
                    {
                        env[name] = "";
                        continue;
                    }
                    env[name] = value;
                    sensitive.Add(value);
                }
                else env[name] = entry.Text("value") ?? "";
            }
        }
    }

    internal string ConfigDirectory(HarnessCommand command)
        => ConfigDirectory(command, Harness.ConfigKey, Harness.DefaultHome ?? "");

    private static string ConfigDirectory(HarnessCommand command, string? key, string fallback)
    {
        if (key != null && command.Variable(key) is { Length: > 0 } path) return Path.GetFullPath(path, command.Cwd);
        string home = command.Variable(OperatingSystem.IsWindows() ? "USERPROFILE" : "HOME")
            ?? Environment.GetFolderPath(Environment.SpecialFolder.UserProfile);
        return Path.GetFullPath(Path.Combine(home, fallback.TrimStart('~', '/')), command.Cwd);
    }

    internal string StateDirectory(HarnessCommand command) => Kind switch
    {
        "open_code" => Path.Combine(ConfigDirectory(command, "XDG_DATA_HOME", ".local/share"), "opencode"),
        "antigravity" => Path.Combine(ConfigDirectory(command), ".gemini", "antigravity-cli"),
        _ => ConfigDirectory(command)
    };

    internal string[] StateDirectories(string cwd)
    {
        var command = Command(new(), cwd, false);
        string directory = StateDirectory(command);
        return Kind == "cursor"
            ? [directory, ConfigDirectory(command, "CURSOR_DATA_DIR", ".cursor")]
            : [directory];
    }
}
