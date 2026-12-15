using System.Text.Json.Nodes;
using Fuju;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed class PaletteSearch
    {
        private readonly Signal<Dictionary<Workspace, Results>> pages = new([]);
        private CancellationTokenSource? queryLifetime;

        internal PaletteSearch(CancellationToken lifetime) => lifetime.Register(Cancel);

        private void Cancel()
        {
            queryLifetime?.Cancel();
            queryLifetime?.Dispose();
            queryLifetime = null;
        }

        internal Results? For(Workspace host) =>
            pages.Value.TryGetValue(host, out var page) && page.Current ? page : null;

        internal void Search(string query, IReadOnlyList<Workspace> hosts)
        {
            Cancel();
            var next = new Dictionary<Workspace, Results>();
            if (query.Length > 0 && !query.StartsWith('>'))
            {
                queryLifetime = new();
                foreach (var host in hosts)
                    if (host.Online && host.connection is { Closed: false } client)
                    {
                        var page = new Results(host, client, host.threadAccessRevision, query, queryLifetime.Token);
                        next[host] = page;
                        _ = page.Start();
                    }
            }
            pages.Value = next;
        }

        internal sealed class Results(Workspace host, Connection client, int access, string query, CancellationToken cancel)
        {
            private const int MessageCount = 50;
            private readonly Signal<JsonNode?> titles = new(null);
            private readonly Signal<JsonNode?> messages = new(null);
            private readonly Signal<string?> error = new(null);
            private readonly Signal<string?> titleError = new(null);
            private bool retrieving;
            private int limit = MessageCount;

            internal bool Current => !cancel.IsCancellationRequested && host.Online && host.Current(client) &&
                host.threadAccessRevision == access;
            internal IEnumerable<JsonNode> Settled => Entries(titles.Value?["sessions"]);
            internal IEnumerable<JsonNode> Hits => Entries(messages.Value?["hits"]);
            internal bool HasMore => Flag(messages.Value, "truncated") && messages.Value?["hits"] is JsonArray hits &&
                hits.Count >= limit;
            internal string Warning => error.Value ?? titleError.Value ?? string.Join("; ", Entries(messages.Value?["unreadable"]));

            internal async Task Start()
            {
                try { await Task.Delay(150, cancel).ConfigureAwait(false); }
                catch (OperationCanceledException) { return; }
                await Task.WhenAll(Fetch(true, 20), Fetch(false, MessageCount)).ConfigureAwait(false);
            }

            internal void More()
            {
                if (!Current || !HasMore || retrieving || limit > int.MaxValue - MessageCount) return;
                retrieving = true;
                _ = Fetch(false, limit + MessageCount);
            }

            private async Task Fetch(bool settled, int count)
            {
                JsonNode? content = null;
                string? problem = null;
                try
                {
                    var response = await client.RequestAsync("query", settled ? "find_settled_sessions" : "search_session_content",
                        new JsonObject { ["query"] = query, ["limit"] = count }, cancel).ConfigureAwait(false);
                    content = response?["content"];
                }
                catch (OperationCanceledException) when (cancel.IsCancellationRequested || client.Closed) { return; }
                catch (Exception ex) { problem = ex.Message; }
                if (cancel.IsCancellationRequested) return;
                host.window.Post(() =>
                {
                    if (!Current) return;
                    if (settled)
                    {
                        titleError.Value = problem;
                        titles.Value = content;
                        return;
                    }
                    retrieving = false;
                    error.Value = problem;
                    if (content == null) return;
                    limit = count;
                    messages.Value = content;
                });
            }
        }
    }
}
