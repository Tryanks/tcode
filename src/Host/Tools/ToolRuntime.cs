using System.Text.Json.Nodes;

namespace Tcode.Host;

public partial interface ISessionDriver
{
    Task<JsonArray> ReadAgentAttachmentsAsync(HostPeer peer, JsonArray paths, CancellationToken cancel);
    Task MoveAgentThreadAsync(SessionState target, HostPeer peer, string projectId, string cwd, bool ownTurn,
        CancellationToken cancel);
    Task<SessionState> StartAgentThreadAsync(SessionState caller, HostPeer peer, JsonObject options,
        CancellationToken cancel);
    Task SendAutomatedAsync(SessionState target, HostPeer peer, string text, string origin,
        JsonNode mode, JsonArray attachments, CancellationToken cancel);
}

public partial interface IWorkspaceGit
{
    Task<JsonObject> ResolvePullRequestAsync(SessionState session, JsonObject target, CancellationToken cancel);
    JsonArray PullRequestGroups(SessionState session);
}

public partial interface IRemoteRuntime
{
    bool HasMachineLink { get; }
    Task<JsonObject> InvokeControlAsync(SessionState caller, string tool, JsonObject args, CancellationToken cancel);
}

public partial interface IToolRuntime
{
    void CloseSessionTerminals(SessionState session, bool deleting);
    void CancelOperations(string sessionId);
    void RecordSelfSettlement(SessionState session, string quote);
    void PullRequestChanged(SessionState session);
    void RefreshWatches(SessionState session);
    void RefreshDisclosure(SessionState session);
    string? LaunchInstructions(SessionState session, string? collaborationBrief);
    string? TerminalOwner(long terminalId);
    int OpenTerminalCount(string projectId, IReadOnlySet<string> sessionIds);
    bool HasLiveTerminals(string sessionId);
    Task<JsonObject> IncomingControlAsync(HostPeer peer, string callerId, string tool, JsonObject args,
        CancellationToken cancel);
}
