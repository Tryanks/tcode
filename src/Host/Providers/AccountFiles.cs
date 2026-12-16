using System.Text.Json.Nodes;

namespace Tcode.Host.Providers;

internal static class AccountFiles
{
    internal static bool FileName(string? value) => !string.IsNullOrWhiteSpace(value)
        && value is not ("." or "..") && value.IndexOfAny(['/', '\\', '\0', ':']) < 0
        && value.IndexOfAny(Path.GetInvalidFileNameChars()) < 0 && Path.GetFileName(value) == value;

    internal static void CreatePrivateDirectory(string path)
    {
        if (OperatingSystem.IsWindows()) Directory.CreateDirectory(path);
        else Directory.CreateDirectory(path, UnixFileMode.UserRead | UnixFileMode.UserWrite | UnixFileMode.UserExecute);
    }

    internal static void RemoveManagedDirectory(string root, string name)
    {
        if (!FileName(name)) throw new InvalidDataException("Invalid managed directory name.");
        var directory = new DirectoryInfo(Path.Combine(root, name));
        if (!directory.Exists) return;
        if (directory.Parent?.LinkTarget is not null || directory.LinkTarget is not null)
            throw new IOException("The managed directory is a symbolic link.");
        directory.Delete(true);
    }

    internal static void Seed(string kind, string? source, string home, bool endpoint)
    {
        CreatePrivateDirectory(home);
        if (kind == "claude_code")
        {
            var flags = new JsonObject { ["hasCompletedOnboarding"] = true };
            if (endpoint) flags["bypassPermissionsModeAccepted"] = true;
            File.WriteAllText(Path.Combine(home, ".claude.json"), flags.ToJsonString());
        }
        if (source is null) return;
        string[] files = kind == "codex" ? ["config.toml", "AGENTS.md", "prompts", "skills"] :
            ["CLAUDE.md", "agents", "commands", "skills"];
        foreach (var name in files)
            Copy(Path.Combine(source, name), Path.Combine(home, name), new HashSet<string> { home });
        string config = Path.Combine(source, "settings.json");
        if (kind != "claude_code" || !File.Exists(config)) return;
        var settings = JsonNode.Parse(File.ReadAllText(config))?.AsObject()
            ?? throw new InvalidDataException("Invalid Claude settings.");
        settings.Remove("apiKeyHelper");
        if (settings.Object("env") is { } env)
            foreach (var name in new[] { "ANTHROPIC_API_KEY", "ANTHROPIC_AUTH_TOKEN", "ANTHROPIC_BASE_URL" })
                env.Remove(name);
        File.WriteAllText(Path.Combine(home, "settings.json"), settings.ToJsonString());
    }

    internal static void TransferClaude(string source, string destination, string id)
    {
        if (!FileName(id)) throw new InvalidDataException("Invalid Claude session ID.");
        static string Location(string folder)
        {
            var dir = new DirectoryInfo(folder);
            return Path.TrimEndingDirectorySeparator(dir.Exists ? dir.ResolveLinkTarget(true)?.FullName ?? dir.FullName : dir.FullName);
        }
        if (string.Equals(Location(source), Location(destination),
            OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal)) return;
        var transcript = id + ".jsonl";
        var folder = Directory.EnumerateDirectories(Path.Combine(source, "projects"))
            .FirstOrDefault(dir => File.Exists(Path.Combine(dir, transcript)))
            ?? throw new FileNotFoundException($"Session {id} was not found in the previous Claude profile.");
        var target = Path.Combine(destination, "projects", Path.GetFileName(folder));
        var input = Path.Combine(folder, transcript);
        Copy(Path.Combine(folder, id), Path.Combine(target, id), []);
        foreach (var name in new[] { "file-history", "tasks", "session-env" })
            Copy(Path.Combine(source, name, id), Path.Combine(destination, name, id), []);
        var slugs = File.ReadLines(input).Select(line => ProviderJson.ParseObject(line).Text("slug"))
            .Where(FileName).OfType<string>().ToHashSet(StringComparer.Ordinal);
        CopyRelated("todos", name => name.StartsWith(id + "-agent-", StringComparison.Ordinal) && name.EndsWith(".json", StringComparison.Ordinal));
        CopyRelated("plans", name => name.EndsWith(".md", StringComparison.Ordinal)
            && slugs.Any(slug => name == slug + ".md" || name.StartsWith(slug + "-agent-", StringComparison.Ordinal)));
        CreatePrivateDirectory(target);
        File.Copy(input, Path.Combine(target, transcript), true);

        void CopyRelated(string sub, Func<string, bool> wanted)
        {
            var folder = Path.Combine(source, sub);
            if (!Directory.Exists(folder)) return;
            foreach (var file in Directory.EnumerateFiles(folder))
            {
                if (!wanted(Path.GetFileName(file))) continue;
                CreatePrivateDirectory(Path.Combine(destination, sub));
                File.Copy(file, Path.Combine(destination, sub, Path.GetFileName(file)), true);
            }
        }
    }

    private static void Copy(string source, string destination, HashSet<string> ancestors)
    {
        if (File.Exists(source))
        {
            CreatePrivateDirectory(Path.GetDirectoryName(destination)!);
            File.Copy(source, destination, true);
            return;
        }
        if (!Directory.Exists(source)) return;
        string path = new DirectoryInfo(source).ResolveLinkTarget(true)?.FullName ?? Path.GetFullPath(source);
        if (!ancestors.Add(path)) return;
        CreatePrivateDirectory(destination);
        foreach (var child in Directory.EnumerateFileSystemEntries(path))
            Copy(child, Path.Combine(destination, Path.GetFileName(child)), ancestors);
        ancestors.Remove(path);
    }
}
