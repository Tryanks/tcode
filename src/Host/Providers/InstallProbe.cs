using System.Text.Json.Nodes;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Providers;

internal sealed record Installation(string Manager, HarnessCommand? Update = null,
    Func<CancellationToken, Task<string?>>? Latest = null, bool Terminal = false)
{
    private static readonly string[] DisplayVariables =
    [
        "HOME", "USERPROFILE", "PATH", "MISE_DATA_DIR", "MISE_CONFIG_DIR", "MISE_CONFIG_FILE",
        "MISE_GLOBAL_CONFIG_FILE", "MISE_SYSTEM_CONFIG_FILE", "MISE_ENV", "MISE_LOCKED", "XDG_CONFIG_HOME",
        "XDG_DATA_HOME", "VOLTA_HOME", "ASDF_DATA_DIR", "PNPM_HOME", "BUN_INSTALL", "BUN_INSTALL_GLOBAL_DIR",
        "BUN_INSTALL_BIN", "SCOOP", "SCOOP_GLOBAL", "ChocolateyInstall", "NPM_CONFIG_PREFIX", "npm_config_prefix",
        "CLAUDE_CONFIG_DIR"
    ];

    internal static string Quote(string value, bool windows)
    {
        if (windows) return "'" + value.Replace("'", "''") + "'";
        if (value.Length > 0 && value.All(c => char.IsAsciiLetterOrDigit(c) || "_-/.:@=+".Contains(c))) return value;
        return "'" + value.Replace("'", "'\\''") + "'";
    }

    internal string? Display(bool summary)
    {
        if (Update is not { } cmd) return null;
        bool windows = OperatingSystem.IsWindows();
        string Part(string value) => Quote(value, windows);
        string program = summary ? Path.GetFileName(cmd.Program) : cmd.Program;
        var line = string.Join(' ', cmd.Arguments.Prepend(program).Select(Part));
        if (summary) return cmd.Redact(line);
        var assignments = string.Concat(DisplayVariables.Select(name =>
        {
            var value = cmd.Variable(name);
            return value is null || cmd.Secrets.Contains(value) ? "" : windows ?
                $"$env:{name} = {Part(value)}; " : $"{name}={Part(value)} ";
        }));
        return cmd.Redact(windows ? $"Set-Location -LiteralPath {Part(cmd.Cwd)}; {assignments}& {line}" :
            $"cd {Part(cmd.Cwd)} && {assignments}{line}");
    }

    internal static JsonObject Assess(string? installed, string? latest, string? error, Installation? plan)
    {
        var current = HarnessVersion.Parse(installed);
        var next = HarnessVersion.Parse(latest);
        return new JsonObject
        {
            ["installed"] = current?.ToString() ?? installed, ["latest"] = next?.ToString() ?? latest,
            ["update_available"] = current is not null && next is not null && next > current,
            ["latest_error"] = error, ["checking"] = false, ["updating"] = false,
            ["update_command"] = plan?.Display(false), ["update_command_summary"] = plan?.Display(true),
            ["update_requires_terminal"] = plan?.Terminal == true && plan.Update is not null
        };
    }
}

internal sealed partial class InstallProbe
{
    private readonly HarnessCommand environment;
    private readonly Harness harness;
    private readonly string binary;
    private readonly string actual;
    private readonly string? home;
    private readonly string? package;
    private readonly HttpClient http;
    private readonly CancellationToken cancel;

    private InstallProbe(HarnessCommand command, Harness harness, string binary, HttpClient http, CancellationToken cancel)
    {
        this.harness = harness;
        this.binary = binary;
        this.http = http;
        this.cancel = cancel;
        environment = command;
        actual = Canonical(binary) ?? binary;
        home = command.Variable(OperatingSystem.IsWindows() ? "USERPROFILE" : "HOME");
        package = harness.Kind switch
        {
            "claude_code" => "@anthropic-ai/claude-code", "codex" => "@openai/codex",
            "pi" => "@earendil-works/pi-coding-agent", "open_code" => "@opencode/cli",
            "grok" => "@xai-official/grok", _ => null
        };
    }

    internal static Task<Installation?> DetectAsync(HarnessCommand command, Harness harness, HttpClient client, CancellationToken cancel)
        => Task.Run(async () =>
        {
            if (command.Resolve() is not { } binary) return null;
            var probe = new InstallProbe(command, harness, binary, client, cancel);
            return await probe.MiseAsync() ?? await probe.VersionManagerAsync() ?? await probe.SystemAsync() ??
                await probe.BrewAsync() ?? await probe.JavaScriptAsync() ?? probe.Native();
        }, cancel);

    private static string? Canonical(string? path)
    {
        if (string.IsNullOrWhiteSpace(path) || !Path.IsPathFullyQualified(path)) return null;
        try
        {
            var absolute = Path.GetFullPath(path);
            var current = Path.GetPathRoot(absolute)!;
            foreach (var name in absolute[current.Length..].Split(Path.DirectorySeparatorChar, StringSplitOptions.RemoveEmptyEntries))
            {
                current = Path.Combine(current, name);
                FileSystemInfo entry = Directory.Exists(current) ? new DirectoryInfo(current) : new FileInfo(current);
                if (!entry.Exists) return null;
                if (entry.LinkTarget is not null && entry.ResolveLinkTarget(true) is { } target) current = target.FullName;
            }
            return current;
        }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException or ArgumentException) { return null; }
    }

    private static bool Same(string? from, string? to)
        => Canonical(from) is { } first && Canonical(to) is { } second &&
            first.Equals(second, OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal);

    private static bool In(string? path, string? root)
    {
        if (path is null || root is null) return false;
        var relative = Path.GetRelativePath(Canonical(root) ?? root, path);
        return !Path.IsPathRooted(relative) && relative != ".." && !relative.StartsWith(".." + Path.DirectorySeparatorChar, StringComparison.Ordinal);
    }

    private static string? Read(string path)
    {
        try { return File.Exists(path) ? File.ReadAllText(path) : null; }
        catch (Exception e) when (e is IOException or UnauthorizedAccessException) { return null; }
    }

    private HarnessCommand At(string path, params IEnumerable<string> args)
        => environment with { Program = path, Arguments = args.ToList() };

    private HarnessCommand? Find(string program, params IEnumerable<string> args)
        => At(program).Resolve() is { } path ? At(path, args) : null;

    private async Task<string?> OutputAsync(string program, params IEnumerable<string> args)
    {
        cancel.ThrowIfCancellationRequested();
        if (Find(program, args) is not { } query) return null;
        try
        {
            var result = await query.RunAsync(cancel, 12);
            return result.Code == 0 && result.Output.Trim() is { Length: > 0 } text ? text : null;
        }
        catch (Exception e) when (e is IOException or TimeoutException or InvalidOperationException or System.ComponentModel.Win32Exception)
        { return null; }
    }

    private static Exception Unread(string name) => new InvalidDataException($"Could not read a version from {name}.");

    private async Task<string?> FetchVersionAsync(string source, CancellationToken token)
        => ParseObject(await http.GetStringAsync(source, token)).Trimmed("version") ?? throw Unread(source);

    private Installation? Native()
    {
        if (string.IsNullOrEmpty(home)) return null;
        if (harness.Kind == "claude_code" && In(actual, Path.Combine(home, ".local", "share", "claude", "versions")))
        {
            if (environment.Variable("DISABLE_UPDATES") is not (null or "" or "0")) return new("native");
            return new("native", At(binary, "update"), ClaudeRelease(home));
        }
        if (harness.Kind == "open_code" && Same(actual, Path.Combine(home, ".opencode", "bin", "opencode")))
            return new("native", At(binary, "upgrade", "--method", "curl"),
                token => FetchVersionAsync($"https://registry.npmjs.org/{package}/latest", token));
        var agy = OperatingSystem.IsWindows()
            ? Path.Combine(environment.Variable("LOCALAPPDATA") ?? Path.Combine(home, "AppData", "Local"), "agy", "bin", "agy.exe")
            : Path.Combine(home, ".local", "bin", "agy");
        if (harness.Kind == "antigravity" && Same(actual, agy))
        {
            var platform = AcpRegistry.Platform.Replace("-x86_64", "_amd64").Replace("-aarch64", "_arm64");
            return new("native", At(binary, "update"), platform.Contains('-') ? null :
                token => FetchVersionAsync($"https://antigravity-cli-auto-updater-974169037036.us-central1.run.app/manifests/{platform}.json", token));
        }
        return null;
    }

    private Func<CancellationToken, Task<string?>>? ClaudeRelease(string home)
    {
        var config = environment.Variable("CLAUDE_CONFIG_DIR") ?? Path.Combine(home, ".claude");
        var managed = OperatingSystem.IsMacOS() ? "/Library/Application Support/ClaudeCode/managed-settings.json" :
            OperatingSystem.IsWindows() ? Path.Combine(environment.Variable("ProgramFiles") ?? "", "ClaudeCode", "managed-settings.json") :
            "/etc/claude-code/managed-settings.json";
        string channel = "latest";
        Version? maximum = null;
        foreach (var path in new[]
        {
            Path.Combine(config, "settings.json"), Path.Combine(environment.Cwd, ".claude", "settings.json"),
            Path.Combine(environment.Cwd, ".claude", "settings.local.json"), managed
        })
        {
            if (Read(path) is not { } text) continue;
            if (ParseObject(text) is not { } settings) return null;
            if (settings.ContainsKey("autoUpdatesChannel"))
            {
                if (settings.Text("autoUpdatesChannel") is not ("stable" or "latest")) return null;
                channel = settings.Required("autoUpdatesChannel");
            }
            if (settings.ContainsKey("requiredMaximumVersion"))
            {
                maximum = HarnessVersion.Parse(settings.Text("requiredMaximumVersion"));
                if (maximum is null) return null;
            }
        }
        return async token =>
        {
            var address = $"https://downloads.claude.ai/claude-code-releases/{channel}";
            var text = (await http.GetStringAsync(address, token)).Trim();
            var version = HarnessVersion.Parse(text) ?? throw Unread(address);
            return maximum is not null && version > maximum ? null : text;
        };
    }
}
