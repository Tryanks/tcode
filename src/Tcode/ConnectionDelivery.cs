using System.Collections.Concurrent;
using System.Text.Json.Nodes;

namespace Tcode;

internal sealed partial class Connection
{
    internal sealed class Delivery
    {
        private sealed record Awaiting(JsonObject Command, TaskCompletionSource<JsonNode?> Result);

        private readonly SemaphoreSlim gate = new(1, 1);
        private readonly ConcurrentDictionary<string, Awaiting> waiting = new();
        private readonly List<Task> replays = [];
        private bool stopped;
        private Connection? active;
        private Action<string>? onError;

        internal string? PendingSession { get; private set; }

        internal async Task Attach(Connection connection, Action<string>? report)
        {
            await gate.WaitAsync(connection.lifetime.Token).ConfigureAwait(false);
            try
            {
                var saved = await connection.OutboxAsync(new() { ["op"] = "list" }, connection.lifetime.Token).ConfigureAwait(false);
                var commands = new Dictionary<string, JsonObject>();
                foreach (var entry in saved?["entries"] as JsonArray ?? [])
                {
                    if (entry?["command"] is not JsonObject command || command["type"] == null || (string?)entry["key"] is not { Length: > 0 } key)
                        throw new InvalidDataException("Invalid saved command.");
                    commands.Add(key, command);
                }
                PendingSession = LastSession(commands.Values);
                foreach (var request in waiting) commands.TryAdd(request.Key, request.Value.Command);
                active = connection;
                stopped = false;
                onError = report;
                foreach (var (key, command) in commands) Replay(connection, key, command);
            }
            finally { gate.Release(); }
        }

        internal static string? LastSession(IEnumerable<JsonObject> commands)
        {
            string? last = null;
            foreach (var command in commands)
                if ((string?)command["type"] != "mark_session_read" &&
                    command["content"] is JsonObject content && content["session_id"] is JsonValue id &&
                    id.TryGetValue<string>(out var text) && !string.IsNullOrWhiteSpace(text))
                    last = text;
            return last;
        }

        internal async Task<JsonNode?> Send(string hostId, string type, JsonNode? content, CancellationToken cancel)
        {
            var key = Guid.NewGuid().ToString("N");
            var command = Tagged(type, content);
            Task<JsonNode?> response;
            await gate.WaitAsync(cancel).ConfigureAwait(false);
            try
            {
                if (stopped) return null;
                var connection = active is { Closed: false } live ? live : null;
                if (connection == null && active is { CanRetry: false })
                    throw new IOException("Pair with this machine again before sending a command.");
                var put = new JsonObject { ["op"] = "put", ["key"] = key, ["command"] = command.DeepClone() };
                JsonNode? saved;
                try
                {
                    saved = connection == null ? null : await connection.OutboxAsync(put, cancel).ConfigureAwait(false);
                }
                catch (Exception failure) when (connection?.Closed == true && failure is IOException or ObjectDisposedException)
                {
                    saved = null;
                }
                if (saved == null)
                {
                    cancel.ThrowIfCancellationRequested();
                    saved = await StoreWhileOffline(string.IsNullOrEmpty(hostId) ? "local" : hostId, put).ConfigureAwait(false);
                }
                if (saved?["error"] is { } error) throw new IOException(error.ToString());
                if ((bool?)saved?["saved"] != true)
                {
                    if (connection == null) throw new IOException("This operation requires a connection.");
                    response = connection.RequestCoreAsync("command", type, content, cancel, null, null);
                }
                else
                {
                    var result = new TaskCompletionSource<JsonNode?>(TaskCreationOptions.RunContinuationsAsynchronously);
                    waiting[key] = new(command, result);
                    if (connection != null) Replay(connection, key, command);
                    response = result.Task;
                }
            }
            finally { gate.Release(); }
            try { return await response.WaitAsync(cancel).ConfigureAwait(false); }
            finally { waiting.TryRemove(key, out _); }
        }

        internal void RejectAwaiting(Exception error)
        {
            foreach (var request in waiting.Values) request.Result.TrySetException(error);
        }

        internal async Task FinishAsync(Connection? current = null)
        {
            try
            {
                if (current != null) await current.DisposeAsync().ConfigureAwait(false);
            }
            finally { await DrainAsync().ConfigureAwait(false); }
        }

        private async Task DrainAsync()
        {
            await gate.WaitAsync().ConfigureAwait(false);
            try
            {
                stopped = true;
                await Task.WhenAll(replays).ConfigureAwait(false);
                replays.Clear();
                foreach (var request in waiting.Values) request.Result.TrySetCanceled();
            }
            finally { gate.Release(); }
        }

        private void Replay(Connection connection, string key, JsonObject command)
        {
            replays.RemoveAll(static task => task.IsCompleted);
            replays.Add(ReplayAsync(connection, key, command, onError));
        }

        private async Task ReplayAsync(Connection connection, string key, JsonObject command, Action<string>? report)
        {
            try
            {
                var result = await connection.RequestCoreAsync("command", (string)command["type"]!, command["content"],
                    connection.lifetime.Token, null, key).ConfigureAwait(false);
                if (waiting.TryGetValue(key, out var request)) request.Result.TrySetResult(result);
            }
            catch (Rejected error)
            {
                if (waiting.TryGetValue(key, out var request)) request.Result.TrySetException(error);
                else report?.Invoke(error.Message);
            }
            catch (OperationCanceledException) when (connection.lifetime.IsCancellationRequested) { }
            catch (Exception error)
            {
                report?.Invoke(error.Message);
                if (!connection.CanRetry && waiting.TryGetValue(key, out var request))
                    request.Result.TrySetException(error);
            }
        }
    }
}
