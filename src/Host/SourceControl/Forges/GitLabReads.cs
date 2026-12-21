using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class GitLabForge(ForgeConnection connection, PullKey key, ViewedMarks marks, CancellationToken cancel)
    : PullForge(connection, key, marks, cancel)
{
    private string Project => $"/projects/{Escape(Key.Repository)}";
    private string MergeRequest => $"{Project}/merge_requests/{Number}";

    private Task<JsonNode>? request;
    private Task<JsonNode> DetailsAsync() => request ??= Get($"{MergeRequest}?include_diverged_commits_count=true");

    private async Task<JsonNode> FieldsAsync(string fields)
    {
        var query = $"query($path: ID!, $iid: String!) {{ project(fullPath:$path) {{ mergeRequest(iid:$iid) {{ {fields} }} }} }}";
        var data = await GraphAsync(query, new() { ["path"] = Key.Repository, ["iid"] = Number });
        return data["project"]?["mergeRequest"] ?? throw new ForgeFailure("not_found", "GitLab merge request not found.");
    }

    internal static PullObservation Describe(JsonObject mr, JsonNode? stats)
    {
        string state = mr.Field("state") switch
        {
            "opened" or "locked" => "open", "merged" => "merged", "closed" => "closed",
            _ => throw new ForgeFailure("failed", "Unrecognized merge request state.")
        };
        string mergeability = mr.Yes("has_conflicts") ? "conflicting" : mr.Field("detailed_merge_status") switch
        {
            "conflict" => "conflicting", "checking" or "unchecked" or "preparing" or "approvals_syncing" => "pending", _ => "clean"
        };
        var checks = new List<PullCheck>();
        if (mr["head_pipeline"] is { } pipeline && pipeline.Field("status") is { } status)
            checks.Add(new("Pipeline", status == "canceling" ? "cancelled" : Status(status), pipeline.Field("web_url")));
        return Observation(mr, state, mr.Text("title"), mr.Text("sha", mr["diff_refs"].Text("head_sha")),
            mr.Text("source_branch"), mr.Text("target_branch"), mr.Yes("draft"), mr.Field("updated_at"),
            mr.Field("closed_at"), mr.Field("merged_at"), Actor(mr["author"].Field("username"), mr["author"].Field("avatar_url")),
            checks, mergeability, additions: stats.CountValue("additions"), deletions: stats.CountValue("deletions"),
            files: Changed(mr));
    }

    private static long? Changed(JsonNode mr) => long.TryParse(mr.Text("changes_count").TrimEnd('+'), out var n) ? n : null;

    protected override async Task<PullObservation> FetchSummaryAsync()
    {
        var mr = await DetailsAsync();
        var data = await FieldsAsync("diffStatsSummary { additions deletions }");
        return Describe(mr.AsObject(), data["diffStatsSummary"]);
    }

    internal static ReviewFile FileFrom(JsonObject row)
    {
        string path = row.Required("new_path");
        string? prior = row.Field("old_path");
        string type = row.Yes("new_file") ? "create" : row.Yes("deleted_file") ? "delete" : row.Yes("renamed_file") ? "rename" : "modify";
        string diff = row.Text("diff");
        var patch = diff.Length == 0 && !row.Yes("collapsed") && !row.Yes("too_large")
            ? Wire.Tag("hunks", "") : ReviewFile.DecodePatch(diff, tooLarge: diff.Length == 0 && row.Yes("too_large"));
        var lines = patch.Field("type") == "hunks" ? diff.Split('\n') : null;
        return new(path, type == "rename" && prior != path ? prior : null, type, lines?.Count(line => line.StartsWith('+')),
            lines?.Count(line => line.StartsWith('-')), patch, null, null);
    }

    internal override async Task<ReviewPage> FilesAsync(string? cursor)
    {
        var page = PageNumber(cursor);
        var mr = await DetailsAsync();
        string old = mr["diff_refs"].Text("base_sha");
        string head = mr["diff_refs"].Text("head_sha", mr.Text("sha"));
        var result = (await Api.SendAsync(HttpMethod.Get, $"{MergeRequest}/diffs?per_page=100&page={page}", Cancel)).Check(false);
        var rows = result.Json().AsArray();
        int? next = int.TryParse(result.Header("X-Next-Page"), out var number) && number > page ? number :
            result.Header("X-Next-Page") == null && rows.Count == 100 ? page + 1 : null;
        var files = rows.Rows().Select(FileFrom).Select(file => file with
        {
            Url = Key.FileUrl(Kind, file.Kind == "delete" ? old : head, file.Path)
        }).ToList();
        return new(old, head, files, next?.ToString(System.Globalization.CultureInfo.InvariantCulture), next == null, Changed(mr));
    }

    protected override async Task<JsonObject> LoadTextAsync(string revision, string path)
    {
        var response = await Api.SendAsync(HttpMethod.Get, $"{Project}/repository/files/{Escape(path)}/raw?ref={revision}",
            Cancel, accept: "*/*", limit: 1024 * 1024);
        return ReviewFile.DecodeText(response.Check(false).Data);
    }

    protected override async Task<ReviewPage> ViewedDiffAsync()
    {
        var page = await EntireDiffAsync();
        const string query = """
            query($path:ID!, $ref:String!, $paths:[String!]!) {
                project(fullPath:$path) { repository { blobs(ref:$ref, paths:$paths) { nodes { path oid } } } }
            }
            """;
        var revisions = new Dictionary<string, string>();
        foreach (var chunk in page.Files.Where(file => file.Kind != "delete").Select(file => file.Path).Chunk(100))
        {
            var result = await GraphAsync(query, new() { ["path"] = Key.Repository, ["ref"] = page.Head, ["paths"] = Strings(chunk) });
            foreach (var row in result["project"]?["repository"]?["blobs"]?["nodes"].Rows() ?? [])
                revisions[row.Required("path")] = row.Required("oid");
        }
        return page with
        {
            Files = page.Files.Select(file => file with
            {
                Revision = file.Kind == "delete" ? new string('0', 40) : revisions.GetValueOrDefault(file.Path)
            }).ToList()
        };
    }

    private static JsonObject GitLabLabel(string name, JsonNode? row)
        => Label(name, name, row.Field("color"), row.Field("description"));

    protected override async Task<JsonObject> LabelsAsync()
    {
        const string query = """
            query($path:ID!) {
                project(fullPath:$path) { labels(first:100, includeAncestorGroups:true) {
                    pageInfo { hasNextPage } nodes { title color description }
                } }
            }
            """;
        var mr = await DetailsAsync();
        var result = await GraphAsync(query, new() { ["path"] = Key.Repository });
        var labels = result["project"]?["labels"] ?? throw ForgeFailure.Foreign();
        var rows = labels["nodes"].Rows().DistinctBy(row => row.Field("title")).ToDictionary(row => row.Required("title"));
        var applied = (mr["labels"]?.AsArray() ?? []).OfType<JsonValue>().Select(item => item.ToString()).ToHashSet();
        return Candidates("labels", applied.Concat(rows.Keys).Distinct().Select(name =>
        {
            var value = GitLabLabel(name, rows.GetValueOrDefault(name));
            value["applied"] = applied.Contains(name);
            return value;
        }), !labels["pageInfo"].Yes("hasNextPage"));
    }

    protected override async Task<JsonObject> ReviewersAsync()
    {
        var mr = await DetailsAsync();
        var users = (await Api.SendAsync(HttpMethod.Get, $"{Project}/users?per_page=100", Cancel)).Check(false);
        var current = mr["reviewers"].Rows().ToList();
        var choices = current.Concat(users.Json().Rows()).DistinctBy(user => user.Field("id"))
            .Where(user => user.Field("id") != mr["author"].Field("id"));
        return Candidates("reviewers", choices.Select(user => Candidate(Reviewer(user.Identity(), user.Required("username")),
            user.Field("name"), user.Field("avatar_url"), current.Contains(user))), string.IsNullOrEmpty(users.Header("X-Next-Page")));
    }
}
