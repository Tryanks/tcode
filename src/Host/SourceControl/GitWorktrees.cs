using System.Security.Cryptography;
using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed record ManagedWorktree(string Path, string Root, string Base, string Branch)
{
    internal JsonObject Info() => new() { ["root_project_path"] = Root, ["base"] = Base, ["branch"] = Branch };
    internal JsonObject Owned()
    {
        var info = Info();
        info["path"] = Path;
        return info;
    }

    internal static ManagedWorktree From(string path, JsonObject info)
        => new(path, info.Required("root_project_path"), info.Required("base"), info.Required("branch"));
}

internal static class GitWorktrees
{
    private sealed record Registration(string Path, string? Branch, bool Locked);

    internal static async Task<bool> ContainsDirectoryAsync(GitProcess git, string cwd)
    {
        try
        {
            if (!Directory.Exists(cwd)) return false;
            var directory = WorkspaceAccess.LocalPath(cwd);
            var prefix = await git.OptionalAsync("rev-parse", "--show-prefix");
            if (prefix == null) return false;
            var worktrees = await RegistrationsAsync(git);
            return worktrees.Where(tree => Directory.Exists(tree.Path)).Any(tree =>
                WorkspaceAccess.Within(Path.Combine(WorkspaceAccess.LocalPath(tree.Path), prefix), directory));
        }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException or ProtocolException)
        {
            return false;
        }
    }

    private static string SafeName(string raw)
    {
        var result = new StringBuilder();
        foreach (var c in raw.EnumerateRunes())
            result.Append(c.IsAscii && (char.IsAsciiLetterOrDigit((char)c.Value) || c.Value == '_') ? (char)c.Value : '-');
        var value = result.ToString().Trim('-');
        return value.Length == 0 ? "worktree" : value;
    }

    internal static async Task<string> LocationAsync(GitProcess git, string worktrees, string name)
    {
        var directory = await git.ReadAsync("rev-parse", "--git-common-dir");
        var common = WorkspaceAccess.RealPath(Path.GetFullPath(directory, git.Directory));
        var shortName = Path.GetFileName(common);
        if (shortName == ".git") shortName = Path.GetFileName(Path.GetDirectoryName(common)) ?? "";
        if (shortName.EndsWith(".git", StringComparison.Ordinal)) shortName = shortName[..^4];
        var digest = SHA256.HashData(Encoding.UTF8.GetBytes(common));
        var readable = SafeName(shortName);
        var bucket = $"{readable[..Math.Min(24, readable.Length)].TrimEnd('-')}-{Convert.ToHexStringLower(digest.AsSpan(0, 4))}";
        var path = Path.Combine(worktrees, bucket, SafeName(name));
        WorkspaceAccess.RequireUnder(worktrees, path);
        return path;
    }

    private static async Task<Registration[]> RegistrationsAsync(GitProcess git)
    {
        var output = await git.ReadAsync("worktree", "list", "--porcelain", "-z");
        var list = new List<Registration>();
        foreach (var row in output.Split("\0\0", StringSplitOptions.RemoveEmptyEntries))
        {
            var fields = row.Split('\0');
            if (!fields[0].StartsWith("worktree ", StringComparison.Ordinal))
                throw new ProtocolException("git_failed", "Git returned an invalid worktree registration.");
            const string branchField = "branch refs/heads/";
            var branch = fields.FirstOrDefault(f => f.StartsWith(branchField, StringComparison.Ordinal))?[branchField.Length..];
            var locked = fields.Any(f => f == "locked" || f.StartsWith("locked ", StringComparison.Ordinal));
            list.Add(new(Path.GetFullPath(fields[0]["worktree ".Length..]), branch, locked));
        }
        return list.ToArray();
    }

    internal static async Task<(ManagedWorktree Tree, JsonObject? Seed)> CreateAsync(
        GitProcess git, string path, string? from, CancellationToken cancel)
    {
        var branch = "tcode/" + Path.GetFileName(path);
        from ??= await git.CurrentBranchAsync() ?? await git.ReadAsync("rev-parse", "HEAD");
        var start = await git.ResolveAsync(from);
        if (Path.Exists(path))
            throw new ProtocolException("worktree_in_use", $"A checkout or directory already exists at {path}.");
        var seeds = await WorktreeSeeds.ReadAsync(git);
        var stale = (await RegistrationsAsync(git)).Skip(1).FirstOrDefault(row => WorkspaceAccess.PathComparer.Equals(row.Path, path));
        if (stale != null) await RemoveAsync(git, path, stale.Branch, force: false);
        var branches = (await git.BranchesAsync()).ToHashSet(WorkspaceAccess.PathComparer);
        var stem = branch;
        for (int i = 2; branches.Contains(branch); ++i) branch = $"{stem}-{i}";
        Directory.CreateDirectory(Path.GetDirectoryName(path)!);
        var tree = new ManagedWorktree(path, git.Directory, from, branch);
        await git.ReadAsync("worktree", "add", "-b", branch, "--", path, start);
        try
        {
            cancel.ThrowIfCancellationRequested();
            return (tree, seeds?.CopyTo(path, cancel));
        }
        catch
        {
            await RemoveAsync(new GitProcess(git.Directory, CancellationToken.None), path, branch, force: true);
            throw;
        }
    }

    internal static async Task RemoveAsync(GitProcess git, string path, string? branch, bool force)
    {
        var entries = await RegistrationsAsync(git);
        var target = entries.Skip(1).FirstOrDefault(row => WorkspaceAccess.PathComparer.Equals(row.Path, path));
        if (target == null)
        {
            if (!Path.Exists(path)) return;
            throw new ProtocolException("not_registered", "The directory is not a linked checkout of this repository.");
        }
        if (target.Locked) throw new ProtocolException("worktree_locked", "The checkout is locked.");
        if (target.Branch != branch)
            throw new ProtocolException("worktree_changed", "The checkout moved to another branch. Keep it or switch back first.");
        if (force) await git.ReadAsync("worktree", "remove", "--force", "--", path);
        else await git.ReadAsync("worktree", "remove", "--", path);
        if (branch == null || !branch.StartsWith("tcode/", StringComparison.Ordinal) || branch.IndexOfAny(['*', '?', '[', '\\']) >= 0)
            return;
        var own = await git.OptionalAsync("rev-list", "--max-count=1", $"refs/heads/{branch}", "--not",
            "--tags", "--remotes", $"--exclude={branch}", "--branches");
        if (own == "") await git.TryAsync("branch", "-D", "--", branch);
    }

    internal static async Task<bool> MergeAsync(ManagedWorktree tree, CancellationToken cancel)
    {
        if (!Directory.Exists(tree.Path)) throw new ProtocolException("missing", "The worktree no longer exists.");
        var source = new GitProcess(tree.Path, cancel);
        if ((await source.ReadAsync("status", "--porcelain")).Length != 0)
            throw new ProtocolException("dirty_worktree", "Commit or stash worktree changes first.");
        var git = new GitProcess(tree.Root, cancel);
        if (await git.CurrentBranchAsync() == null)
            throw new ProtocolException("destination_detached", "Check out a destination branch first.");
        if ((await git.ReadAsync("status", "--porcelain")).Length != 0)
            throw new ProtocolException("dirty_destination", "Commit or stash destination changes first.");
        if (await source.CurrentBranchAsync() != tree.Branch)
            throw new ProtocolException("worktree_changed", "The worktree is no longer on its original branch.");
        var head = await source.ResolveAsync("HEAD");
        if (head != await git.ResolveAsync($"refs/heads/{tree.Branch}"))
            throw new ProtocolException("worktree_changed", "The worktree changed during the merge.");
        var ancestor = await git.TryAsync("merge-base", "--is-ancestor", "HEAD", head);
        if (ancestor.ExitCode == 0)
        {
            await git.ReadAsync("merge", "--ff-only", head);
            return true;
        }
        if (ancestor.ExitCode != 1) ancestor.RequireSuccess("git merge-base");
        cancel.ThrowIfCancellationRequested();
        var merge = new GitProcess(tree.Root, CancellationToken.None);
        var merged = await merge.TryAsync("merge", "--no-ff", "--no-edit", "--", tree.Branch);
        if (merged.ExitCode == 0) return false;
        if (await merge.OptionalAsync("rev-parse", "--quiet", "--verify", "MERGE_HEAD") != null)
        {
            await merge.ReadAsync("merge", "--abort");
            throw new ProtocolException("diverged_conflict", "Merge conflicts were found. The merge was aborted.");
        }
        merged.RequireSuccess("git merge");
        return false;
    }

    internal static string[] Candidates(string root)
    {
        if (!Directory.Exists(root) || new DirectoryInfo(root).LinkTarget != null) return [];
        static IEnumerable<string> Folders(string folder) => Directory.EnumerateDirectories(folder)
            .Where(path => (File.GetAttributes(path) & FileAttributes.ReparsePoint) == 0);
        return Folders(root)
            .SelectMany(bucket => Path.Exists(Path.Combine(bucket, ".git")) ? [bucket] : Folders(bucket))
            .Where(path => Directory.GetLastWriteTimeUtc(path) < DateTime.UtcNow.AddHours(-1) &&
                File.Exists(Path.Combine(path, ".git")) && new FileInfo(Path.Combine(path, ".git")).LinkTarget == null)
            .ToArray();
    }

    internal static async Task<(string Root, string Branch)?> OrphanAsync(string path, CancellationToken cancel)
    {
        var git = new GitProcess(path, cancel);
        var rows = await RegistrationsAsync(git);
        var target = rows.Skip(1).FirstOrDefault(row => WorkspaceAccess.PathComparer.Equals(row.Path, path));
        if (target is not { Locked: false, Branch: { } branch } || !branch.StartsWith("tcode/", StringComparison.Ordinal)
            || (await git.ReadAsync("status", "--porcelain")).Length != 0) return null;
        return (rows[0].Path, branch);
    }
}
