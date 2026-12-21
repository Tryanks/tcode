using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class ForgejoForge(ForgeConnection connection, PullKey key, ViewedMarks marks, CancellationToken cancel)
    : PullForge(connection, key, marks, cancel)
{
    private string Repository => $"/repos/{Route(Key.Repository)}";
    private string Pull => $"{Repository}/pulls/{Number}";
    private string Issue => $"{Repository}/issues/{Number}";

    internal static bool IsGitea(string? version) => !string.IsNullOrEmpty(version) && !version.Contains("+gitea-", StringComparison.Ordinal);

    private async Task<bool> GiteaAsync() => IsGitea((await OptionalGet("/version", 403, 404)).Field("version"));

    private static bool Writes(JsonNode repo) => !repo.Yes("archived") &&
        (repo["permissions"].Yes("push") || repo["permissions"].Yes("admin"));

    private static JsonObject? User(JsonNode? item) => Actor(item.Field("login"), item.Field("avatar_url"));
    private static JsonObject IssueLabel(JsonObject label) => Label(label.Identity(), label.Text("name"),
        label.Field("color"), label.Field("description"));

    private async Task<(List<JsonObject> Rows, bool Complete)> ListAsync(string path, int maxPages = 10)
    {
        var rows = new List<JsonObject>();
        for (var page = 1; page <= maxPages; ++page)
        {
            var result = (await Api.SendAsync(HttpMethod.Get, $"{path}?limit=50&page={page}", Cancel)).Check(false);
            var batch = result.Json().Rows().ToList();
            rows.AddRange(batch);
            if (batch.Count == 0 || long.TryParse(result.Header("X-Total-Count"), out var count) && rows.Count >= count ||
                batch.Count < 50 && result.Header("Link")?.Contains("rel=\"next\"", StringComparison.Ordinal) != true) return (rows, true);
        }
        return (rows, false);
    }

    internal static PullObservation Describe(JsonObject pr, JsonNode combined)
    {
        var head = pr["head"];
        var branch = head.Text("ref");
        if (branch.StartsWith("refs/pull/", StringComparison.Ordinal) && head.Field("label") is { } label)
            branch = label.Split(':')[^1];
        var state = pr.Yes("merged") ? "merged" : pr.Field("state") switch
        {
            "open" => "open", "closed" => "closed", _ => throw new ForgeFailure("failed", "Unrecognized pull request state.")
        };
        var checks = combined["statuses"].Rows().Select(row => new PullCheck(row.Text("context"), row.Field("status") switch
        {
            "failure" or "error" or "warning" => "failure",
            "pending" or "success" or "skipped" => row.Text("status"), _ => "neutral"
        }, row.Field("target_url"))).ToList();
        return Observation(pr, state, pr.Text("title"), head.Text("sha"), branch, pr["base"].Text("ref"), pr.Yes("draft"),
            pr.Field("updated_at"), pr.Field("closed_at"), pr.Field("merged_at"), User(pr["user"]), checks,
            pr.Yes("mergeable") ? "clean" : "unknown", additions: pr.CountValue("additions"),
            deletions: pr.CountValue("deletions"), files: pr.CountValue("changed_files"));
    }

    protected override async Task<PullObservation> FetchSummaryAsync()
    {
        var pr = await Get(Pull);
        var revision = pr["head"].Identity("sha");
        return Describe(pr.AsObject(), await Get($"{Repository}/commits/{Escape(revision)}/status?limit=50"));
    }

    internal override async Task<ReviewPage> FilesAsync(string? cursor)
    {
        if (cursor != null) throw ForgeFailure.Invalid();
        var pr = await Get(Pull);
        string head = pr["head"].Identity("sha"), prior = pr.Text("merge_base", pr["base"].Text("sha"));
        var raw = await Api.SendAsync(HttpMethod.Get, $"{Pull}.diff", Cancel, accept: "text/plain");
        var files = UnifiedDiff.Read(raw.Check(false).Text).Select(file => file with
        {
            Url = Key.FileUrl(Kind, file.Kind == "delete" ? prior : head, file.Path)
        }).ToList();
        var after = await Get(Pull);
        if (head != after["head"].Field("sha") || prior != after.Text("merge_base", after["base"].Text("sha")))
            throw ReviewPage.ChangedHead();
        var changed = pr.CountValue("changed_files");
        return new(prior, head, files, null, changed == null || files.Count == changed, changed);
    }

    protected override async Task<JsonObject> LoadTextAsync(string revision, string path)
    {
        var result = await Api.SendAsync(HttpMethod.Get, $"{Repository}/raw/{Route(path)}?ref={revision}",
            Cancel, accept: "*/*", limit: 1024 * 1024);
        return ReviewFile.DecodeText(result.Check(false).Data);
    }

    protected override async Task<JsonObject> LabelsAsync()
    {
        var pr = await Get(Pull);
        var (labels, complete) = await ListAsync($"{Repository}/labels", 1);
        var current = pr["labels"].Rows().ToList();
        return Candidates("labels", current.Concat(labels).DistinctBy(item => item.Identity()).Select(item =>
        {
            var result = IssueLabel(item);
            result["applied"] = current.Contains(item);
            return result;
        }), complete);
    }

    protected override async Task<JsonObject> ReviewersAsync()
    {
        var pr = await Get(Pull);
        var users = await Get($"{Repository}/assignees");
        var current = pr["requested_reviewers"].Rows().ToList();
        return Candidates("reviewers", current.Concat(users.Rows()).DistinctBy(user => user.Field("login"))
            .Where(user => user.Field("login") != pr["user"].Field("login"))
            .Select(user => Candidate(Reviewer(user.Required("login"), user.Required("login")),
                user.Field("full_name"), user.Field("avatar_url"), current.Contains(user))), true);
    }

    internal override async Task<JsonObject> ActionStateAsync()
    {
        var summary = await ObserveAsync();
        var pr = summary.Source;
        var repo = await Get(Repository);
        var viewer = ViewerId(await ViewerAsync());
        var baseSha = pr["base"].Identity("sha");
        var behind = baseSha == pr.Field("merge_base") ? 0 :
            (await Get($"{Repository}/compare/{Escape(summary.Head)}...{Escape(baseSha)}")).CountValue("total_commits");
        var methods = new List<string>();
        if (repo.Yes("allow_merge_commits")) methods.Add("merge");
        if (repo.Yes("allow_squash_merge")) methods.Add("squash");
        if (repo.Yes("allow_rebase")) methods.Add("rebase");
        bool writes = viewer != null && Writes(repo);
        bool author = viewer != null && viewer == pr["user"].Field("login") && !repo.Yes("archived");
        return ActionState(summary, Capabilities(Kind, await GiteaAsync()), MergeState(summary), methods, author || writes,
            writes, writes, behind: behind);
    }
}
