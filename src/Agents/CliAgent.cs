using System.Runtime.CompilerServices;

namespace Tcode;

internal sealed class CliAgent : IAgent
{
    public static string Executable(Harness provider) => provider switch
    {
        Harness.Claude => "claude",
        Harness.Codex => "codex",
        Harness.Pi => "pi",
        Harness.OpenCode => "opencode",
        Harness.Cursor => "cursor-agent",
        Harness.Grok => "grok",
        Harness.Antigravity => "agy",
        Harness.Acp => "",
        _ => throw new ArgumentOutOfRangeException(nameof(provider))
    };

    public IAsyncEnumerable<AgentEvent> Run(AgentRequest request, Approve approve, CancellationToken cancellation)
    {
        if (request.Provider is Harness.Acp or Harness.Antigravity)
            return new AcpAgent().Run(request, approve, cancellation);

        var extra = request.Arguments ?? [];
        string[] model = string.IsNullOrWhiteSpace(request.Model) ? [] : ["--model", request.Model];
        string[] arguments = request.Provider switch
        {
            Harness.Cursor or Harness.OpenCode => [.. extra, "acp"],
            Harness.Grok => ["--permission-mode", "default", "agent", .. model, .. extra, "stdio"],
            Harness.Codex => ["app-server", .. extra],
            Harness.Pi => [.. extra, "--mode", "rpc", .. model, .. Resume("--session")],
            Harness.Claude => [.. extra, "--print", "--input-format", "stream-json", "--output-format",
                "stream-json", "--include-partial-messages", "--verbose", "--permission-prompt-tool", "stdio",
                .. model, .. Resume("--resume")],
            _ => throw new ArgumentOutOfRangeException(nameof(request))
        };
        var launch = request with
        {
            Executable = string.IsNullOrWhiteSpace(request.Executable) ? Executable(request.Provider) : request.Executable,
            Arguments = arguments,
            Model = request.Provider == Harness.Grok ? null : request.Model
        };
        return request.Provider is Harness.Grok or Harness.OpenCode or Harness.Cursor
            ? new AcpAgent().Run(launch, approve, cancellation)
            : RunNative(launch, approve, cancellation);

        string[] Resume(string option) => string.IsNullOrWhiteSpace(request.SessionId) ? [] : [option, request.SessionId];
    }

    private static async IAsyncEnumerable<AgentEvent> RunNative(AgentRequest request, Approve approve,
        [EnumeratorCancellation] CancellationToken cancellation)
    {
        cancellation.ThrowIfCancellationRequested();
        using var forceStop = new CancellationTokenSource();
        using var registration = cancellation.Register(() => forceStop.CancelAfter(TimeSpan.FromSeconds(1)));
        using var process = new AgentProcess(request, forceStop.Token);
        var turn = new NativeTurn(request, process.Input, process.Output, approve);
        try
        {
            await foreach (var item in turn.Stream(cancellation).ConfigureAwait(false))
                yield return item;
            cancellation.ThrowIfCancellationRequested();
            if (!turn.Completed)
                throw new EndOfStreamException(await process.FailureAsync().ConfigureAwait(false));
        }
        finally
        {
            if (!turn.Completed && cancellation.IsCancellationRequested)
                await turn.InterruptAsync().ConfigureAwait(false);
            await process.FinishAsync().ConfigureAwait(false);
        }
    }
}
