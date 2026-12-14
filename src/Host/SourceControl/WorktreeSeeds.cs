using System.Text;
using System.Text.Json.Nodes;
using System.Text.RegularExpressions;

namespace Tcode.Host;

internal sealed class WorktreeSeeds(string source)
{
    private readonly List<string> skipped = [];
    private readonly List<string> paths = [];
    internal IReadOnlyList<string> Paths => paths;
    private readonly List<(Regex Expression, bool Include)> rules = [];

    internal static async Task<WorktreeSeeds?> ReadAsync(GitProcess git)
    {
        var manifest = Path.Combine(git.Directory, ".worktreeinclude");
        if (!File.Exists(manifest)) return null;
        WorkspaceAccess.RequireUnder(git.Directory, manifest);
        var result = new WorktreeSeeds(git.Directory);
        foreach (var line in await File.ReadAllLinesAsync(manifest, git.Cancel)) result.AddPattern(line);
        if (result.rules.Count == 0) return result;
        var listing = await git.ReadAsync("ls-files", "--others", "--ignored", "--exclude-standard", "-z");
        foreach (var path in listing.Split('\0', StringSplitOptions.RemoveEmptyEntries))
        {
            git.Cancel.ThrowIfCancellationRequested();
            for (int i = result.rules.Count - 1; i >= 0; i--)
            {
                var (expression, include) = result.rules[i];
                if (!expression.IsMatch(path)) continue;
                if (include && !path.EndsWith('/')) result.paths.Add(path);
                break;
            }
        }
        return result;
    }

    private void AddPattern(string line)
    {
        while (line.EndsWith(' ') && !line.EndsWith(@"\ ", StringComparison.Ordinal)) line = line[..^1];
        if (line.Length == 0 || line.StartsWith('#')) return;
        bool include = !line.StartsWith('!');
        var text = include ? line : line[1..];
        bool directory = text.EndsWith('/');
        if (directory) text = text[..^1];
        if (text.Length == 0) return;
        var pattern = new StringBuilder(text.Contains('/') ? @"\A" : @"(?:\A|/)");
        if (text.StartsWith('/')) text = text[1..];
        for (int p = 0; p < text.Length; ++p)
        {
            if (text[p] == '\\')
            {
                if (++p == text.Length) { skipped.Add(line); return; }
                pattern.Append(Regex.Escape(text[p].ToString()));
            }
            else if (text[p] == '[')
            {
                int end = text.IndexOf(']', p + 1);
                if (end < 0) { skipped.Add(line); return; }
                var group = text[(p + 1)..end];
                if (group.StartsWith('!')) group = "^" + group[1..];
                pattern.Append('[').Append(group.Replace(@"\", @"\\", StringComparison.Ordinal)).Append(']');
                p = end;
            }
            else if (text[p] == '?') pattern.Append("[^/]");
            else if (text[p] != '*') pattern.Append(Regex.Escape(text[p].ToString()));
            else if ((p == 0 || text[p - 1] == '/') && text.AsSpan(p).StartsWith("**/"))
            {
                pattern.Append("(?:.*/)?");
                p += 2;
            }
            else if (p + 2 == text.Length && text[p + 1] == '*' && p > 0 && text[p - 1] == '/')
            {
                pattern.Append(".*");
                p++;
            }
            else pattern.Append("[^/]*");
        }
        pattern.Append(directory ? "/" : @"(?:/|\z)");
        try
        {
            rules.Add((new Regex(pattern.ToString(), RegexOptions.CultureInvariant | RegexOptions.Singleline |
                RegexOptions.NonBacktracking, TimeSpan.FromMilliseconds(150)), include));
        }
        catch (Exception error) when (error is ArgumentException or NotSupportedException) { skipped.Add(line); }
    }

    internal JsonObject CopyTo(string checkout, CancellationToken cancel)
    {
        int copied = 0;
        foreach (var relative in paths)
        {
            cancel.ThrowIfCancellationRequested();
            var from = Path.GetFullPath(relative, source);
            var to = Path.GetFullPath(relative, checkout);
            try
            {
                WorkspaceAccess.RequireUnder(source, from);
                WorkspaceAccess.RequireUnder(checkout, to);
            }
            catch (ProtocolException)
            {
                skipped.Add(relative);
                continue;
            }
            if (File.Exists(to) || Directory.Exists(to) || new FileInfo(from).LinkTarget != null ||
                new FileInfo(to).LinkTarget != null || Directory.Exists(from))
            {
                skipped.Add(relative);
                continue;
            }
            Directory.CreateDirectory(Path.GetDirectoryName(to)!);
            File.Copy(from, to, overwrite: false);
            copied++;
        }
        return new JsonObject
        {
            ["copied_files"] = copied,
            ["skipped"] = new JsonArray(skipped.Select(path => (JsonNode?)path).ToArray())
        };
    }
}
