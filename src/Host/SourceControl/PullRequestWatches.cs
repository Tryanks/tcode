using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SourceControlModule
{
    private static ProtocolException RefuseWatch(string message) => new("pull_request_watch_refused", message);

    private JsonObject WatchPull(HostCall call)
    {
        var session = host.Session(call.SessionId);
        var key = PullKey.Parse(call.Args["key"]);
        var link = PullRequestLinks.Find(session, key);
        if (call.Args["watching"] == null) throw RefuseWatch("Choose whether to watch this pull request.");
        if (!(bool)call.Args["watching"]!)
        {
            readFailures.Remove((session.Id, key));
            if (link?.Remove("watch") == true)
            {
                host.SessionsDriver?.DiscardWakes(session, key.ToJson());
                PullChanged(session);
            }
            return Wire.Unit();
        }
        if (session.Meta["parent_session_id"] != null || session.Meta["native_subagent"] != null)
            throw RefuseWatch("A subagent cannot watch pull requests. The parent thread owns the pull request.");
        if (session.Meta["archived_at"] != null) throw RefuseWatch("This thread is archived.");
        if (PullRequestLinks.Settled(session)) throw RefuseWatch("Unsettle the thread before starting a new watch.");
        if ((string?)link?["snapshot"]?["state"] == "merged") throw RefuseWatch("The pull request is merged.");
        if (link?["watch"] != null && (bool?)link["watch"]?["pending_wake"]?["last"] != true) return Wire.Unit();
        if (link == null)
        {
            if ((string?)call.Args["source"] != "agent") throw RefuseWatch("This pull request is not linked.");
            var hosts = new ForgeHosts(host.Settings);
            var repository = hosts.Selector(key.Host, key.Repository);
            key = repository.Key(key.Number);
            PullRequestLinks.Add(session, key, key.Page(repository.Kind), "agent", restore: true);
            link = PullRequestLinks.Find(session, key)!;
        }
        var started = DateTimeOffset.UtcNow.ToString("yyyy-MM-dd'T'HH:mm:ss.fff'Z'", CultureInfo.InvariantCulture);
        link["watch"] = new JsonObject
        {
            ["started_at"] = started, ["head_sha"] = null, ["failed_checks"] = new JsonArray(),
            ["passed"] = false, ["passed_checks"] = new JsonArray(), ["remarks_through"] = started,
            ["remark_ids"] = new JsonArray(), ["conflicting"] = false, ["wakes"] = 0
        };
        PullChanged(session);
        RequestPull(key);
        return Wire.Unit();
    }

    private JsonObject PauseWatches(HostCall call)
    {
        var session = host.Session(call.SessionId);
        var paused = (bool?)call.Args["paused"] ?? throw RefuseWatch("Missing pause state.");
        session.Meta["pull_request_watches_paused"] = paused;
        if (paused) host.SessionsDriver?.DiscardWakes(session, null);
        else
            foreach (var link in PullRequestLinks.Visible(session).Where(link => link["watch"] != null))
                RequestPull(PullKey.Parse(link["key"]));
        PullChanged(session);
        return Wire.Unit();
    }

    public void AcknowledgeWake(SessionState session, string id, JsonObject key, string text)
    {
        var pull = PullKey.Parse(key);
        var link = PullRequestLinks.Find(session, pull);
        if (link?["watch"] is not JsonObject watch || watch["pending_wake"] is not JsonObject pending ||
            (string?)pending["id"] != id) return;
        var message = pending.Required("text");
        if (message == text)
        {
            watch.Remove("pending_wake");
            if ((bool?)pending["last"] == true) link.Remove("watch");
        }
        else if (message.StartsWith(text + "\n\n", StringComparison.Ordinal))
        {
            pending["text"] = message[(text.Length + 2)..];
            pending["id"] = Guid.NewGuid().ToString("D");
            Track(DeliverWakeAsync(session, pull, pending));
        }
        else return;
        PullChanged(session);
    }

    private static bool Paused(SessionState session)
        => session.Meta["archived_at"] != null || session.Meta["parent_session_id"] != null ||
           (bool?)session.Meta["pull_request_watches_paused"] == true || PullRequestLinks.Settled(session);

    private async Task DeliverWakeAsync(SessionState session, PullKey key, JsonObject pending)
    {
        if (host.SessionsDriver == null || Paused(session)) return;
        try
        {
            await host.SessionsDriver.SendWakeAsync(session, pending.Required("id"), pending.Required("text"),
                key.ToJson(), host.Stopping);
        }
        catch (OperationCanceledException) when (host.Stopping.IsCancellationRequested) { }
        catch (Exception ex) { Console.Error.WriteLine($"Cannot deliver pull request notification for {key}: {ex.Message}"); }
    }
}
