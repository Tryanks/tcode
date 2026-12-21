using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed record OriginalData(Stream Input, long Length, string? Mime = null, int? Width = null, int? Height = null)
    : IAsyncDisposable
{
    public ValueTask DisposeAsync() => Input.DisposeAsync();
}

public interface IOriginalSource
{
    Task<OriginalData> OpenAsync(HostPeer peer, JsonObject target, CancellationToken cancel);
}

public interface IHostPersistence
{
    JsonObject? StorageMigration { get; }
    void RecheckSpace();
    Task FlushAsync(CancellationToken cancel);
}

public partial interface IRemoteRuntime
{
    bool AllowsTurn(SessionState session, string? spaceId);
    JsonObject? Policy(string? spaceId);
    void FitDraft(SessionState session, HostPeer peer);
    HostPeer? GetSpacePeer(string spaceId);
    void RemoteChildChanged(SessionState child);
}

public partial interface IWorkspaceGit
{
    Task<JsonObject> HandleWorktreeAsync(SessionState session, JsonObject request, CancellationToken cancel);
    Task RepairWorktreesAsync(string root, IReadOnlyList<string> paths, CancellationToken cancel);
    Task CleanupUploadsAsync(string sessionId, CancellationToken cancel);
}

public partial interface ISessionDriver
{
    void Refresh(SessionState session);
    void RefreshPolicy();
    Task SendWakeAsync(SessionState session, string id, string text, JsonObject key, CancellationToken cancel);
    Task SendAgentAsync(SessionState session, string text, string? spaceId, CancellationToken cancel);
    Task StartChildAsync(SessionState child, string text, string? spaceId, CancellationToken cancel);
}

public sealed partial class HostRuntime
{
    private readonly SemaphoreSlim secretLock = new(1, 1);
    private long operationId;

    public IRemoteRuntime? Remote { get; set; }
    public IOriginalSource? Originals { get; set; }
    public IHostPersistence? Persistence { get; set; }
    public long NextOperationId() => Interlocked.Increment(ref operationId);

    public Task FlushAsync(CancellationToken cancel = default)
        => Persistence?.FlushAsync(cancel) ?? Task.CompletedTask;

    public Task<OriginalData> OpenOriginalAsync(HostPeer peer, JsonObject target, CancellationToken cancel = default)
        => OnHostAsync(() => (Originals ?? throw new ProtocolException("unavailable", "No original source is registered."))
            .OpenAsync(peer, target, cancel));

    public void Notify(string kind, JsonObject payload, string? sessionId = null)
        => Publish("runtime_events", Wire.Tag("runtime", Wire.Tag(kind, payload)),
            sub => sub.Peer.Full || sessionId is not null && Sessions.TryGetValue(sessionId, out var session)
                && sub.Peer.SpaceId is not null && sub.Peer.AllowsProject(session.ProjectId));

    private string SecretsPath => Path.Combine(DataDirectory, "secrets.json");

    public async Task<JsonObject> ReadSecretsAsync()
    {
        try
        {
            await using var stream = new FileStream(SecretsPath, FileMode.Open, FileAccess.Read,
                FileShare.Read | FileShare.Delete, 4096, FileOptions.Asynchronous);
            return await JsonNode.ParseAsync(stream) as JsonObject
                ?? throw new InvalidDataException("Invalid account secrets.");
        }
        catch (FileNotFoundException) { return new(); }
    }

    public async Task UpdateSecretsAsync(Action<JsonObject> mutate)
    {
        await secretLock.WaitAsync(Stopping);
        try
        {
            var secrets = await ReadSecretsAsync();
            mutate(secrets);
            await PrivateFile.WriteAsync(SecretsPath, secrets.ToJsonString(), Stopping);
        }
        finally { secretLock.Release(); }
    }
}

internal static class PrivateFile
{
    internal static async Task WriteAsync(string path, string text, CancellationToken cancel)
    {
        var temporary = $"{path}.{Guid.NewGuid():N}.tmp";
        var options = new FileStreamOptions
        {
            Access = FileAccess.Write, Mode = FileMode.CreateNew, Share = FileShare.None,
            Options = FileOptions.Asynchronous | FileOptions.WriteThrough
        };
        if (!OperatingSystem.IsWindows()) options.UnixCreateMode = UnixFileMode.UserRead | UnixFileMode.UserWrite;
        try
        {
            await using (var output = new FileStream(temporary, options))
            {
                await output.WriteAsync(System.Text.Encoding.UTF8.GetBytes(text), cancel);
                await output.FlushAsync(cancel);
            }
            File.Move(temporary, path, overwrite: true);
        }
        finally { File.Delete(temporary); }
    }
}
