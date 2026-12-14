using System.Text.Json.Nodes;
using Tcode.Host.Forges;

namespace Tcode.Host;

public sealed partial class SourceControlModule : IHostModule, IWorkspaceGit, IAsyncDisposable
{
    private HostRuntime host = null!;
    private HostFiles files = null!;
    private readonly ForgeHttp forgeHttp = new();
    private ForgeAccounts accounts = null!;
    private readonly HashSet<Task> pending = [];
    private readonly Dictionary<string, long> statusRequests = [];
    private readonly Dictionary<string, JsonObject> observed = [];

    public void Register(HostRuntime runtime)
    {
        host = runtime;
        host.Git = this;
        accounts = new(host, forgeHttp);
        RegisterReviews();
        host.SettingsChanged += accounts.SettingsChanged;
        host.Command("set_host_token", accounts.SaveAsync);
        host.Command("verify_host_token", accounts.SaveAsync);
        host.Command("refresh_host_credentials", call => accounts.RefreshAsync(true, call.Cancel));
        files = new HostFiles(HostFiles.ScratchRoot);
        files.Register(host);
        host.Query("list_active_workspace", call =>
        {
            var directory = host.Session(call.SessionId).Cwd;
            return Task.Run(() => WorkspaceListing.ReadAsync(directory, call.Cancel), call.Cancel);
        });
        host.Query("generate_commit_message", GenerateMessageAsync);
        host.Query("load_git_diff", call =>
        {
            var access = new WorkspaceAccess(host, call.Peer);
            var path = call.Args.Required("cwd");
            var scope = call.Args.Required("scope");
            var baseRef = (string?)call.Args["base"];
            var ignore = (bool?)call.Args["ignore_whitespace"] == true;
            return Task.Run(() => GitDiff.LoadAsync(access.Workspace(path), scope, baseRef, ignore, call.Cancel), call.Cancel);
        });
        host.Command("run_git_action", async call => { await RunGitAsync(call); return Wire.Unit(); });
        host.Command("load_branches", LoadBranchesAsync);
        host.Command("checkout_branch", CheckoutAsync);
        host.Command("merge_worktree", async call => { await MergeWorktreeAsync(call); return Wire.Unit(); });
        host.Command("link_pull_request", LinkPullAsync);
        host.Command("unlink_pull_request", UnlinkPull);
        host.Command("watch_pull_request", WatchPull);
        host.Command("set_pull_request_watches_paused", PauseWatches);
        host.Command("refresh_pull_request", call =>
        {
            RequestPull(Linked(call).Key);
            return Wire.Unit();
        });
        host.Topic("git_status", async call => await StatusAsync(host.Session(call.SessionId), call.Cancel));
        host.Authorizing += CheckGitPolicy;
        host.Appended += OnAgentEvent;
        host.Started += () => Track(WatchAsync(host.Stopping));
        host.Started += () => Track(CleanupOrphansAsync(host.Stopping));
    }

    private static void CheckGitPolicy(HostCall call, string kind)
    {
        if (call.Peer.SpaceId == null) return;
        if (call.Type is "set_host_token" or "verify_host_token" or "refresh_host_credentials")
            throw new ProtocolException("out_of_scope", "Host credentials are unavailable in shared spaces.");
        if ((bool?)call.Peer.Policy?["git_remote"] == true) return;
        if (call.Type is "pull_request" or "link_pull_request" or "unlink_pull_request" or "watch_pull_request"
            or "set_pull_request_watches_paused" or "refresh_pull_request" or "set_pull_request_files_viewed"
            or "run_pull_request_action" or "stop_stack_rebase" or "edit_pull_request_review_draft" ||
            call.Type == "run_git_action" && (string?)call.Args["action"] is "Pull" or "Push" or "PublishBranch" or "CommitPush")
            throw new ProtocolException("space_policy", "This space does not permit remote Git operations.");
    }

    private void OnAgentEvent(SessionState session, AgentEvent message)
    {
        ObserveCommand(session, message);
        if (message.Kind is AgentKind.TurnCompleted or AgentKind.TurnCheckpoint or AgentKind.SessionMoved
            or AgentKind.TurnChangesUpdated or AgentKind.WorktreeResolved)
            Refresh(session);
    }

    private async Task WatchAsync(CancellationToken cancel)
    {
        using var timer = new PeriodicTimer(TimeSpan.FromSeconds(3));
        while (await timer.WaitForNextTickAsync(cancel))
        {
            var ids = host.Subscribers("git_status").Select(call => call.SessionId).Distinct().ToArray();
            foreach (var id in ids)
                if (host.Sessions.TryGetValue(id, out var session)) await RefreshAsync(session);
            foreach (var id in observed.Keys.Where(id => !ids.Contains(id)).ToArray()) observed.Remove(id);
        }
    }

    private void Track(Task task)
    {
        pending.RemoveWhere(t => t.IsCompletedSuccessfully);
        pending.Add(task);
    }

    public void Refresh(SessionState session)
    {
        if (!host.Stopping.IsCancellationRequested) Track(RefreshAsync(session));
    }

    private async Task RefreshAsync(SessionState session)
    {
        try
        {
            var response = await StatusAsync(session, host.Stopping, true);
            if (response == null || JsonNode.DeepEquals(observed.GetValueOrDefault(session.Id), response)) return;
            observed[session.Id] = response;
            host.Publish("git_status", response, sub => sub.SessionId == session.Id);
        }
        catch (OperationCanceledException) when (host.Stopping.IsCancellationRequested) { }
        catch (Exception ex) { Console.Error.WriteLine($"Cannot refresh Git status: {ex.Message}"); }
    }

    private async Task<JsonObject?> StatusAsync(SessionState session, CancellationToken cancel, bool background = false)
    {
        var directory = session.Cwd;
        var operation = host.NextOperationId();
        statusRequests[session.Id] = operation;
        var hosts = new ForgeHosts(host.Settings);
        var result = new JsonObject { ["status"] = null, ["busy"] = false };
        string? name = null;
        try
        {
            var snapshot = await Task.Run(async () =>
            {
                var git = new GitProcess(directory, cancel);
                var status = await GitStatus.ReadAsync(git, hosts);
                var label = status.Branch ?? (status.Root == null ? null : await git.OptionalAsync("rev-parse", "--short", "HEAD"));
                return (status, label);
            }, cancel);
            name = snapshot.label;
            result["status"] = snapshot.status.ToJson();
            result["busy"] = writing.Contains(snapshot.status.Root ?? directory);
        }
        catch (Exception ex) when (ex is ProtocolException or IOException or UnauthorizedAccessException)
        {
            result["error"] = ex.Message;
        }
        if (session.Cwd != directory || host.Sessions.GetValueOrDefault(session.Id) != session) return null;
        if (!statusRequests.TryGetValue(session.Id, out var latest) || latest != operation)
            return background ? null : Wire.Tag("git_status_replaced", result);
        statusRequests.Remove(session.Id);
        if (result["error"] == null && (string?)session.Status["git_branch"] != name)
        {
            session.Status["git_branch"] = name;
            host.Invalidate("session_status", session.Id);
        }
        return Wire.Tag("git_status_replaced", result);
    }

    public Task CleanupUploadsAsync(string sessionId, CancellationToken cancel) => files.CleanupAsync(sessionId, cancel);

    public async ValueTask DisposeAsync()
    {
        host.Authorizing -= CheckGitPolicy;
        host.SettingsChanged -= accounts.SettingsChanged;
        host.Started -= StartPullSync;
        host.Appended -= OnAgentEvent;
        try { await Task.WhenAll(pending); }
        catch (OperationCanceledException) when (host.Stopping.IsCancellationRequested) { }
        pullWake.Dispose();
        marks.Dispose();
        forgeHttp.Dispose();
    }
}
