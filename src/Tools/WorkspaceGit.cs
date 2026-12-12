namespace Tcode;

internal sealed class WorkspaceGit(string directory)
{
    internal sealed record Change(string Path, char Index, char WorkTree)
    {
        public bool Staged => Index is not (' ' or '?');
        public bool Working => WorkTree != ' ';
        public bool Conflict => Index == 'U' || WorkTree == 'U' || (Index, WorkTree) is ('A', 'A') or ('D', 'D');
    }

    internal sealed record Revision(string Id, string Caption);
    internal sealed record Snapshot(string Heading, string[] Branches, Change[] Changes, bool Unborn);

    public async Task<Snapshot> Status(CancellationToken token)
    {
        var prefix = await Git(token, "rev-parse", "--show-prefix");
        if (prefix.Length > 1)
            throw new IOException("Open the Git repository root to review the entire index.");
        var entries = (await Git(token, "status", "--branch", "--porcelain=v1", "--no-renames", "-z", "-uall"))
            .Split('\0', StringSplitOptions.RemoveEmptyEntries);
        var changes = entries.Skip(1).Select(p => new Change(p[3..], p[0], p[1])).ToArray();
        var branches = (await Git(token, "for-each-ref", "--format=%(refname:lstrip=2)", "refs/heads"))
            .Split('\n', StringSplitOptions.RemoveEmptyEntries);
        return new(entries[0][3..], branches, changes, entries[0].StartsWith("## No commits yet on ", StringComparison.Ordinal));
    }

    public async Task<string> Diff(Change change, bool staged, CancellationToken token)
    {
        if (change.Index == '?')
            return (await new WorkspaceFiles(directory).Read(change.Path, token)).Text;
        string[] options = ["diff", "--no-ext-diff", "--no-textconv", "--no-color"];
        return staged
            ? await Git(token, [.. options, "--cached", "--", change.Path])
            : await Git(token, [.. options, "--", change.Path]);
    }

    public Task<string> Stage(Change change, CancellationToken token) =>
        Git(token, "add", "--", change.Path);

    public Task<string> Unstage(Change change, bool unborn, CancellationToken token) =>
        unborn ? Git(token, "rm", "--cached", "--", change.Path)
               : Git(token, "restore", "--staged", "--", change.Path);

    public Task<string> Commit(string message, CancellationToken token)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(message);
        return Git(token, "commit", "-m", message);
    }

    private static void ValidateBranch(string branch)
    {
        ArgumentException.ThrowIfNullOrWhiteSpace(branch);
        if (branch.StartsWith('-') || branch.StartsWith('@') || branch.StartsWith("refs/", StringComparison.Ordinal))
            throw new ArgumentException("Choose a local branch name.");
    }

    public Task<string> Checkout(string branch, bool create, CancellationToken token)
    {
        ValidateBranch(branch);
        return create ? Git(token, "switch", "-c", branch) : Git(token, "switch", "--", branch);
    }

    internal sealed record Worktree(string Path, string? Branch, string Head, bool Main, bool Current,
        bool Locked, bool Available)
    {
        public bool Removable => Available && !Main && !Current && !Locked;
    }

    public async Task<Worktree[]> Worktrees(CancellationToken token)
    {
        string current = Path.GetFullPath((await Git(token, "rev-parse", "--show-toplevel")).TrimEnd('\n'));
        var output = await Git(token, "worktree", "list", "--porcelain", "-z");
        var comparison = OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
        return output.Split("\0\0", StringSplitOptions.RemoveEmptyEntries).Select((block, index) =>
        {
            string[] fields = block.Split('\0');
            string? Value(string prefix) => fields.FirstOrDefault(field => field.StartsWith(prefix, StringComparison.Ordinal))?[prefix.Length..];
            string path = Path.GetFullPath(Value("worktree ") ?? throw new InvalidDataException("Missing Git worktree path."));
            bool locked = fields.Any(field => field is "locked" || field.StartsWith("locked ", StringComparison.Ordinal));
            bool available = !fields.Contains("bare") && Directory.Exists(path) &&
                !fields.Any(field => field is "prunable" || field.StartsWith("prunable ", StringComparison.Ordinal));
            return new Worktree(path, Value("branch refs/heads/"), Value("HEAD ") ?? "", index == 0,
                path.Equals(current, comparison), locked, available);
        }).ToArray();
    }

    public string DefaultWorktreePath(string branch)
    {
        string root = Path.TrimEndingDirectorySeparator(Path.GetFullPath(directory));
        return root + "-" + branch.Replace('/', '-').Replace('\\', '-');
    }

    public Task<string> AddWorktree(string branch, string location, CancellationToken token)
    {
        ValidateBranch(branch);
        ArgumentException.ThrowIfNullOrWhiteSpace(location);
        string path = Path.GetFullPath(location, Path.GetFullPath(directory));
        if (Path.Exists(path)) throw new IOException("Choose a new folder for the worktree.");
        return Git(token, "worktree", "add", "-b", branch, "--", path, "HEAD");
    }

    public async Task RemoveWorktree(Worktree worktree, CancellationToken token)
    {
        if (!worktree.Removable || !(await Worktrees(token)).Contains(worktree))
            throw new IOException("The worktree is unavailable, protected or has changed. Refresh the list.");
        var status = await Git(token, "-C", worktree.Path, "status", "--porcelain=v1", "-z",
            "--untracked-files=all", "--ignored=matching", "--ignore-submodules=none");
        if (status.Length != 0)
            throw new IOException("This worktree contains changes, untracked files or ignored files. Clean it before removing.");
        await Git(token, "worktree", "remove", "--", worktree.Path);
    }

    public Task<string> Pull(CancellationToken token) => Git(token, "pull", "--ff-only");
    public Task<string> Push(CancellationToken token) => Git(token, "push");

    public async Task<Revision[]> History(CancellationToken token)
    {
        var lines = await Git(token, "log", "-100", "--no-color", "--format=%H%x09%s");
        return lines.Split('\n', StringSplitOptions.RemoveEmptyEntries).Select(line =>
        {
            int separator = line.IndexOf('\t');
            return new Revision(line[..separator], line[(separator + 1)..]);
        }).ToArray();
    }

    public Task<string> Show(Revision revision, CancellationToken token) =>
        Git(token, "show", "--no-color", "--no-ext-diff", "--no-textconv", "--stat", "--patch", revision.Id, "--");

    private Task<string> Git(CancellationToken token, params string[] arguments) =>
        WorkspaceCommand.Run(directory, "git", ["--literal-pathspecs", .. arguments], token);
}
