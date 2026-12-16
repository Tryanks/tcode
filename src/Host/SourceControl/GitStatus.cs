using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed class GitStatus
{
    private readonly SortedDictionary<string, string?> paths = new(StringComparer.Ordinal);
    private readonly Dictionary<string, (int Added, int Deleted)> numbers = new(StringComparer.Ordinal);
    private string? branch;
    private bool detached;
    private bool hasHead;
    private bool upstream;
    private int ahead;
    private int behind;
    private bool origin;
    private string? defaultBranch;
    private string? repository;

    internal bool Dirty => paths.Count > 0;
    internal bool HasUpstream => upstream;
    internal string? Branch => branch;
    internal string? Root { get; private set; }

    internal JsonObject ToJson()
    {
        var files = new JsonArray();
        foreach (var path in paths.Keys)
        {
            var (added, deleted) = numbers.GetValueOrDefault(path);
            files.Add(new JsonObject { ["path"] = path, ["insertions"] = added, ["deletions"] = deleted });
        }
        return new JsonObject
        {
            ["is_repo"] = Root != null, ["has_commits"] = hasHead, ["detached"] = detached, ["branch"] = branch,
            ["is_default_branch"] = branch is not null && branch == defaultBranch, ["has_working_tree_changes"] = Dirty,
            ["has_origin_remote"] = origin, ["has_upstream"] = upstream, ["ahead"] = ahead, ["behind"] = behind,
            ["changed_files"] = files, ["github_repository"] = repository
        };
    }

    internal static async Task<GitStatus> ReadAsync(GitProcess current, ForgeHosts hosts)
    {
        var status = new GitStatus { Root = await current.RootAsync() };
        if (status.Root == null) return status;
        var git = new GitProcess(status.Root, current.Cancel);
        status.Parse(await git.ReadAsync("-c", "status.relativePaths=false", "status", "--porcelain=2",
            "--branch", "--untracked-files=all", "-z"));
        if (status.Dirty)
        {
            status.ParseNumstat(await git.ReadAsync("diff", "--no-ext-diff", "--no-textconv", "--numstat", "-z"));
            status.ParseNumstat(await git.ReadAsync("diff", "--no-ext-diff", "--no-textconv", "--numstat", "-z", "--cached"));
        }
        status.defaultBranch = (await git.OptionalAsync("symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"))
            ?.Split('/', 2).Last();
        var remotes = await hosts.RemotesAsync(git);
        status.origin = remotes.ContainsKey("origin");
        status.repository = (await hosts.RepositoryAsync(git, remotes, githubOnly: true))?.Repository;
        return status;
    }

    internal string[]? Select(string[]? selected)
    {
        if (selected is null) return null;
        if (selected.Length == 0) throw new ProtocolException("no_files", "Choose at least one file.");
        var result = new HashSet<string>(StringComparer.Ordinal);
        foreach (var name in selected)
        {
            if (!paths.TryGetValue(name, out var renamed))
                throw new ProtocolException("git_selection_changed", $"The selected file is no longer in the change list: {name}");
            result.Add(name);
            if (renamed != null) result.Add(renamed);
        }
        return result.Select(path => ":(top,literal)" + path).ToArray();
    }

    private void Parse(string porcelain)
    {
        var lines = porcelain.Split('\0', StringSplitOptions.RemoveEmptyEntries);
        for (var index = 0; index < lines.Length; index++)
        {
            var line = lines[index];
            if (line.StartsWith("# branch.head ", StringComparison.Ordinal))
            {
                var name = line["# branch.head ".Length..];
                detached = name == "(detached)";
                if (!detached) branch = name;
            }
            else if (line.StartsWith("# branch.oid ", StringComparison.Ordinal))
                hasHead = !line.EndsWith("(initial)", StringComparison.Ordinal);
            else if (line.StartsWith("# branch.upstream ", StringComparison.Ordinal)) upstream = true;
            else if (line.StartsWith("# branch.ab ", StringComparison.Ordinal))
            {
                var ab = line["# branch.ab ".Length..].Split(' ');
                if (ab is [var plus, var minus])
                {
                    int.TryParse(plus, CultureInfo.InvariantCulture, out ahead);
                    int.TryParse(minus.TrimStart('-'), CultureInfo.InvariantCulture, out behind);
                }
            }
            else if (line[0] is '?' or '1' or '2' or 'u')
            {
                var fields = line.Split(' ', line[0] switch { '?' => 2, '1' => 9, '2' => 10, _ => 11 });
                var previous = line[0] == '2' && index + 1 < lines.Length ? lines[++index] : null;
                paths[fields[^1]] = fields[1].Contains('R') ? previous : null;
            }
        }
    }

    private void ParseNumstat(string raw)
    {
        var fields = raw.Split('\0', StringSplitOptions.RemoveEmptyEntries);
        for (var i = 0; i < fields.Length; i++)
        {
            if (fields[i].Split('\t', 3) is not [var added, var deleted, var name]) continue;
            if (name.Length == 0 && i + 2 < fields.Length) name = fields[i += 2];
            int.TryParse(added, CultureInfo.InvariantCulture, out var a);
            int.TryParse(deleted, CultureInfo.InvariantCulture, out var d);
            var old = numbers.GetValueOrDefault(name);
            numbers[name] = (a + old.Added, d + old.Deleted);
        }
    }
}
