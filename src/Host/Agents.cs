using System.Text.Json;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public enum AgentKind
{
    TurnRetry,
    ProviderRelay,
    RelayUndone,
    ProviderOptions,
    SessionStarted,
    SessionModel,
    ServedModel,
    TurnStarted,
    TurnAccepted,
    McpServersNotAttached,
    BackgroundTasksChanged,
    BackgroundTaskList,
    SettingsApplied,
    TurnChangesUpdated,
    TurnCheckpoint,
    SteerCheckpoint,
    CheckpointsCleared,
    RewindUndoClosed,
    RewindAvailability,
    RewindPreviewed,
    RewindCompleted,
    RewindFailed,
    RewindUndone,
    RewindUndoFailed,
    TurnCompleted,
    ItemStarted,
    ItemUpdated,
    ItemCompleted,
    ItemBackgrounded,
    SteerRequested,
    SteerAccepted,
    SteerRejected,
    Delta,
    ApprovalRequested,
    ApprovalResolved,
    UserInputRequested,
    UserInputResolved,
    TokenUsage,
    ProviderCommands,
    ProviderModels,
    ContextCompacted,
    ContextWindowChanged,
    SettingsKept,
    SessionMoved,
    ThreadMoved,
    WorktreeRequested,
    WorktreeResolved,
    ControlAction,
    ChildRequestSettled,
    UnreadableRecord,
    RecordWithheld,
    PlanUpdated,
    GoalUpdated,
    Warning,
    RequestRetry,
    ProviderStartFailed,
    Error,
    UsageLimitReached,
    SessionClosed
}

public sealed record AgentEvent(AgentKind Kind, JsonObject Fields)
{
    public JsonObject ToJson()
    {
        var data = (JsonObject)Fields.DeepClone();
        data["type"] = JsonNamingPolicy.SnakeCaseLower.ConvertName(Kind.ToString());
        return data;
    }
}

public enum SessionVerb
{
    SendTurn,
    RetryTurn,
    Interrupt,
    RespondApproval,
    RespondUserInput,
    Steer,
    SetOption,
    StopBackgroundTask,
    MoveTo,
    RespondWorktree,
    MoveToBackground,
    ApplySettings,
    Rewind,
    PreviewRewind,
    UndoRewind,
    Compact,
    SetGoal,
    ClearGoal,
    ReadAccountUsage,
    Shutdown
}

public sealed record SessionCommand(SessionVerb Kind, JsonObject Fields);

public sealed record McpEndpoint(string Name, Uri Url, string Bearer, IReadOnlyList<string>? Tools = null);

public sealed record ProviderLaunch(string SessionId, string Provider, string Cwd,
    string? Model = null, string? ProfileId = null, string? AcpAgentId = null, string? ResumeId = null,
    JsonArray? Options = null, IReadOnlyList<McpEndpoint>? Servers = null, string? Instructions = null,
    JsonObject? Extras = null);

public partial interface IProviderRuntime
{
    Task<IProviderSession> StartAsync(ProviderLaunch launch, Action<AgentEvent> emit, CancellationToken cancel);
    Task<string> GenerateAsync(ProviderLaunch launch, string prompt, CancellationToken cancel);
    JsonObject Snapshot(HostPeer peer);
}

public partial interface IProviderSession : IAsyncDisposable
{
    Task SendAsync(SessionCommand command, CancellationToken cancel);
    void ForceStop();
}

public partial interface ISessionDriver
{
    void Restore(SessionState session);
    void Receive(SessionState session, AgentEvent message);
    Task StopAsync(SessionState session, CancellationToken cancel);
}

public partial interface IToolRuntime
{
    Task<IReadOnlyList<McpEndpoint>> AttachAsync(SessionState session, CancellationToken cancel);
    Task DetachAsync(string sessionId);
}

public partial interface IWorkspaceGit
{
    Task<JsonObject> CreateWorktreeAsync(SessionState session, string? branch, CancellationToken cancel);
    Task RemoveWorktreeAsync(SessionState session, CancellationToken cancel);
    void Refresh(SessionState session);
}
