using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class BitbucketForge(ForgeConnection connection, PullKey key, ViewedMarks marks, CancellationToken cancel)
    : PullForge(connection, key, marks, cancel)
{
    private string Repo => $"/repositories/{Route(Key.Repository)}";
    private string Pull => $"{Repo}/pullrequests/{Number}";
    private Task<JsonNode> DetailsAsync() => Get($"{Pull}?fields=-rendered");

    private static string Head(JsonNode pr) => pr["source"]?["commit"].Text("hash") ?? "";
    private static string? Login(JsonNode? user) =>
        user.Field("nickname") is { Length: > 0 } nickname ? nickname : user.Field("display_name");
    private static string? Avatar(JsonNode? user) => user?["links"]?["avatar"].Field("href");
    private static JsonObject? User(JsonNode? user) => Actor(Login(user), Avatar(user));

    private async Task<(List<JsonObject> Rows, bool Complete)> ListAsync(string path)
    {
        var rows = new List<JsonObject>();
        for (int i = 0; i < 10; ++i)
        {
            var page = await Get(path);
            rows.AddRange(page["values"].Rows());
            if (page.Field("next") is not { Length: > 0 } next) return (rows, true);
            path = Api.PagePath(next);
        }
        return (rows, false);
    }

    internal static PullObservation Describe(JsonObject pr, JsonNode? statuses, JsonNode? activity)
    {
        string state = pr.Field("state") switch
        {
            "OPEN" => "open", "MERGED" => "merged", "DECLINED" or "SUPERSEDED" => "closed",
            _ => throw new ForgeFailure("failed", "Unknown Bitbucket pull request state.")
        };
        string? ended = state == "open" ? null : (activity?["values"].Rows() ?? [])
            .Select(row => row["update"]).Where(update => update.Field("state") == pr.Field("state"))
            .Select(update => update.Field("date")).Max(StringComparer.Ordinal);
        var checks = new Dictionary<string, PullCheck>();
        foreach (var status in statuses?["values"].Rows() ?? [])
        {
            string name = status.Text("name");
            if (name.Length == 0) name = status.Text("key");
            if (name.Length == 0) continue;
            checks[status.Text("key", name)] = new(name, status.Field("state") switch
            {
                "SUCCESSFUL" => "success", "FAILED" => "failure", "STOPPED" => "cancelled", "INPROGRESS" => "pending", _ => "neutral"
            }, status.Field("url"));
        }
        return Observation(pr, state, pr.Text("title"), Head(pr), pr["source"]?["branch"].Text("name") ?? "",
            pr["destination"]?["branch"].Text("name") ?? "", pr.Yes("draft"), pr.Field("updated_on"), ended,
            state == "merged" ? ended : null, User(pr["author"]), checks.Values.ToList());
    }

    protected override async Task<PullObservation> FetchSummaryAsync()
    {
        var pr = await DetailsAsync();
        string head = Head(pr);
        JsonNode? statuses = head.Length > 0 && head.All(char.IsAsciiHexDigit)
            ? await Get($"{Repo}/commit/{head}/statuses?pagelen=50&fields=values.key,values.name,values.state,values.url") : null;
        JsonNode? activity = pr.Field("state") == "OPEN" ? null : await Get($"{Pull}/activity?pagelen=50&fields=values.update.state,values.update.date");
        return Describe(pr.AsObject(), statuses, activity);
    }

    internal override async Task<PullObservation> WatchAsync()
    {
        var summary = await ObserveAsync();
        if (summary.Snapshot.Field("state") != "open") return summary;
        var conflicts = await Get($"{Pull}/conflicts");
        var snapshot = summary.Snapshot.DeepClone().AsObject();
        snapshot["mergeability"] = conflicts["values"] switch
        {
            JsonArray { Count: 0 } => "clean", JsonArray => "conflicting", _ => "unknown"
        };
        return summary with { Snapshot = snapshot };
    }

    internal static string Comparison(PullKey key, JsonNode pr)
    {
        string head = Head(pr);
        string source = pr["source"]?["repository"].Text("full_name") ?? "";
        string destination = pr["destination"]?["commit"].Text("hash") ?? "";
        if (head.Length == 0 || !head.All(char.IsAsciiHexDigit) || destination.Length == 0 || !destination.All(char.IsAsciiHexDigit))
            throw ForgeFailure.Invalid("Missing the pull request commits.");
        var prefix = source.Length == 0 || string.Equals(source, key.Repository, StringComparison.OrdinalIgnoreCase) ? "" : Route(source) + ":";
        return $"{prefix}{head}..{destination}";
    }

    internal override async Task<ReviewPage> FilesAsync(string? cursor)
    {
        if (cursor != null) throw ForgeFailure.Invalid();
        var pr = await DetailsAsync();
        var spec = Comparison(Key, pr);
        var prior = (await Get($"{Repo}/merge-base/{spec}?fields=hash")).Identity("hash");
        var head = Head(pr);
        var raw = (await Api.SendAsync(HttpMethod.Get, $"{Pull}/diff", Cancel, accept: "text/plain")).Check(false);
        var files = UnifiedDiff.Read(raw.Text).Select(file => file with
        {
            Url = Key.FileUrl(Kind, file.Kind == "delete" ? prior : head, file.Path)
        }).ToList();
        if (spec != Comparison(Key, await DetailsAsync())) throw ReviewPage.ChangedHead();
        return new(prior, head, files, null, true, files.Count);
    }

    protected override async Task<JsonObject> LoadTextAsync(string revision, string path)
    {
        var response = await Api.SendAsync(HttpMethod.Get, $"{Repo}/src/{revision}/{Route(path)}",
            Cancel, accept: "*/*", limit: 1024 * 1024);
        return ReviewFile.DecodeText(response.Check(false).Data);
    }

    protected override async Task<JsonObject> ReviewersAsync()
    {
        var pr = await DetailsAsync();
        var defaults = await Get($"{Repo}/effective-default-reviewers?pagelen=50");
        var members = await OptionalGet($"/workspaces/{Escape(Key.Repository.Split('/')[0])}/members?pagelen=50", 401, 403);
        var current = pr["reviewers"].Rows().ToList();
        var candidates = defaults["values"].Rows().Concat(members?["values"].Rows() ?? []).Select(row => row["user"]).OfType<JsonObject>();
        var choices = current.Concat(candidates).DistinctBy(user => user.Field("uuid"))
            .Where(user => user.Field("uuid") is { } id && id != pr["author"].Field("uuid") && Login(user) != null);
        return Candidates("reviewers", choices.Select(user => Candidate(Reviewer(user.Required("uuid"), Login(user)!),
            user.Field("display_name"), Avatar(user), current.Contains(user))), members != null && members["next"] == null && defaults["next"] == null);
    }

    private static string Strategy(string method) => method switch
    {
        "merge" => "merge_commit", "squash" => "squash", "rebase" => "rebase_fast_forward", _ => throw ForgeFailure.Invalid()
    };

    internal static IEnumerable<string> Methods(JsonNode branch)
    {
        var strategies = new[] { "merge", "squash", "rebase" }.ToDictionary(Strategy);
        var supported = (branch["merge_strategies"]?.AsArray() ?? []).OfType<JsonValue>().Select(node => node.ToString());
        return supported.Where(strategies.ContainsKey).Distinct().OrderByDescending(value => value == branch.Field("default_merge_strategy"))
            .Select(value => strategies[value]);
    }

    internal override async Task<JsonObject> ActionStateAsync()
    {
        var observed = await WatchAsync();
        var branch = observed.Source["destination"]?["branch"] ?? throw ForgeFailure.Invalid();
        bool signed = Api.Authorization != null;
        var state = MergeState(observed);
        if (state == "clean" && observed.Checks.Any(check => check.Status != "success")) state = "unstable";
        return ActionState(observed, Capabilities(Kind), state, Methods(branch), signed, false, signed);
    }
}
