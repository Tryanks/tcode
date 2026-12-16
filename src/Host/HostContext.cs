using System.Threading.Channels;

namespace Tcode.Host;

internal sealed class HostContext : SynchronizationContext, IAsyncDisposable
{
    private readonly Channel<(SendOrPostCallback Work, object? State)> queue =
        Channel.CreateUnbounded<(SendOrPostCallback, object?)>(new() { SingleReader = true });
    private readonly Task pump;

    internal HostContext() => pump = Task.Run(DrainAsync);

    public override void Post(SendOrPostCallback d, object? state)
    {
        if (!queue.Writer.TryWrite((d, state))) throw new ObjectDisposedException(nameof(HostContext));
    }

    internal Task<T> InvokeAsync<T>(Func<Task<T>> work)
    {
        if (Current == this) return work();
        var completion = new TaskCompletionSource<T>(TaskCreationOptions.RunContinuationsAsynchronously);
        Post(async _ =>
        {
            try { completion.SetResult(await work()); }
            catch (OperationCanceledException e) { completion.SetCanceled(e.CancellationToken); }
            catch (Exception e) { completion.SetException(e); }
        }, null);
        return completion.Task;
    }

    private async Task DrainAsync()
    {
        await foreach (var (work, state) in queue.Reader.ReadAllAsync())
        {
            var previous = Current;
            SetSynchronizationContext(this);
            try { work(state); }
            catch (Exception error) { Console.Error.WriteLine(error); }
            finally { SetSynchronizationContext(previous); }
        }
    }

    public async ValueTask DisposeAsync()
    {
        queue.Writer.TryComplete();
        await pump;
    }
}
