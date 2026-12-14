using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SourceControlModule
{
    private string TreeDirectory => Path.Combine(WorkspaceAccess.LocalPath(host.DataDirectory), "worktrees");

    private static IEnumerable<ManagedWorktree> Owned(SessionState session)
    {
        if (session.Meta["worktree"] is JsonObject current) yield return ManagedWorktree.From(session.Cwd, current);
        if (session.Meta["other_worktrees"] is not JsonArray others) yield break;
        foreach (var entry in others.OfType<JsonObject>()) yield return ManagedWorktree.From(entry.Required("path"), entry);
    }

    private bool InUse(string path, string branch, SessionState? excluding = null)
    {
        if (host.Extras["kept_worktrees"] is JsonArray kept && kept.Any(p =>
                p != null && WorkspaceAccess.Within(path, WorkspaceAccess.LocalPath(p.GetValue<string>())))) return true;
        return host.Sessions.Values.Any(other => other != excluding &&
            (WorkspaceAccess.Within(path, WorkspaceAccess.LocalPath(other.Cwd)) || Owned(other).Any(owned => owned.Branch == branch ||
                WorkspaceAccess.PathComparer.Equals(owned.Path, path))));
    }

    public async Task<JsonObject> CreateWorktreeAsync(SessionState session, string? branch, CancellationToken cancel)
    {
        var (tree, _) = await ProvisionAsync(session, session.Cwd, session.Id, branch, false, cancel);
        session.Meta["cwd"] = tree.Path;
        session.Meta["worktree"] = tree.Info();
        session.Status["git_branch"] = tree.Branch;
        session.Status["branches"] = new JsonArray();
        session.Extras.Remove("workspace");
        session.Status["draft_workspace"] = new JsonObject { ["kind"] = "local_checkout" };
        WorktreeChanged(session);
        return new JsonObject { ["path"] = tree.Path, ["info"] = tree.Info() };
    }

    private async Task<(ManagedWorktree Tree, bool Reused)> ProvisionAsync(SessionState session, string cwd, string name,
        string? branch, bool harness, CancellationToken cancel)
    {
        var directory = session.Cwd;
        var worktrees = TreeDirectory;
        var (root, path) = await Task.Run(async () =>
        {
            var candidate = harness ? WorkspaceAccess.RealPath(cwd) : WorkspaceAccess.LocalPath(cwd);
            var top = await new GitProcess(candidate, cancel).RootAsync();
            if (top == null || !harness && !WorkspaceAccess.PathComparer.Equals(candidate, top))
                throw new ProtocolException("not_repository_root", $"{cwd} is not a Git repository root.");
            Directory.CreateDirectory(worktrees);
            var target = await GitWorktrees.LocationAsync(new GitProcess(top, cancel), WorkspaceAccess.RealPath(worktrees), name);
            return (top, target);
        }, cancel);
        if (harness)
        {
            if (!WorkspaceAccess.Within(root, WorkspaceAccess.LocalPath(directory)) && !Owned(session).Any(item =>
                WorkspaceAccess.PathComparer.Equals(item.Root, root) || WorkspaceAccess.PathComparer.Equals(item.Path, root)))
                throw new ProtocolException("out_of_scope", "The requested checkout does not belong to this thread.");
            var prior = Owned(session).FirstOrDefault(item => WorkspaceAccess.PathComparer.Equals(item.Path, path));
            if (prior != null && Directory.Exists(path)) return (prior, true);
        }
        Acquire(path, session);
        try
        {
            var (tree, seed) = await Task.Run(() => GitWorktrees.CreateAsync(new GitProcess(root, cancel), path, branch, cancel), cancel);
            if (session.Cwd != directory || host.Sessions.GetValueOrDefault(session.Id) != session)
                throw new ProtocolException("git_session_moved", "The thread changed while preparing the checkout.");
            if (seed != null) host.Notify("notice", Wire.Tag("worktree_seeded", seed), session.Id);
            return (tree, false);
        }
        finally { writing.Remove(path); }
    }

    public async Task<JsonObject> HandleWorktreeAsync(SessionState session, JsonObject request, CancellationToken cancel)
    {
        try
        {
            switch (request.Required("kind"))
            {
                case "create":
                    var (tree, reused) = await ProvisionAsync(session, request.Required("cwd"), request.Required("name"), null, true, cancel);
                    if (!reused)
                    {
                        var additional = session.Meta["other_worktrees"] as JsonArray;
                        if (additional == null) session.Meta["other_worktrees"] = additional = [];
                        foreach (var previous in additional.OfType<JsonObject>().Where(item => (string?)item["path"] == tree.Path).ToArray())
                            additional.Remove(previous);
                        additional.Add(tree.Owned());
                        WorktreeChanged(session);
                    }
                    return new JsonObject { ["kind"] = "ready", ["path"] = tree.Path, ["reused"] = reused };
                case "remove":
                    var path = request.Required("path");
                    var owned = Owned(session).FirstOrDefault(item => WorkspaceAccess.PathComparer.Equals(item.Path, path))
                        ?? throw new ProtocolException("not_owned", $"{path} is not a worktree Tcode made for this thread.");
                    if (InUse(path, owned.Branch, session))
                        throw new ProtocolException("worktree_in_use", "This checkout is in use by another thread.");
                    await DeleteTreeAsync(session, owned, cancel, harness: true);
                    WorktreeChanged(session);
                    return new JsonObject { ["kind"] = "removed" };
                default:
                    throw new ProtocolException("decode_error", "Unknown worktree operation.");
            }
        }
        catch (Exception ex) when (ex is ProtocolException or IOException or UnauthorizedAccessException or ArgumentException)
        {
            return new JsonObject { ["kind"] = "refused", ["error"] = ex.Message };
        }
    }

    private void WorktreeChanged(SessionState session)
    {
        host.Invalidate("session_status", session.Id);
        host.Invalidate("index");
        host.Changed();
        Refresh(session);
    }

    public async Task RemoveWorktreeAsync(SessionState session, CancellationToken cancel)
    {
        foreach (var tree in Owned(session).Reverse().ToArray())
            if (!InUse(tree.Path, tree.Branch, session)) await DeleteTreeAsync(session, tree, cancel);
    }

    private async Task DeleteTreeAsync(SessionState session, ManagedWorktree tree, CancellationToken cancel, bool harness = false)
    {
        Acquire(tree.Path, session);
        try
        {
            var worktrees = TreeDirectory;
            await Task.Run(async () =>
            {
                var path = WorkspaceAccess.LocalPath(tree.Path);
                if (harness) WorkspaceAccess.RequireUnder(WorkspaceAccess.RealPath(worktrees), tree.Path);
                var primary = new GitProcess(tree.Root, cancel);
                if (Path.Exists(path))
                {
                    var checkout = new GitProcess(path, cancel);
                    if (!File.Exists(Path.Combine(path, ".git")) ||
                        !WorkspaceAccess.PathComparer.Equals(await checkout.RootAsync(), path) ||
                        !WorkspaceAccess.PathComparer.Equals(await checkout.ReadAsync("rev-parse", "--path-format=absolute", "--git-common-dir"),
                            await primary.ReadAsync("rev-parse", "--path-format=absolute", "--git-common-dir")))
                        throw new ProtocolException("not_registered", "This directory is not a linked checkout of this project.");
                }
                await GitWorktrees.RemoveAsync(primary, path, tree.Branch, force: true);
            }, cancel);
            if (WorkspaceAccess.PathComparer.Equals(session.Cwd, tree.Path))
            {
                session.Meta.Remove("worktree");
                session.Meta["cwd"] = tree.Root;
                session.Status["git_branch"] = null;
                session.Status["branches"] = new JsonArray();
            }
            if (session.Meta["other_worktrees"] is JsonArray others)
                foreach (var item in others.OfType<JsonObject>().Where(item => (string?)item["path"] == tree.Path).ToArray())
                    others.Remove(item);
        }
        finally { writing.Remove(tree.Path); }
    }

    public async Task RepairWorktreesAsync(string root, IReadOnlyList<string> paths, CancellationToken cancel)
    {
        if (paths.Count == 0) return;
        var existing = paths.Where(Directory.Exists).Distinct(WorkspaceAccess.PathComparer).ToArray();
        if (existing.Length > 0)
            await new GitProcess(root, cancel).ReadAsync(["worktree", "repair", "--", .. existing]);
    }

    private async Task<JsonObject> MergeWorktreeAsync(HostCall call)
    {
        var session = host.Session(call.SessionId);
        if (session.Meta["worktree"] is not JsonObject info)
            throw new ProtocolException("missing", "This thread has no managed checkout.");
        var tree = ManagedWorktree.From(session.Cwd, info);
        Acquire(tree.Root, session);
        try
        {
            Acquire(tree.Path, session);
            try
            {
                var fastForward = await GitWorktrees.MergeAsync(tree, call.Cancel);
                var notice = Wire.Tag(fastForward ? "worktree_merged_fast_forward" : "worktree_merged_commit");
                host.Notify("notice", notice, session.Id);
                return notice;
            }
            finally { writing.Remove(tree.Path); }
        }
        catch (ProtocolException ex)
        {
            var reason = ex.Code is "missing" or "dirty_worktree" or "destination_detached" or "dirty_destination" or "diverged_conflict"
                ? ex.Code : "git";
            host.Notify("notice", Wire.Tag("worktree_merge_failed", new JsonObject
            {
                ["reason"] = reason, ["detail"] = reason == "git" ? ex.Message : null
            }), session.Id);
            throw;
        }
        finally { Release(tree.Root, session); }
    }

    internal async Task CleanupOrphansAsync(CancellationToken cancel)
    {
        var worktrees = TreeDirectory;
        string[] candidates;
        try { candidates = await Task.Run(() => GitWorktrees.Candidates(worktrees), cancel); }
        catch (Exception ex) when (ex is IOException or UnauthorizedAccessException)
        {
            Console.Error.WriteLine($"Cannot check for orphan worktrees: {ex.Message}");
            return;
        }
        foreach (var path in candidates)
        {
            if (host.Sessions.ContainsKey(Path.GetFileName(path)) || !writing.Add(path)) continue;
            try
            {
                var candidate = await GitWorktrees.OrphanAsync(path, cancel);
                if (candidate is not { } tree || InUse(path, tree.Branch)) continue;
                await GitWorktrees.RemoveAsync(new GitProcess(tree.Root, cancel), path, tree.Branch, force: false);
            }
            catch (Exception ex) when (ex is ProtocolException or IOException or UnauthorizedAccessException)
            {
                Console.Error.WriteLine($"Keeping possible orphan at {path}: {ex.Message}");
            }
            finally { writing.Remove(path); }
        }
    }
}
