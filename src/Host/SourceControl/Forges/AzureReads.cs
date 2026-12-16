using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class AzureForge(ForgeConnection connection, PullKey key, ViewedMarks marks, CancellationToken cancel)
    : PullForge(connection, key, marks, cancel)
{
    private string Project => "/" + Escape(Key.Repository.Split('/')[0]);
    private string Repository => $"{Project}/_apis/git/repositories/{Escape(Key.Repository.Split('/')[1])}";
    private string Pull => $"{Repository}/pullRequests/{Number}";

    private static string Versioned(string path, bool preview = false) =>
        $"{path}{(path.Contains('?') ? '&' : '?')}api-version={(preview ? "7.1-preview.1" : "7.1")}";

    private static string? Login(JsonNode? person) =>
        person.Field("uniqueName") is { Length: > 0 } login ? login : person.Field("displayName");

    private static string? Avatar(JsonNode? person) => person?["_links"]?["avatar"].Field("href") ?? person.Field("imageUrl");
    private static JsonObject? User(JsonNode? person) => Actor(Login(person), Avatar(person));
    private static JsonObject Assignee(JsonNode person) => Reviewer(person.Identity(), Login(person) ?? person.Identity(), person.Yes("isContainer"));

    private static string Branch(string reference) => reference.StartsWith("refs/heads/", StringComparison.Ordinal) ? reference[11..] : reference;

    private static string? AutoMethod(JsonNode pr)
    {
        if (pr["autoCompleteSetBy"].Field("id") == null) return null;
        var options = pr["completionOptions"];
        return options.Field("mergeStrategy") switch
        {
            "noFastForward" or "rebaseMerge" => "merge", "squash" => "squash", "rebase" => "rebase",
            null => options.Yes("squashMerge") ? "squash" : "merge", _ => null
        };
    }

    private static string? Verdict(JsonNode identity) => identity.CountValue("vote") switch
    {
        > 0 => "approved", < 0 => "changes_requested", _ => null
    };

    private static string? Decision(JsonNode pr)
    {
        var reviewers = pr["reviewers"].Rows().ToList();
        if (reviewers.Any(person => Verdict(person) == "changes_requested")) return "changes_requested";
        if (reviewers.Any(person => person.Yes("isRequired") && Verdict(person) != "approved")) return "required";
        return reviewers.Any(person => Verdict(person) == "approved") ? "approved" : null;
    }

    internal static List<PullCheck> Checks(JsonNode? statuses, JsonNode? evaluations)
    {
        var named = new Dictionary<string, PullCheck>();
        foreach (var row in statuses?["value"].Rows() ?? [])
        {
            if (row["context"].Field("name") is not { } name) continue;
            if (row["context"].Field("genre") is { Length: > 0 } genre) name = genre + "/" + name;
            named[name] = new(name, row.Field("state") switch
            {
                "succeeded" => "success", "failed" or "error" => "failure", "pending" => "pending",
                "notApplicable" => "skipped", _ => "neutral"
            }, row.Field("targetUrl"));
        }
        var checks = named.Values.ToList();
        foreach (var row in evaluations?["value"].Rows() ?? [])
        {
            var config = row["configuration"];
            if (config == null || !config.Yes("isEnabled", true)) continue;
            string? name = config["settings"].Field("displayName");
            if (string.IsNullOrEmpty(name)) name = config["type"].Field("displayName");
            if (name == null) continue;
            checks.Add(new(name, row.Field("status") switch
            {
                "approved" => "success", "rejected" or "broken" => "failure", "queued" or "running" => "pending",
                "notApplicable" => "skipped", _ => "neutral"
            }, Required: (bool?)config["isBlocking"]));
        }
        return checks;
    }

    internal static PullObservation Describe(JsonObject pr, IReadOnlyList<PullCheck> checks)
    {
        string state = pr.Field("status") switch
        {
            "active" => "open", "completed" => "merged", "abandoned" => "closed",
            _ => throw new ForgeFailure("failed", "Unrecognized Azure DevOps pull request state.")
        };
        string mergeability = pr.Field("mergeStatus") switch
        {
            "succeeded" => "clean", "conflicts" => "conflicting", "queued" or "notSet" => "pending", _ => "unknown"
        };
        string? closed = state == "open" ? null : pr.Field("closedDate");
        var summary = Observation(pr, state, pr.Text("title"), pr["lastMergeSourceCommit"].Text("commitId"),
            Branch(pr.Text("sourceRefName")), Branch(pr.Text("targetRefName")), pr.Yes("isDraft"), null, closed,
            state == "merged" ? closed : null, User(pr["createdBy"]), checks, mergeability, Decision(pr));
        if (checks.All(check => check.Status == "skipped")) summary.Snapshot["checks_state"] = null;
        return summary;
    }

    protected override async Task<PullObservation> FetchSummaryAsync()
    {
        var pr = await Get(Versioned(Pull));
        var statuses = await OptionalGet(Versioned($"{Pull}/statuses", true), 401, 203);
        JsonNode? policies = null;
        if (statuses != null && pr["repository"]?["project"].Field("id") is { } project)
        {
            var artifact = Escape($"vstfs:///CodeReview/CodeReviewId/{project}/{Number}");
            policies = await Get(Versioned($"{Project}/_apis/policy/evaluations?artifactId={artifact}", true));
        }
        return Describe(pr.AsObject(), Checks(statuses, policies));
    }

    internal static JsonObject MergeOptions(PullObservation pr, bool signed)
    {
        string state = MergeState(pr);
        if (state is "clean" or "unstable")
        {
            var pending = pr.Checks.Where(check => check.Status is not ("success" or "skipped")).ToList();
            if (pending.Count > 0) state = pending.Any(check => check.Required == true) ? "blocked" : "unstable";
        }
        return ActionState(pr, Capabilities("azure"), state, ["merge", "squash", "rebase"],
            signed, false, signed, true, AutoMethod(pr.Source));
    }

    internal override async Task<JsonObject> ActionStateAsync() => MergeOptions(await ObserveAsync(), Api.Authorization != null);

    private async Task<List<JsonObject>> AssignedLabelsAsync()
    {
        var assigned = await Get(Versioned($"{Pull}/labels", true));
        return assigned["value"].Rows().Where(label => label.Yes("active", true)).Select(label => Label(label.Required("name"), label.Required("name"))).ToList();
    }

    protected override async Task<JsonObject> LabelsAsync()
    {
        var assigned = await AssignedLabelsAsync();
        var tags = await OptionalGet(Versioned($"{Project}/_apis/wit/tags", true), 403, 404);
        var names = new HashSet<string>(StringComparer.OrdinalIgnoreCase);
        foreach (var label in assigned)
        {
            names.Add(label.Required("name"));
            label["applied"] = true;
        }
        foreach (var tag in tags?["value"].Rows() ?? [])
        {
            if (tag.Field("name") is not { } name || !names.Add(name)) continue;
            var entry = Label(name, name);
            entry["applied"] = false;
            assigned.Add(entry);
        }
        return Candidates("labels", assigned, tags != null);
    }

    protected override async Task<JsonObject> ReviewersAsync()
    {
        var pr = await Get(Versioned(Pull));
        var project = await Get(Versioned("/_apis/projects" + Project));
        var current = pr["reviewers"].Rows().ToList();
        var people = new List<JsonObject>(current);
        bool complete = true;
        if (project["defaultTeam"].Field("id") is { } team)
        {
            var members = await OptionalGet(Versioned($"/_apis/projects/{Escape(project.Identity())}/teams/{Escape(team)}/members?$top=100"), 403, 404);
            complete = members != null && members["value"] is JsonArray { Count: < 100 };
            people.AddRange((members?["value"].Rows() ?? []).Select(row => row["identity"]).OfType<JsonObject>());
        }
        return Candidates("reviewers", people.DistinctBy(person => person.Field("id"))
            .Where(person => person.Field("id") != pr["createdBy"].Field("id"))
            .Select(person => Candidate(Assignee(person), person.Field("displayName"), Avatar(person), current.Contains(person))), complete);
    }
}
