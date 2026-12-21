using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class GitHubForge(ForgeConnection connection, PullKey key, ViewedMarks marks, CancellationToken cancel)
    : PullForge(connection, key, marks, cancel)
{
    private string Repo => $"/repos/{Key.Repository}";
    private string Pull => $"{Repo}/pulls/{Number}";
    private string Issue => $"{Repo}/issues/{Number}";
    private static IEnumerable<JsonObject> Nodes(JsonNode? collection) => collection?["nodes"].Rows() ?? [];
    private static string? Cursor(JsonNode? collection)
        => collection?["pageInfo"].Yes("hasNextPage") == true ? collection["pageInfo"].Field("endCursor") : null;
    private static bool Writes(JsonNode? repo) => repo.Field("viewerPermission") is "WRITE" or "MAINTAIN" or "ADMIN";
    private static JsonObject? User(JsonNode? user) => Actor(user.Field("login"), user.Field("avatarUrl") ?? user.Field("avatar_url"));
    private static string State(JsonNode row) => row.Field("mergedAt") != null || row.Field("merged_at") != null ||
        row.Yes("merged") ? "merged" : row.Text("state", "closed").ToLowerInvariant();

    private Task<JsonObject> QueryAsync(string fields, string parameters = "", JsonObject? variables = null,
        string repository = "", string extra = "")
    {
        var parts = Key.Repository.Split('/');
        variables ??= new JsonObject();
        variables["owner"] = parts[0];
        variables["name"] = parts[1];
        variables["number"] = Key.Number;
        var query = "query TcodePull($owner:String!, $name:String!, $number:Int!" + parameters + ") { " +
            "repository(owner:$owner, name:$name) { " + repository + " pullRequest(number:$number) { " + fields + " } } " + extra + " }";
        return GraphAsync(query, variables);
    }

    private static JsonObject Pr(JsonNode data) => data["repository"]?["pullRequest"]?.AsObject()
        ?? throw new ForgeFailure("not_found", "The pull request was not found.");

    private static readonly string CheckFields = """
        ... on StatusContext { context state createdAt targetUrl isRequired(pullRequestNumber:$number) }
        ... on CheckRun { name status conclusion startedAt completedAt detailsUrl isRequired(pullRequestNumber:$number)
            checkSuite { workflowRun { runNumber workflow { databaseId name } } } }
        """;

    internal static List<PullCheck> Checks(IEnumerable<JsonObject> contexts)
    {
        static string? Time(string? value) => value is null or "" or "0001-01-01T00:00:00Z" ? null : value;
        var all = contexts.Select(row => new
        {
            Raw = row,
            Name = (row.Field("name") ?? row.Text("context")).Trim(),
            Workflow = row["checkSuite"]?["workflowRun"]?["workflow"].Text("name").Trim() ?? "",
            Id = row["checkSuite"]?["workflowRun"]?["workflow"].Field("databaseId"),
            Run = row["checkSuite"]?["workflowRun"].CountValue("runNumber"),
            At = Time(row.Field("completedAt")) ?? Time(row.Field("startedAt")) ?? row.Text("createdAt")
        }).Where(entry => entry.Name.Length > 0).ToArray();
        var latest = all.Where(entry => entry.Id != null).GroupBy(entry => entry.Id!)
            .ToDictionary(group => group.Key, group => group.Max(entry => entry.Run));
        var checks = all.Where(entry => entry.Id == null || entry.Run == null || latest[entry.Id] == entry.Run)
            .GroupBy(entry => (entry.Workflow, entry.Name))
            .Select(group => group.OrderBy(item => item.At, StringComparer.Ordinal).Last()).ToArray();
        var counts = checks.GroupBy(entry => entry.Name).ToDictionary(group => group.Key, group => group.Count());
        return checks.Select(item =>
        {
            var raw = item.Raw;
            var verdict = (raw.Field("conclusion") ?? raw.Field("state") ?? "").Trim().ToLowerInvariant();
            var status = Status(verdict);
            if (raw.Field("status")?.Trim().ToUpperInvariant() is not (null or "" or "COMPLETED")) status = "pending";
            else if (status == "pending" && verdict is not ("pending" or "expected")) status = "neutral";
            var name = item.Workflow != "" && counts[item.Name] > 1 ? $"{item.Workflow} / {item.Name}" : item.Name;
            return new PullCheck(name, status, raw.Field("detailsUrl") ?? raw.Field("targetUrl"), (bool?)raw["isRequired"]);
        }).ToList();
    }

    protected override async Task<PullObservation> FetchSummaryAsync()
    {
        const string fields = """
            id title state isDraft mergeable reviewDecision additions deletions changedFiles updatedAt mergedAt closedAt
            headRefName headRefOid baseRefName baseRefOid author { login avatarUrl } latestReviews(first:20) { nodes { state } }
            """;
        var checkFields = CheckFields;
        var stackFields = Key.Host == "github.com" ? " stack { number }" : "";
        var rows = new List<JsonObject>();
        string? cursor = null;
        JsonObject? first = null;
        string? rollup = null;
        for (int page = 1; page <= 10; page++)
        {
            JsonObject response;
            try
            {
                response = await QueryAsync(fields + stackFields +
                    " commits(last:1) { nodes { commit { statusCheckRollup { state contexts(first:100, after:$after) { pageInfo {hasNextPage endCursor} nodes { " +
                    checkFields + " } } } } } }", ",$after:String", new() { ["after"] = cursor });
            }
            catch (ForgeFailure failure) when (page == 1 && failure.Reason == "refused" && checkFields == CheckFields)
            {
                checkFields = CheckFields.Replace("isRequired(pullRequestNumber:$number)", "", StringComparison.Ordinal);
                stackFields = "";
                page--;
                continue;
            }
            var pr = Pr(response);
            first ??= pr;
            if (first.Field("headRefOid") != pr.Field("headRefOid")) throw ReviewPage.ChangedHead();
            var state = Nodes(pr["commits"]).LastOrDefault()?["commit"]?["statusCheckRollup"];
            rollup ??= state.Field("state");
            rows.AddRange(Nodes(state?["contexts"]));
            cursor = Cursor(state?["contexts"]);
            if (cursor == null) break;
        }
        var source = first!;
        var checks = Checks(rows);
        string? decision = source.Field("reviewDecision") switch
        {
            "APPROVED" => "approved", "CHANGES_REQUESTED" => "changes_requested", "REVIEW_REQUIRED" => "required",
            _ when Nodes(source["latestReviews"]).Any(item => item.Field("state") == "CHANGES_REQUESTED") => "changes_requested",
            _ when Nodes(source["latestReviews"]).Any(item => item.Field("state") == "APPROVED") => "approved", _ => null
        };
        var mergeable = source.Field("mergeable") switch { "MERGEABLE" => "clean", "CONFLICTING" => "conflicting", _ => "pending" };
        var topology = Key.Host != "github.com" ? new JsonObject { ["status"] = "unknown" }
            : stackFields.Length != 0 && source["stack"] == null ? new JsonObject { ["status"] = "none" }
            : await StackTopologyAsync();
        var summary = Observation(source, State(source), source.Text("title"), source.Required("headRefOid"),
            source.Text("headRefName"), source.Text("baseRefName"), source.Yes("isDraft"), source.Field("updatedAt"),
            source.Field("closedAt"), source.Field("mergedAt"), User(source["author"]), checks, mergeable, decision,
            source.CountValue("additions"), source.CountValue("deletions"), source.CountValue("changedFiles"), topology);
        if (rollup != null)
            summary.Snapshot["checks_state"] = rollup switch { "SUCCESS" => "passing", "ERROR" or "FAILURE" => "failing", _ => "pending" };
        return summary;
    }

    internal override async Task<ReviewPage> FilesAsync(string? cursor)
    {
        var page = PageNumber(cursor, 30);
        var before = await Get(Pull);
        var head = before["head"].Field("sha") ?? throw ForgeFailure.Invalid();
        var from = before["base"].Field("sha") ?? throw ForgeFailure.Invalid();
        var count = before.CountValue("changed_files");
        async Task ConfirmRevisions()
        {
            var after = await Get(Pull);
            if (head != after["head"].Field("sha") || from != after["base"].Field("sha")) throw ReviewPage.ChangedHead();
        }
        if (cursor == null)
        {
            var files = await WholeDiffAsync(from, head, count);
            if (files != null)
            {
                await ConfirmRevisions();
                return files;
            }
        }
        var response = (await Api.SendAsync(HttpMethod.Get, $"{Pull}/files?per_page=100&page={page}", Cancel)).Check(false);
        var rows = response.Json().Rows().ToList();
        await ConfirmRevisions();
        var list = rows.Select(row =>
        {
            string status = row.Text("status");
            var change = status switch
            {
                "added" or "copied" => "create", "removed" => "delete", "renamed" => "rename", "changed" => "changed", _ => "modify"
            };
            var path = row.Required("filename");
            var added = row.CountValue("additions");
            var deleted = row.CountValue("deletions");
            var content = row.Field("patch");
            var patch = !string.IsNullOrEmpty(content) ? ReviewFile.DecodePatch(content)
                : (added ?? 0) + (deleted ?? 0) > 0 ? Wire.Tag("oversized")
                : change == "rename" || row.Field("sha") == "e69de29bb2d1d6434b8b29ae775ad8c2e48c5391"
                    ? Wire.Tag("hunks", "") : Wire.Tag("withheld");
            return new ReviewFile(path, row.Field("previous_filename"), change, added, deleted, patch,
                row.Field("blob_url") ?? Key.FileUrl(Kind, change == "delete" ? from : head, path), row.Field("sha"));
        }).ToList();
        bool more = response.Header("Link")?.Contains("rel=\"next\"", StringComparison.Ordinal) == true ||
            rows.Count == 100 && page * 100 < count;
        return new(from, head, list, more && page < 30 ? (page + 1).ToString(System.Globalization.CultureInfo.InvariantCulture) : null,
            !more && (count == null || (page - 1) * 100 + list.Count >= count), count);
    }

    private async Task<ReviewPage?> WholeDiffAsync(string from, string head, long? count)
    {
        ForgeResponse raw;
        try { raw = await Api.SendAsync(HttpMethod.Get, Pull, Cancel, accept: "application/vnd.github.diff"); }
        catch (ForgeFailure failure) when (failure.Reason == "too_large") { return null; }
        if (raw.Status is 406 or 413 or 415 or 422 or >= 500) return null;
        raw.Check(false);
        List<ReviewFile> files;
        try { files = UnifiedDiff.Read(raw.Text).ToList(); }
        catch (ForgeFailure failure) when (failure.Reason == "failed") { return null; }
        if (count != null && files.Count != count) return null;
        for (int i = 0; i < files.Count; i++)
        {
            var file = files[i];
            files[i] = file with { Url = Key.FileUrl(Kind, file.Kind == "delete" ? from : head, file.Path) };
        }
        return new ReviewPage(from, head, files, null, true, count);
    }

    protected override async Task<JsonObject> LoadTextAsync(string revision, string path)
    {
        var result = await Api.SendAsync(HttpMethod.Get, $"{Repo}/contents/{Route(path)}?ref={revision}",
            Cancel, accept: "application/vnd.github.raw", limit: 1024 * 1024);
        return ReviewFile.DecodeText(result.Check(false).Data);
    }
}
