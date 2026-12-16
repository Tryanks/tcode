using System.Globalization;
using System.Text;
using System.Text.Json;
using System.Text.Json.Nodes;
using Tcode.Host.Providers;
using ZstdSharp;
using static Tcode.Host.Providers.ProviderJson;

namespace Tcode.Host.Import;

internal sealed record ExternalThread(string Cwd, string Source, string File, string Id, string? Title,
    long LastActive, string? Profile)
{
    internal bool Claude => Id.StartsWith("claude:", StringComparison.Ordinal);
    internal string Name => Source switch
    {
        "claude_code" => "Claude Code", "claude_desktop" => "Claude Desktop",
        "claude_agent_sdk" => "Claude Agent SDK", "t3_code" => "T3 Code",
        "codex_desktop" => "Codex Desktop", "codex_cli" => "Codex CLI",
        _ => throw new InvalidDataException("Unknown history source.")
    };

    internal JsonObject Describe()
    {
        var item = new JsonObject
        {
            ["source"] = Source, ["file"] = File, ["external_id"] = Id, ["title_hint"] = Title,
            ["last_active_ms"] = LastActive
        };
        if (Profile != null) item["profile_id"] = Profile;
        return item;
    }
}

internal sealed record HistoryRoot(string Provider, string? Profile, string Directory);

internal sealed class ExternalHistory(IEnumerable<HistoryRoot> roots, string? desktop, CancellationToken cancel)
{
    internal static readonly StringComparer Paths = OperatingSystem.IsWindows()
        ? StringComparer.OrdinalIgnoreCase : StringComparer.Ordinal;
    private readonly List<string> unreadable = [];
    private readonly Dictionary<string, JsonObject> metadata = new(StringComparer.Ordinal);
    private readonly Dictionary<string, ExternalThread> threads = new(StringComparer.Ordinal);
    private readonly Dictionary<string, Dictionary<string, string>> rollouts = new(Paths);
    internal IReadOnlyDictionary<string, ExternalThread> Threads => threads;

    internal static string Canonical(string path)
    {
        var directory = new DirectoryInfo(path);
        return Path.TrimEndingDirectorySeparator((directory.ResolveLinkTarget(true) ?? directory).FullName);
    }

    internal JsonObject Describe(HashSet<string> known, IEnumerable<string> exclude)
    {
        var excluded = new HashSet<string>(Paths);
        foreach (string root in exclude)
        {
            try { excluded.Add(Canonical(root)); }
            catch (Exception e) when (Problem(e)) { unreadable.Add($"{root}: {e.Message}"); }
        }
        JsonArray dirs = [];
        foreach (var group in threads.Values.Where(t => !known.Contains(t.Id))
            .OrderByDescending(t => t.LastActive).GroupBy(t => t.Cwd, Paths))
        {
            if (!Directory.Exists(group.Key)) continue;
            try
            {
                if (excluded.Contains(Canonical(group.Key))) continue;
                dirs.Add(new JsonObject
                {
                    ["path"] = group.Key, ["last_active_ms"] = group.First().LastActive,
                    ["threads"] = new JsonArray(group.Select(t => (JsonNode)t.Describe()).ToArray())
                });
            }
            catch (Exception e) when (Problem(e)) { unreadable.Add($"{group.Key}: {e.Message}"); }
        }
        return new() { ["dirs"] = dirs, ["unreadable"] = StringArray(unreadable) };
    }

    private static bool Problem(Exception e)
        => e is IOException or UnauthorizedAccessException or ArgumentException or FormatException
            or JsonException or InvalidDataException or ZstdException;

    internal ExternalHistory Scan()
    {
        if (desktop != null)
            Visit(desktop, "local_*.json", recursive: true, file =>
            {
                using var input = File.OpenRead(file);
                if (JsonNode.Parse(input) is JsonObject info && info.Trimmed("cliSessionId") is { } id)
                    metadata[id] = info;
            });
        foreach (var account in roots.DistinctBy(root => (root.Provider, root.Directory)))
        {
            cancel.ThrowIfCancellationRequested();
            if (account.Provider == "claude_code")
            {
                var projects = Path.Combine(account.Directory, "projects");
                if (!Directory.Exists(projects)) continue;
                try
                {
                    foreach (var slug in Directory.EnumerateDirectories(projects))
                    {
                        if ((File.GetAttributes(slug) & FileAttributes.ReparsePoint) != 0) continue;
                        Visit(slug, "*.jsonl", recursive: false, file => ScanClaude(file, account.Profile));
                    }
                }
                catch (Exception e) when (Problem(e)) { unreadable.Add($"{projects}: {e.Message}"); }
            }
            else if (account.Provider == "codex")
            {
                if (!rollouts.TryAdd(account.Directory, new(StringComparer.Ordinal))) continue;
                foreach (string area in new[] { "sessions", "archived_sessions" })
                    Visit(Path.Combine(account.Directory, area), "rollout-*.jsonl*", recursive: true,
                        file => ScanCodex(file, account));
            }
        }
        return this;
    }

    private void Visit(string folder, string pattern, bool recursive, Action<string> read)
    {
        if (!Directory.Exists(folder)) return;
        try
        {
            var options = new EnumerationOptions { AttributesToSkip = FileAttributes.ReparsePoint, IgnoreInaccessible = false };
            foreach (var file in Directory.EnumerateFiles(folder, pattern, options))
            {
                cancel.ThrowIfCancellationRequested();
                try { read(file); }
                catch (Exception e) when (Problem(e)) { unreadable.Add($"{file}: {e.Message}"); }
            }
            if (recursive)
                foreach (var next in Directory.EnumerateDirectories(folder, "*", options))
                    Visit(next, pattern, true, read);
        }
        catch (Exception e) when (Problem(e)) { unreadable.Add($"{folder}: {e.Message}"); }
    }

    internal static Stream Open(string file)
    {
        Stream input = new FileStream(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        try
        {
            return file.EndsWith(".zst", StringComparison.Ordinal) ? new DecompressionStream(input, leaveOpen: false) : input;
        }
        catch { input.Dispose(); throw; }
    }

    internal static long? Time(JsonObject record)
        => DateTimeOffset.TryParse(record.Text("timestamp"), CultureInfo.InvariantCulture, DateTimeStyles.AssumeUniversal, out var time)
           && time >= DateTimeOffset.UnixEpoch ? time.ToUnixTimeMilliseconds() : null;

    internal static long Modified(string file) => new DateTimeOffset(File.GetLastWriteTimeUtc(file)).ToUnixTimeMilliseconds();

    private void ScanClaude(string file, string? profile)
    {
        using var input = File.Open(file, FileMode.Open, FileAccess.Read, FileShare.ReadWrite | FileShare.Delete);
        using var reader = new StreamReader(input, Encoding.UTF8);
        while (reader.ReadLine() is { } line)
        {
            cancel.ThrowIfCancellationRequested();
            var row = ParseObject(line);
            if (row == null) continue;
            if (row.Flag("isSidechain")) return;
            if (row.Trimmed("cwd") is not { } cwd) continue;
            string id = row.Trimmed("sessionId") ?? Path.GetFileNameWithoutExtension(file);
            var info = metadata.GetValueOrDefault(id);
            string source = info != null ? "claude_desktop" : row.Text("entrypoint") switch
            {
                "claude-desktop" => "claude_desktop", "t3-code" => "t3_code",
                "sdk-ts" or "sdk-py" or "sdk-cli" => "claude_agent_sdk", _ => "claude_code"
            };
            var last = info.Number("lastActivityAt") ?? Math.Max(Modified(file), Time(row) ?? 0);
            string key = "claude:" + id;
            threads.TryAdd(key, new(cwd, source, file, key, info.Text("title"), last, profile));
            return;
        }
    }

    internal static (string Time, string Rollout)? Rollout(string file)
    {
        var name = Path.GetFileName(file);
        if (name.EndsWith(".zst", StringComparison.Ordinal)) name = name[..^4];
        if (!name.StartsWith("rollout-", StringComparison.Ordinal) || !name.EndsWith(".jsonl", StringComparison.Ordinal)
            || name.Length <= 34 || name[27] != '-') return null;
        var ids = name[28..^6];
        return (name[8..27], ids[(ids.IndexOf('_') + 1)..]);
    }

    private void ScanCodex(string file, HistoryRoot account)
    {
        if (Rollout(file) is not { } name || file.EndsWith(".zst", StringComparison.Ordinal) && File.Exists(file[..^4])) return;
        rollouts[account.Directory].TryAdd(name.Rollout, file);
        using var input = Open(file);
        using var reader = new StreamReader(input);
        if (reader.ReadLine() is not { } line) return;
        var row = ParseObject(line);
        var header = row.Object("payload");
        if (row == null || row.Text("type") != "session_meta" || header.Trimmed("id") is not { } id ||
            header.Trimmed("cwd") is not { } cwd)
            throw new InvalidDataException("Expected session_meta naming a thread and directory.");
        if (header.Text("originator") == "tcode" || header.Flag("attached_thread")) return;
        string key = "codex:" + id;
        if (threads.TryGetValue(key, out var kept) && Rollout(kept.File) is { } old &&
            (string.CompareOrdinal(old.Time, name.Time) is > 0 ||
            old.Time == name.Time && string.CompareOrdinal(old.Rollout, name.Rollout) >= 0)) return;
        string source = header.Text("originator") == "Codex Desktop" ? "codex_desktop" : "codex_cli";
        threads[key] = new(cwd, source, file, key, null, Math.Max(Modified(file), Time(row) ?? 0), account.Profile);
    }

    internal string Parent(string file, string id)
    {
        foreach (var account in rollouts.Values)
            if (Rollout(file) is { } name && account.GetValueOrDefault(name.Rollout) == file &&
                account.TryGetValue(id, out var parent))
                return parent;
        throw new InvalidDataException($"Could not find parent rollout {id} for {file}.");
    }
}
