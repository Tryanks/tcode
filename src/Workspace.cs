using System.Threading.Channels;

namespace Tcode;

internal sealed record Permission(Guid Id, string Description);
internal sealed record View(Library Data, IReadOnlyDictionary<Guid, Permission?> Active, string? StorageError);

internal sealed class Workspace : IDisposable
{
    private sealed class Run
    {
        public CancellationTokenSource Stop { get; } = new();
        public Task Worker { get; set; } = Task.CompletedTask;
        public Permission? Permission;
        public TaskCompletionSource<bool>? Reply;
    }

    private readonly Lock gate = new();
    private readonly Dictionary<Guid, Run> running = [];
    private readonly LibraryStore store;
    private readonly IAgent agent;
    private readonly Channel<bool> writes = Channel.CreateBounded<bool>(1);
    private readonly Task writer;
    private readonly IDisposable lease;
    private Library data;
    private string? error;
    private bool disposed;
    public event Action? Changed;

    public Workspace(LibraryStore store, IAgent agent)
    {
        this.store = store;
        this.agent = agent;
        lease = store.Lock();
        try { data = store.Read(); }
        catch { lease.Dispose(); throw; }
        writer = Task.Run(Save);
    }

    public View Snapshot()
    {
        lock (gate) return new(data, running.ToDictionary(kv => kv.Key, kv => kv.Value.Permission), error);
    }

    private async Task Save()
    {
        while (await writes.Reader.WaitToReadAsync())
        {
            await Task.Delay(120);
            writes.Reader.TryRead(out _);
            Library snapshot;
            lock (gate) snapshot = data;
            string? failure = null;
            try { store.Write(snapshot); }
            catch (Exception ex) { failure = ex.Message; }
            lock (gate)
            {
                if (error == failure) continue;
                error = failure;
            }
            if (failure != null) Console.Error.WriteLine(failure);
            Changed?.Invoke();
        }
    }

    private void Notify()
    {
        writes.Writer.TryWrite(true);
        Changed?.Invoke();
    }

    public void SetDefault(Profile profile)
    {
        lock (gate) data = data with
        {
            DefaultAgent = profile.Provider,
            Profiles = [profile, .. data.Profiles.Where(p => p.Provider != profile.Provider)]
        };
        Notify();
    }

    public string Open(string path)
    {
        var directory = Path.TrimEndingDirectorySeparator(Path.GetFullPath(path));
        if (!Directory.Exists(directory)) throw new DirectoryNotFoundException(directory);
        var comparison = OperatingSystem.IsWindows() ? StringComparison.OrdinalIgnoreCase : StringComparison.Ordinal;
        lock (gate)
        {
            directory = data.Projects.FirstOrDefault(p => p.Equals(directory, comparison)) ?? directory;
            data = data with { Projects = [directory, .. data.Projects.Where(p => p != directory)] };
        }
        Notify();
        return directory;
    }

    public Guid Create(string directory, Profile profile, string prompt, AgentImage[]? images = null)
    {
        if (images is not { Length: > 0 }) ArgumentException.ThrowIfNullOrWhiteSpace(prompt);
        var title = prompt.Trim().Split('\n')[0].Trim();
        if (title.Length == 0) title = images![0].Name;
        if (title.Length > 72) title = title[..(char.IsHighSurrogate(title[71]) ? 71 : 72)] + "…";
        var thread = new Conversation(Guid.NewGuid(), directory, title, profile);
        lock (gate)
        {
            if (!data.Projects.Contains(directory)) throw new ArgumentException("Open a project first.");
            data = data with { Threads = [thread, .. data.Threads] };
            Start(thread, new Message(Guid.NewGuid(), "user", prompt, images));
        }
        Notify();
        return thread.Id;
    }

    public void Send(Guid id, string prompt, AgentImage[]? images = null)
    {
        if (string.IsNullOrWhiteSpace(prompt) && images is not { Length: > 0 }) return;
        var message = new Message(Guid.NewGuid(), "user", prompt, images);
        lock (gate)
        {
            if (data.Find(id) is not { Archived: false } thread) return;
            if (running.ContainsKey(id)) data = data.Replace(thread with { Queue = [.. thread.Queue, message] });
            else Start(thread, message);
        }
        Notify();
    }

    public void Rename(Guid id, string title)
    {
        if (string.IsNullOrWhiteSpace(title)) return;
        Edit(id, t => t with { Title = title.Trim() });
    }

    public void Pin(Guid id) => Edit(id, t => t with { Pinned = !t.Pinned });

    public void Archive(Guid id, bool value) =>
        Edit(id, t => running.ContainsKey(id) ? t : t with { Archived = value });

    public void Dequeue(Guid id, Guid messageId, bool send)
    {
        lock (gate)
        {
            if (data.Find(id) is not { } thread || (send && (thread.Archived || running.ContainsKey(id)))) return;
            if (thread.Queue.FirstOrDefault(m => m.Id == messageId) is not { } prompt) return;
            thread = thread with { Queue = thread.Queue.Where(m => m.Id != messageId).ToArray() };
            if (send) Start(thread, prompt);
            else data = data.Replace(thread);
        }
        Notify();
    }

    private void Edit(Guid id, Func<Conversation, Conversation> edit)
    {
        lock (gate)
        {
            if (disposed || data.Find(id) is not { } thread) return;
            data = data.Replace(edit(thread));
        }
        Notify();
    }

    public void Stop(Guid id)
    {
        lock (gate) if (running.TryGetValue(id, out var run)) _ = run.Stop.CancelAsync();
    }

    public void Respond(Guid id, Guid permission, bool allow)
    {
        lock (gate)
        {
            if (!running.TryGetValue(id, out var run) || run.Permission?.Id != permission) return;
            run.Reply!.TrySetResult(allow);
        }
    }

    private async Task<bool> Decide(Guid id, Run run, string description, CancellationToken cancellation)
    {
        var reply = new TaskCompletionSource<bool>(TaskCreationOptions.RunContinuationsAsynchronously);
        lock (gate)
        {
            if (disposed || run.Permission != null || run.Stop.IsCancellationRequested) return false;
            run.Permission = new(Guid.NewGuid(), description);
            run.Reply = reply;
        }
        Changed?.Invoke();
        using var registration = run.Stop.Token.Register(() => reply.TrySetResult(false));
        using var other = cancellation.Register(() => reply.TrySetResult(false));
        bool allowed = await reply.Task;
        lock (gate)
        {
            run.Permission = null;
            run.Reply = null;
        }
        Edit(id, t => t.Add("status", (allowed ? "Allowed: " : "Denied: ") + description));
        return allowed;
    }

    private void Start(Conversation thread, Message prompt)
    {
        ObjectDisposedException.ThrowIf(disposed, this);
        var run = new Run();
        running.Add(thread.Id, run);
        data = data.Replace(thread with { Messages = [.. thread.Messages, prompt], Interrupted = true, Updated = DateTimeOffset.UtcNow });
        run.Worker = Task.Run(() => Execute(thread, prompt, run));
    }

    private async Task Execute(Conversation thread, Message prompt, Run run)
    {
        var id = thread.Id;
        var profile = thread.Agent;
        var request = new AgentRequest(profile.Provider, thread.Directory, prompt.Text, thread.Session,
            profile.Model, profile.Executable, profile.Arguments, prompt.Images);
        bool failed = false;
        try
        {
            await foreach (var item in agent.Run(request, (text, token) => Decide(id, run, text, token), run.Stop.Token))
            {
                run.Stop.Token.ThrowIfCancellationRequested();
                failed |= item.Kind == EventKind.Error;
                Edit(id, t => t.Append(item));
            }
        }
        catch (Exception ex)
        {
            failed = true;
            if (!run.Stop.IsCancellationRequested) Edit(id, t => t.Add("error", ex.Message));
        }
        finally
        {
            lock (gate)
            {
                running.Remove(id);
                run.Reply?.TrySetResult(false);
                if (!disposed)
                {
                    var current = data.Find(id)! with { Interrupted = false };
                    if (run.Stop.IsCancellationRequested) current = current.Add("status", "Stopped");
                    data = data.Replace(current);
                    if (!failed && !run.Stop.IsCancellationRequested && current.Queue.Length > 0)
                        Start(current with { Queue = current.Queue[1..] }, current.Queue[0]);
                }
            }
            run.Stop.Dispose();
            Notify();
        }
    }

    public void Dispose()
    {
        Task[] pending;
        lock (gate)
        {
            if (disposed) return;
            disposed = true;
            pending = running.Values.Select(run => run.Worker).ToArray();
            foreach (var run in running.Values) _ = run.Stop.CancelAsync();
            writes.Writer.TryComplete();
        }
        try
        {
            Task.WaitAll(pending, TimeSpan.FromSeconds(3));
            writer.GetAwaiter().GetResult();
        }
        finally { lease.Dispose(); }
    }
}
