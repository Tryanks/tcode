namespace Tcode;

internal enum Harness { Claude, Codex, Pi, OpenCode, Cursor, Grok, Antigravity, Acp }

internal sealed record AgentImage(string Name, string MediaType, byte[] Data)
{
    internal string? ArchiveKey { get; init; }
}

internal sealed record AgentRequest(Harness Provider, string Directory, string Prompt,
    string? SessionId = null, string? Model = null, string? Executable = null, string[]? Arguments = null,
    AgentImage[]? Images = null);

internal enum EventKind { Text, Thinking, Tool, Status, Error, Session, Usage }

internal sealed record AgentEvent(EventKind Kind, string Content);

internal delegate Task<bool> Approve(string description, CancellationToken cancellation);

internal interface IAgent
{
    IAsyncEnumerable<AgentEvent> Run(AgentRequest request, Approve approve, CancellationToken cancellation);
}
