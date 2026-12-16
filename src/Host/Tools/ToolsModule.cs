using System.Text.Json.Nodes;
using Tcode.Host.Computer;

namespace Tcode.Host;

public sealed class ToolsModule : IHostModule, IToolRuntime, IAsyncDisposable
{
    private TerminalWorkspaces terminals = null!;
    private TerminalCommandFeed commands = null!;
    private DevelopmentServers servers = null!;
    private ControlTools control = null!;
    private ThreadPullRequests pullRequests = null!;
    private ComputerTools computer = null!;
    private McpBindings bindings = null!;
    internal PreviewBroker Browser { get; private set; } = null!;

    public static Task<string> ComputerUseSmokeAsync(CancellationToken cancel = default, int? processId = null) =>
        ComputerTools.SmokeAsync(cancel, processId);

    public void Register(HostRuntime host)
    {
        host.Tools = this;
        terminals = new(host);
        commands = new(host);
        Browser = new(host);
        servers = new(host);
        control = new(host, terminals);
        pullRequests = new(host);
        computer = new(host);
        bindings = new(host, Dispatch);

        async Task<McpReply> Dispatch(SessionState session, string tool, JsonObject args, CancellationToken cancel)
        {
            if (tool == "visualize") return McpReply.Data(await StaticVisual.ShowAsync(host, session, args, cancel));
            if (tool.StartsWith("preview_", StringComparison.Ordinal))
            {
                var response = await Browser.InvokeAsync(session, tool, args, cancel);
                return response["Image"] is JsonObject image
                    ? new(new JsonArray(McpReply.Image(image.Required("data_base64"), image.Required("mime"))))
                    : McpReply.Data(response["Json"]);
            }
            if (McpComputerUse.Tools.Any(t => t.Name == tool)) return await computer.InvokeAsync(session, tool, args, cancel);
            if (McpPullRequests.Tools.Any(t => t.Name == tool))
                return McpReply.Data(await pullRequests.InvokeAsync(session, tool, args, cancel));
            return McpReply.Data(await control.InvokeAsync(session, tool, args, cancel));
        }
    }

    public Task<IReadOnlyList<McpEndpoint>> AttachAsync(SessionState session, CancellationToken cancel)
        => bindings.AttachAsync(session, cancel);

    public Task DetachAsync(string sessionId)
    {
        bindings.Detach(sessionId);
        Browser.Cancel(sessionId);
        computer.Remove(sessionId);
        return Task.CompletedTask;
    }

    public void CancelOperations(string sessionId)
    {
        bindings.Cancel(sessionId);
        Browser.Cancel(sessionId);
    }

    public void CloseSessionTerminals(SessionState session, bool deleting)
    {
        terminals.CloseSession(session, deleting);
        if (deleting)
        {
            bindings.Detach(session.Id);
            Browser.Remove(session.Id);
            computer.Remove(session.Id);
        }
    }

    public void RecordSelfSettlement(SessionState session, string quote) => control.RecordSelfSettlement(session, quote);
    public void PullRequestChanged(SessionState session) => control.PullRequestChanged(session);
    public void RefreshWatches(SessionState session) => control.RefreshWatches(session);
    public void RefreshDisclosure(SessionState session) => bindings.RefreshDisclosure(session);
    public string? LaunchInstructions(SessionState session, string? collaborationBrief)
        => bindings.Instructions(session, collaborationBrief);
    public string? TerminalOwner(long terminalId) => terminals.Owner(terminalId);
    public int OpenTerminalCount(string projectId, IReadOnlySet<string> sessionIds) => terminals.OpenCount(projectId, sessionIds);
    public bool HasLiveTerminals(string sessionId) => terminals.HasLive(sessionId);
    public Task<JsonObject> IncomingControlAsync(HostPeer peer, string callerId, string tool, JsonObject args,
        CancellationToken cancel) => control.IncomingAsync(peer, callerId, tool, args, cancel);

    public async ValueTask DisposeAsync()
    {
        await bindings.DisposeAsync();
        computer.Dispose();
        await control.DisposeAsync();
        Browser.Dispose();
        await servers.DisposeAsync();
        await commands.DisposeAsync();
        await terminals.DisposeAsync();
    }
}
