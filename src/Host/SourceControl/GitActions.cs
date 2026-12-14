using System.Text;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal sealed class GitSelection : IDisposable
{
    private readonly string index = Path.Combine(Path.GetTempPath(), $"tcode-index-{Guid.NewGuid():N}");
    private readonly GitProcess checkout;
    private readonly GitProcess staged;
    private readonly byte[]? selection;

    internal GitSelection(GitProcess git, string[]? paths)
    {
        checkout = git;
        staged = new(git.Directory, git.Cancel, new Dictionary<string, string?> { ["GIT_INDEX_FILE"] = index });
        if (paths != null) selection = Encoding.UTF8.GetBytes(string.Join('\0', paths) + "\0");
    }

    internal async Task PrepareAsync()
    {
        if ((await checkout.RunAsync(["ls-files", "--unmerged", "-z"], 1)).RequireSuccess("git ls-files").Data.Length != 0)
            throw new ProtocolException("git_conflicts", "Resolve and stage all merge conflicts before committing.");
        var tree = selection == null
            ? await checkout.ReadAsync("write-tree")
            : await checkout.OptionalAsync("rev-parse", "--verify", "HEAD") ?? "--empty";
        await staged.ReadAsync("read-tree", tree);
        if (selection == null) await staged.ReadAsync("add", "-A");
        else (await staged.RunAsync(["add", "-A", "--pathspec-from-file=-", "--pathspec-file-nul"], input: selection))
            .RequireSuccess("git add");
        var changes = await staged.TryAsync("diff", "--cached", "--quiet", "--no-ext-diff", "--no-textconv");
        if (changes.ExitCode == 0) throw new ProtocolException("no_changes", "Nothing selected has changed.");
        if (changes.ExitCode != 1) changes.RequireSuccess("git diff");
    }

    internal async Task<string> PromptAsync()
    {
        var stat = await staged.ReadAsync("diff", "--cached", "--stat", "--no-ext-diff", "--no-textconv");
        var output = (await staged.RunAsync(["diff", "--cached", "--no-ext-diff", "--no-textconv", "--patch", "--minimal"], 8000))
            .RequireSuccess("git diff");
        var patch = output.Text;
        if (output.Truncated) patch = patch.TrimEnd('\uFFFD') + "\n… (patch truncated)";
        return $"""
            You write concise git commit messages.
            Write a single conventional commit message for the staged changes below.
            Rules:
            - subject line must be imperative mood, at most 72 characters, no trailing period
            - optionally add a short body after a blank line
            - output ONLY the commit message text — no explanation, no code fences

            Diff stat:
            {stat}

            Patch:
            {patch}

            """;
    }

    internal async Task<string> CommitAsync(string message, string? feature)
    {
        if (feature != null)
        {
            if (feature.StartsWith('-') || feature != await checkout.ReadAsync("check-ref-format", "--branch", feature))
                throw new ProtocolException("invalid_branch", "Invalid branch name.");
            await checkout.ReadAsync("checkout", "-b", feature);
        }
        var transcript = await staged.ReadAsync("commit", "-m", message);
        var sync = new GitProcess(checkout.Directory, CancellationToken.None);
        try
        {
            if (selection == null) await sync.ReadAsync("reset", "-q", "HEAD");
            else (await sync.RunAsync(["reset", "-q", "HEAD", "--pathspec-from-file=-", "--pathspec-file-nul"],
                input: selection)).RequireSuccess("git reset");
        }
        catch (ProtocolException ex)
        {
            throw new ProtocolException("git_index_update_failed", $"The commit succeeded, but updating the index failed. {ex.Message}");
        }
        return transcript.Trim();
    }

    public void Dispose()
    {
        File.Delete(index);
        File.Delete(index + ".lock");
    }
}

public sealed partial class SourceControlModule
{
    private readonly HashSet<string> writing = new(WorkspaceAccess.PathComparer);
    private readonly HashSet<string> runningActions = [];
    private readonly Dictionary<string, (string Root, string Head)> pendingPush = [];

    private static string[]? Included(JsonObject args)
    {
        if (args["included"] == null) return null;
        if (args["included"] is not JsonArray selected || selected.Count == 0)
            throw new ProtocolException("no_files", "Choose at least one file.");
        return selected.Select(path => (string?)path ?? throw new ProtocolException("invalid_selection", "Missing file path.")).ToArray();
    }

    private async Task<JsonObject> GenerateMessageAsync(HostCall call)
    {
        if (call.Peer.ViewOnly) throw new ProtocolException("view_only", "This device can only view this host.");
        var session = host.Session(call.SessionId);
        var cwd = session.Cwd;
        var files = Included(call.Args);
        var hosts = new ForgeHosts(host.Settings);
        var prompt = await Task.Run(async () =>
        {
            var status = await GitStatus.ReadAsync(new GitProcess(cwd, call.Cancel), hosts);
            var root = status.Root ?? throw new ProtocolException("git_failed", "Not a Git repository.");
            using var selection = new GitSelection(new GitProcess(root, call.Cancel), status.Select(files));
            await selection.PrepareAsync();
            return await selection.PromptAsync();
        }, call.Cancel);
        CheckCheckout(session, cwd);
        var provider = host.Providers ?? throw new ProtocolException("provider_unavailable", "Claude Code is unavailable.");
        var message = (await provider.GenerateAsync(new ProviderLaunch(session.Id, "claude_code", cwd), prompt, call.Cancel)).Trim();
        if (message.Length == 0) throw new ProtocolException("empty_message", "The model returned an empty commit message.");
        return Wire.Tag("commit_message", message);
    }

    public async Task<JsonNode?> RunControlGitAsync(HostCall call)
    {
        call.Cancel.ThrowIfCancellationRequested();
        host.CheckAccess(call, "command");
        switch (call.Type)
        {
            case "run_git_action": return JsonValue.Create(await RunGitAsync(call));
            case "merge_worktree": return await MergeWorktreeAsync(call);
            case "checkout_branch":
                await CheckoutAsync(call);
                return null;
            default: throw new ProtocolException("invalid_git_action", "Unknown Git action.");
        }
    }

    private async Task<string> RunGitAsync(HostCall call)
    {
        var session = host.Session(call.SessionId);
        if (!runningActions.Add(session.Id)) throw Busy(session);
        try { return await PerformGitAsync(call, session); }
        finally { runningActions.Remove(session.Id); }
    }

    private async Task<string> PerformGitAsync(HostCall call, SessionState session)
    {
        var cwd = session.Cwd;
        var action = call.Args.Required("action");
        if (action is not ("InitializeGit" or "Commit" or "CommitPush" or "Push" or "Pull" or "PublishBranch"))
            throw new ProtocolException("invalid_git_action", "Unknown Git action.");
        var message = ((string?)call.Args["message"])?.Trim();
        var feature = (string?)call.Args["feature_branch"];
        var selected = action is "Commit" or "CommitPush" ? Included(call.Args) : null;
        if (action is "Commit" or "CommitPush" && string.IsNullOrWhiteSpace(message))
            throw new ProtocolException("empty_message", "A commit message is required.");
        var root = await new GitProcess(cwd, call.Cancel).RootAsync() ?? cwd;
        var git = new GitProcess(root, call.Cancel);
        CheckCheckout(session, cwd);
        Acquire(root, session);
        var operation = host.NextOperationId();
        var retry = (JsonObject)call.Args.DeepClone();
        void Toast(string name) => host.Notify("toast", Wire.Tag(name, new JsonObject
        {
            ["operation"] = operation, ["action"] = action
        }), session.Id);
        try
        {
            Toast("git_started");
            Refresh(session);
            string transcript;
            switch (action)
            {
                case "InitializeGit":
                    transcript = await git.ReadAsync("init");
                    break;
                case "Pull":
                    transcript = await git.ReadAsync("pull", "--ff-only");
                    break;
                case "Commit":
                case "CommitPush":
                    var status = await GitStatus.ReadAsync(git, new ForgeHosts(host.Settings));
                    using (var selection = new GitSelection(git, status.Select(selected)))
                    {
                        await selection.PrepareAsync();
                        CheckCheckout(session, cwd);
                        transcript = await selection.CommitAsync(message!, feature);
                    }
                    if (action == "CommitPush")
                    {
                        var branch = feature ?? status.Branch;
                        var publish = feature != null || !status.HasUpstream;
                        retry["action"] = publish ? "PublishBranch" : "Push";
                        retry["feature_branch"] = branch;
                        retry["message"] = null;
                        retry["included"] = null;
                        pendingPush[session.Id] = (root, await git.ReadAsync("rev-parse", "HEAD"));
                        CheckCheckout(session, cwd);
                        transcript += "\n" + await PushAsync(git, session.Id, branch, publish);
                    }
                    break;
                case "Push":
                case "PublishBranch":
                    transcript = await PushAsync(git, session.Id, feature, action == "PublishBranch");
                    break;
                default: throw new ProtocolException("invalid_git_action", "Unknown Git action.");
            }
            Toast("git_succeeded");
            return transcript.Trim();
        }
        catch (ProtocolException ex)
        {
            if (ex.Code == "git_index_update_failed")
                host.Notify("error", Wire.Tag("file_unreadable", new JsonObject { ["error"] = ex.Message }), session.Id);
            else
                host.Notify("toast", Wire.Tag("git_failed", new JsonObject
                {
                    ["operation"] = operation, ["detail"] = ex.Message, ["retry"] = retry
                }), session.Id);
            throw;
        }
        finally { Release(root, session); }
    }

    private async Task<string> PushAsync(GitProcess git, string id, string? expected, bool publish)
    {
        var branch = await git.CurrentBranchAsync() ?? throw new ProtocolException("git_detached", "No current branch to push.");
        if (expected != null && (expected != branch || pendingPush.TryGetValue(id, out var held) &&
            (held.Root != git.Directory || await git.ReadAsync("rev-parse", "HEAD") != held.Head)))
            throw new ProtocolException("git_retry_changed", "The branch or commit changed. Review the checkout before pushing.");
        var output = publish ? await git.ReadAsync("push", "-u", "origin", branch) : await git.ReadAsync("push");
        pendingPush.Remove(id);
        return output.Trim();
    }

    private void CheckCheckout(SessionState session, string cwd)
    {
        if (host.Session(session.Id) != session || session.Cwd != cwd)
            throw new ProtocolException("git_session_moved", "The thread changed folders.");
    }

    private void Acquire(string root, SessionState session)
    {
        if (!writing.Add(root)) throw Busy(session);
    }

    private ProtocolException Busy(SessionState session)
    {
        host.Notify("toast", Wire.Tag("git_busy"), session.Id);
        return new ProtocolException("git_busy", "Another Git action is already running in this checkout.");
    }

    private void Release(string root, SessionState session)
    {
        writing.Remove(root);
        var subscribed = host.Subscribers("git_status").Select(sub => sub.SessionId).ToHashSet();
        foreach (var other in host.Sessions.Values.Where(other => other == session ||
            other.Cwd == root || subscribed.Contains(other.Id) && other.Cwd.Length > 0 && WorkspaceAccess.Within(root, other.Cwd)).ToArray())
            Refresh(other);
    }

    private async Task<JsonObject> LoadBranchesAsync(HostCall call)
    {
        var session = host.Session(call.SessionId);
        var cwd = session.Cwd;
        var names = await new GitProcess(cwd, call.Cancel).BranchesAsync();
        if (session.Cwd == cwd)
        {
            session.Status["branches"] = new JsonArray(names.Select(n => (JsonNode?)n).ToArray());
            host.Invalidate("session_status", session.Id);
        }
        return Wire.Unit();
    }

    private async Task<JsonObject> CheckoutAsync(HostCall call)
    {
        var session = host.Session(call.SessionId);
        if ((bool?)session.Status["checkout_blocked"] == true)
            throw new ProtocolException("git_busy", "A turn is running in this thread.");
        var branch = call.Args.Required("branch");
        var git = new GitProcess(session.Cwd, call.Cancel);
        var root = await git.RootAsync() ?? throw new ProtocolException("git_failed", "Not a Git repository.");
        CheckCheckout(session, git.Directory);
        Acquire(root, session);
        try
        {
            if (!(await git.BranchesAsync()).Contains(branch) || branch.StartsWith('-'))
                throw new ProtocolException("unknown_branch", "Unknown local branch.");
            if ((await git.ReadAsync("status", "--porcelain")).Length != 0)
                throw new ProtocolException("dirty_checkout", "Commit or stash your changes before switching branches.");
            CheckCheckout(session, git.Directory);
            if ((bool?)session.Status["checkout_blocked"] == true)
                throw new ProtocolException("git_busy", "A turn is running in this thread.");
            await git.ReadAsync("checkout", branch);
            host.Notify("notice", Wire.Tag("switched_branch", new JsonObject { ["branch"] = branch }), session.Id);
            return Wire.Unit();
        }
        finally { Release(root, session); }
    }
}
