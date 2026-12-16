using System.Globalization;
using System.Text.Json.Nodes;

namespace Tcode.Host;

internal static class PullRequestLinks
{
    internal static JsonArray Array(JsonObject parent, string name)
    {
        if (parent[name] is JsonArray current) return current;
        var added = new JsonArray();
        parent[name] = added;
        return added;
    }

    internal static IEnumerable<JsonObject> Visible(SessionState session)
        => (session.Meta["pull_requests"] as JsonArray ?? []).OfType<JsonObject>()
            .Where(link => (string?)link["source"] is not ("dismissed" or "created"));

    internal static JsonObject? Find(SessionState session, PullKey key)
        => Visible(session).FirstOrDefault(link => PullKey.Parse(link["key"]) == key);

    internal static bool Settled(SessionState session)
        => (string?)session.Meta["settled_override"] == "settled" ||
            session.Meta["settled_override"] == null && session.Meta["settled_at"] != null;

    internal static void Writable(SessionState session)
    {
        if (session.Meta["native_subagent"] != null)
            throw new ProtocolException("pull_request_failed", "This thread is read-only.");
    }

    internal static bool Add(SessionState session, PullKey key, string url, string source, bool restore)
    {
        Writable(session);
        var list = Array(session.Meta, "pull_requests");
        var existing = list.OfType<JsonObject>().FirstOrDefault(link => (string?)link["source"] != "created" &&
            PullKey.Parse(link["key"]) == key);
        if (existing != null && (!restore || (string?)existing["source"] != "dismissed")) return false;
        var link = new JsonObject
        {
            ["key"] = key.ToJson(), ["source"] = source, ["url"] = url,
            ["linked_at"] = Wire.Now / 1000, ["stack"] = new JsonObject { ["status"] = "unknown" }
        };
        if (existing == null) list.Add(link);
        else list[list.IndexOf(existing)] = link;
        return true;
    }

    internal static JsonObject? NativeStack(SessionState session, PullKey key)
    {
        foreach (var link in Visible(session))
        {
            var owner = PullKey.Parse(link["key"]);
            if (owner.Host != key.Host || owner.Repository != key.Repository ||
                (string?)link["stack"]?["status"] != "native" || link["stack"]?["stack"] is not JsonObject stack) continue;
            if (owner == key || LayerKeys(stack, owner).Contains(key)) return stack;
        }
        return null;
    }

    internal static bool Remove(SessionState session, PullKey key)
    {
        Writable(session);
        var link = Find(session, key);
        if (link == null) return false;
        if ((string?)link["source"] == "stack" || NativeStack(session, key) != null)
        {
            link.Clear();
            link["key"] = key.ToJson();
            link["source"] = "dismissed";
        }
        else session.Meta["pull_requests"]!.AsArray().Remove(link);
        return true;
    }

    internal static IEnumerable<PullKey> LayerKeys(JsonObject stack, PullKey owner)
    {
        foreach (var layer in stack["layers"]?.AsArray().OfType<JsonObject>() ?? [])
            if (ulong.TryParse(layer["number"]?.ToString(), NumberStyles.None, CultureInfo.InvariantCulture, out var value) && value > 0)
                yield return owner with { Number = value };
    }

    internal static JsonArray Groups(SessionState session)
    {
        var links = Visible(session).ToDictionary(item => PullKey.Parse(item["key"]));
        var groups = new List<(string Kind, List<PullKey> Keys)>();
        var placed = new HashSet<PullKey>();
        foreach (var (key, link) in links)
        {
            if (placed.Contains(key) || (string?)link["stack"]?["status"] != "native" ||
                link["stack"]?["stack"] is not JsonObject stack) continue;
            var members = LayerKeys(stack, key).Append(key).Where(layer => links.ContainsKey(layer) && placed.Add(layer)).ToList();
            groups.Add(("native", members));
        }
        var rest = links.Keys.Where(key => !placed.Contains(key)).ToArray();
        var byHead = rest.GroupBy(key => (key.Host, key.Repository, Head: (string?)links[key]["snapshot"]?["head_branch"]))
            .Where(group => group.Key.Head != null && group.Count() == 1).ToDictionary(group => group.Key, group => group.Single());
        PullKey? Parent(PullKey key)
        {
            var parent = byHead.GetValueOrDefault((key.Host, key.Repository, (string?)links[key]["snapshot"]?["base_branch"]));
            return parent != key ? parent : null;
        }

        var parents = rest.Select(Parent).OfType<PullKey>().ToHashSet();
        foreach (var top in rest.Where(key => !parents.Contains(key)))
        {
            var layers = new List<PullKey>();
            for (PullKey? cursor = top; cursor != null && placed.Add(cursor); cursor = Parent(cursor))
                layers.Add(cursor);
            layers.Reverse();
            if (layers.Count > 0) groups.Add((layers.Count == 1 ? "single" : "derived", layers));
        }
        foreach (var key in rest.Where(placed.Add)) groups.Add(("single", [key]));

        long Timestamp(PullKey key)
        {
            if (DateTimeOffset.TryParse((string?)links[key]["snapshot"]?["updated_at"], CultureInfo.InvariantCulture,
                    DateTimeStyles.AssumeUniversal, out var time))
                return time.ToUnixTimeSeconds();
            return long.TryParse(links[key]["linked_at"]?.ToString(), out var linked) ? linked : 0;
        }
        return new JsonArray(groups.OrderByDescending(group => group.Keys.Max(Timestamp)).Select(group => new JsonObject
        {
            ["kind"] = group.Kind,
            ["keys"] = new JsonArray(group.Keys.Select(key => key.ToJson()).ToArray())
        }).ToArray());
    }
}

public sealed partial class SourceControlModule
{
    private readonly HashSet<PullKey> requestedPulls = [];
    private readonly SemaphoreSlim pullWake = new(0, 1);

    private void RequestPull(PullKey key)
    {
        requestedPulls.Add(key);
        if (pullWake.CurrentCount == 0) pullWake.Release();
    }

    private string Checkout(SessionState session)
        => session.ProjectId != null && host.Projects.TryGetValue(session.ProjectId, out var project)
            ? project.Required("root") : session.Cwd;

    private async Task<ForgeRepository> CurrentRepositoryAsync(SessionState session, ForgeHosts hosts, CancellationToken cancel)
    {
        var git = new GitProcess(Checkout(session), cancel);
        if (await git.RootAsync() != null && await hosts.RepositoryAsync(git) is { } repo) return repo;
        throw new ProtocolException("pull_request_no_repository",
            "This project has no supported source control remote. Use a full pull request URL.");
    }

    public async Task<JsonObject> ResolvePullRequestAsync(SessionState session, JsonObject target, CancellationToken cancel)
    {
        var hosts = new ForgeHosts(host.Settings);
        PullKey key;
        if ((string?)target["url"] is { } url) key = hosts.ParseUrl(url);
        else
        {
            if (!ulong.TryParse(target["number"]?.ToString(), NumberStyles.None, CultureInfo.InvariantCulture, out var number)
                || number == 0 || (string?)target["repository"] is not { Length: > 0 } repository)
                throw new ProtocolException("pull_request_invalid_reference", "Pass a URL or a repository and number.");
            var domain = (string?)target["host"] ?? (await CurrentRepositoryAsync(session, hosts, cancel)).Host;
            key = hosts.Selector(domain, repository).Key(number);
        }
        return new JsonObject { ["key"] = key.ToJson(), ["url"] = key.Page(hosts.RequireKind(key.Host)) };
    }

    public JsonArray PullRequestGroups(SessionState session) => PullRequestLinks.Groups(session);

    private async Task<JsonObject> LinkPullAsync(HostCall call)
    {
        var session = host.Session(call.SessionId);
        PullRequestLinks.Writable(session);
        var reference = call.Args.Required("reference").Trim();
        var hosts = new ForgeHosts(host.Settings);
        PullKey key;
        if (reference.StartsWith("https://", StringComparison.OrdinalIgnoreCase) ||
            reference.StartsWith("http://", StringComparison.OrdinalIgnoreCase)) key = hosts.ParseUrl(reference);
        else if (ulong.TryParse(reference.StartsWith('#') ? reference[1..] : reference, NumberStyles.None,
            CultureInfo.InvariantCulture, out var number) && number > 0)
            key = (await CurrentRepositoryAsync(session, hosts, call.Cancel)).Key(number);
        else throw PullKey.Invalid();
        var source = (string?)call.Args["source"] is "agent" ? "agent" : "manual";
        var added = PullRequestLinks.Add(host.Session(call.SessionId), key, key.Page(hosts.RequireKind(key.Host)), source, restore: true);
        if (added)
        {
            RequestPull(key);
            PullChanged(session);
        }
        return Wire.Tag("pull_request_linked", new JsonObject { ["key"] = key.ToJson(), ["already_linked"] = !added });
    }

    private JsonObject UnlinkPull(HostCall call)
    {
        var session = host.Session(call.SessionId);
        var key = PullKey.Parse(call.Args["key"]);
        if (PullRequestLinks.Remove(session, key))
        {
            readFailures.Remove((session.Id, key));
            host.SessionsDriver?.DiscardWakes(session, key.ToJson());
            PullChanged(session);
        }
        return Wire.Unit();
    }

    private (SessionState Session, PullKey Key, JsonObject Link) Linked(HostCall call)
    {
        var session = host.Session(call.SessionId);
        var key = PullKey.Parse(call.Args["key"]);
        var link = PullRequestLinks.Find(session, key) ??
            throw new ProtocolException("pull_request_not_linked", "This pull request is not linked.");
        return (session, key, link);
    }

    private void PullChanged(SessionState session)
    {
        host.SessionsDriver?.Refresh(session);
        host.Invalidate("session_status", session.Id);
        host.Invalidate("index");
        host.Changed();
    }
}
