using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed class ThreadPullRequests(HostRuntime host)
{
    private IWorkspaceGit Git => host.Git ?? throw new ProtocolException("unavailable", "Source control is unavailable.");

    internal static IEnumerable<JsonObject> Visible(SessionState session)
        => Objects(session.Meta["pull_requests"]).Where(link => Text(link["source"]) != "dismissed");

    internal static bool SameKey(JsonNode? a, JsonNode? b)
        => a is JsonObject && b is JsonObject && Text(a["host"]) == Text(b["host"])
            && Text(a["repository"]) == Text(b["repository"]) && Number(a["number"]) == Number(b["number"]);

    internal static string Key(JsonNode? key) => $"{key?["host"]}/{key?["repository"]}#{key?["number"]}";

    private JsonObject Listing(SessionState session)
    {
        var positions = new Dictionary<string, JsonObject>();
        var chains = new JsonArray();
        foreach (var group in Objects(Git.PullRequestGroups(session)))
        {
            var kind = group.Required("kind");
            var keys = Objects(group["keys"]).ToArray();
            var numbers = new JsonArray();
            for (var i = 0; i < keys.Length; i++)
            {
                var key = keys[i];
                numbers.Add(Number(key["number"]));
                if (keys.Length > 1)
                    positions[Key(key)] = new() { ["kind"] = kind, ["position"] = i + 1, ["size"] = keys.Length };
            }
            chains.Add(new JsonObject { ["kind"] = kind, ["numbers"] = numbers });
        }
        var rows = new JsonArray();
        foreach (var link in Visible(session))
        {
            var snapshot = link["snapshot"];
            var key = link["key"]!.AsObject();
            var row = (JsonObject)key.DeepClone();
            row["url"] = Text(link["url"]);
            row["source"] = Text(link["source"]);
            row["state"] = snapshot?["state"]?.DeepClone();
            row["title"] = Text(snapshot?["title"]);
            row["headBranch"] = Text(snapshot?["head_branch"]);
            row["baseBranch"] = Text(snapshot?["base_branch"]);
            row["isDraft"] = snapshot?["is_draft"]?.DeepClone();
            row["stack"] = positions.GetValueOrDefault(Key(key));
            rows.Add(row);
        }
        return new() { ["pullRequests"] = rows, ["chains"] = chains };
    }

    private HostPeer Allowed(SessionState session)
    {
        var peer = host.CallerPeer(session);
        if (peer.SpaceId is not null && !Flag(peer.Policy?["git_remote"]))
            throw new ProtocolException("out_of_scope", "This space does not allow pull requests.");
        return peer;
    }

    public async Task<JsonObject> InvokeAsync(SessionState session, string tool, JsonObject args, CancellationToken cancel)
    {
        var original = Allowed(session);
        if (tool == "list_thread_pull_requests") return Listing(session);
        var target = await Git.ResolvePullRequestAsync(session, args, cancel);
        var peer = Allowed(session);
        if (host.Session(session.Id) != session || original.SpaceId != peer.SpaceId)
            throw new ProtocolException("out_of_scope", "The thread changed during the operation.");
        var key = target["key"]!.AsObject();
        var answer = (JsonObject)key.DeepClone();
        var url = target.Required("url");
        answer["url"] = url;
        var previous = Visible(session).FirstOrDefault(link => SameKey(link["key"], key));
        var command = new JsonObject { ["session_id"] = session.Id, ["source"] = "agent" };
        switch (tool)
        {
            case "link_pull_request":
            case "unlink_pull_request":
                bool link = tool == "link_pull_request";
                if (link) command["reference"] = url;
                else command["key"] = key.DeepClone();
                await host.InvokeAsync(peer, "command", tool, command, cancel);
                answer["alreadyLinked"] = link && previous is not null;
                answer["wasLinked"] = !link && previous is not null;
                break;
            case "watch_pull_request":
            case "unwatch_pull_request":
                command["key"] = key.DeepClone();
                command["watching"] = tool == "watch_pull_request";
                answer["wasWatching"] = previous?["watch"] is not null;
                await host.InvokeAsync(peer, "command", "watch_pull_request", command, cancel);
                answer["watching"] = Visible(session).Any(l => SameKey(l["key"], key) && l["watch"] is not null);
                answer["paused"] = Flag(session.Meta["pull_request_watches_paused"]);
                break;
            default: throw new ProtocolException("unknown_tool", "Unknown pull request tool.");
        }
        return answer;
    }
}
