using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class BitbucketForge
{
    private const string CommentFields = "values.id,values.parent.id,values.inline,values.content.raw,values.user.uuid," +
        "values.user.nickname,values.user.display_name,values.user.links.avatar.href,values.created_on,values.updated_on," +
        "values.deleted,values.pending,values.resolution.created_on,values.links.html.href,values.links.code.href,next";

    private static JsonObject? Inline(JsonObject raw)
    {
        string? code = raw["links"]?["code"].Field("href");
        if (code?.Split('?')[0].Split(':')[^1].Split("..") is not [var current, var prior] ||
            current.Length == 0 || prior.Length == 0 || !current.All(char.IsAsciiHexDigit) || !prior.All(char.IsAsciiHexDigit))
            return null;
        var row = raw["inline"];
        bool added = row.CountValue("to") is > 0;
        var end = row.CountValue(added ? "to" : "from");
        var start = row.CountValue(added ? "start_to" : "start_from");
        return Anchor(added ? current : prior, row.Field("path"), added ? "new" : "old", start > end ? end : start, end);
    }

    private static JsonObject Message(JsonObject raw, string? viewer)
    {
        static string? Second(string? date) => date is { Length: > 19 } ? date[..19] : date;
        string created = raw.Text("created_on");
        string? edited = raw.Field("updated_on");
        if (Second(edited) == Second(created) || Second(edited) == Second(raw["resolution"].Field("created_on"))) edited = null;
        return Comment(raw.Identity(), User(raw["user"]), raw["content"].Text("raw"), created, edited, raw["links"]?["html"].Field("href"),
            viewer != null && raw["user"].Field("uuid") == viewer);
    }

    private static IEnumerable<JsonObject> Reviewers(JsonNode pr)
    {
        var voters = pr["participants"].Rows().Where(person => person.Field("state") is "approved" or "changes_requested")
            .Where(person => person["user"].Field("uuid") != null).GroupBy(person => person["user"].Identity("uuid"))
            .ToDictionary(group => group.Key, group => group.Last());
        var users = pr["reviewers"].Rows().Concat(voters.Values.Select(person => person["user"]).OfType<JsonObject>());
        foreach (var user in users.DistinctBy(user => user.Field("uuid")))
        {
            if (Login(user) is not { } login || user.Field("uuid") is not { } id) continue;
            yield return Requested(Reviewer(id, login), Avatar(user), voters.GetValueOrDefault(id).Field("state"));
        }
    }

    internal static JsonObject DiscussionView(JsonNode pr, IEnumerable<JsonObject> raw, string account,
        string? viewer, bool signed, bool complete)
    {
        var byId = raw.DistinctBy(item => item.Field("id")).ToDictionary(item => item.Identity());
        string Root(JsonObject item)
        {
            var visited = new HashSet<string>();
            while (item["parent"].Field("id") is { } parent && byId.TryGetValue(parent, out var next) && visited.Add(parent)) item = next;
            return item.Identity();
        }
        var comments = new List<JsonObject>();
        var threads = new List<JsonObject>();
        foreach (var group in byId.Values.GroupBy(Root))
        {
            var root = byId[group.Key];
            var shown = group.Where(row => !row.Yes("deleted") && !row.Yes("pending"))
                .OrderBy(row => row.Field("created_on"), StringComparer.Ordinal).Select(row => Message(row, viewer)).ToList();
            if (root["inline"] is not JsonObject inline) comments.AddRange(shown);
            else if (shown.Count != 0)
                threads.Add(Discussion(group.Key, inline.Text("path"), Items(shown), Inline(root),
                    root["resolution"] is JsonObject, false, signed, signed));
        }
        var description = Comment("pr", User(pr["author"]), pr.Text("description"), pr.Text("created_on"), null,
            pr["links"]?["html"].Field("href"), signed);
        bool author = viewer != null && viewer == pr["author"].Field("uuid");
        return Conversation(account, Capabilities("bitbucket"), Permissions(signed, Verdicts(signed, author), false, signed),
            description, comments, threads, complete, [], Reviewers(pr));
    }

    internal override async Task<JsonObject> ConversationAsync()
    {
        var pr = await DetailsAsync();
        var (comments, complete) = await ListAsync($"{Pull}/comments?pagelen=50&fields={CommentFields}");
        string? viewer = ViewerId(await ViewerAsync());
        return DiscussionView(pr, comments, Api.AccountId(viewer), viewer, Api.Authorization != null, complete);
    }

    internal override async Task<JsonObject?> ActivityAsync()
    {
        var (entries, complete) = await ListAsync($"{Pull}/activity?pagelen=50");
        if (!complete) return null;
        var comments = new JsonArray();
        var threads = new JsonArray();
        foreach (var entry in entries)
        {
            if (entry["comment"] is JsonObject raw)
            {
                if (raw.Yes("pending") || raw.Yes("deleted")) continue;
                var message = Message(raw, null);
                if (raw["inline"].Field("path") is { } path)
                    threads.Add(new JsonObject { ["path"] = path, ["comments"] = new JsonArray(message) });
                else comments.Add(message);
                continue;
            }
            string vote = entry["approval"] != null ? "approval" : "changes_requested";
            if (entry[vote] is not JsonObject action || action.Field("date") is not { } date) continue;
            string verdict = vote == "approval" ? "APPROVED" : "CHANGES_REQUESTED";
            comments.Add(Comment($"{verdict}:{action["user"].Field("uuid")}:{date}", User(action["user"]), "", date, null, null, review: verdict));
        }
        return new JsonObject { ["comments"] = comments, ["threads"] = threads };
    }
}
