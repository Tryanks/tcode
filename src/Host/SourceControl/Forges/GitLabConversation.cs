using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;
using static Tcode.Host.Forges.ReviewWire;

namespace Tcode.Host.Forges;

internal sealed partial class GitLabForge
{
    private const string ConversationQuery = """
        query($path:ID!, $iid:String!, $after:String) {
          currentUser { username }
          project(fullPath:$path) {
            mergeRequest(iid:$iid) {
              iid description createdAt webUrl author { username avatarUrl }
              userPermissions { updateMergeRequest adminMergeRequest createNote canApprove }
              labels { nodes { title color description } }
              reviewers { nodes { id username avatarUrl mergeRequestInteraction { reviewState } } }
              approvedBy { nodes { id username avatarUrl } }
              awardEmoji { nodes { name user { username } } }
              discussions(first:50, after:$after) {
                pageInfo { hasNextPage endCursor }
                nodes {
                  id resolvable resolved
                  notes { nodes {
                    id body system url createdAt lastEditedAt lastEditedBy { username }
                    author { username avatarUrl } awardEmoji { nodes { name user { username } } }
                    userPermissions { adminNote awardEmoji resolveNote }
                    position { positionType newPath oldPath newLine oldLine diffRefs { baseSha headSha } }
                  } }
                }
              }
            }
          }
        }
        """;

    internal static string ExpandUploads(string body, string projectUrl)
    {
        if (!body.Contains("/uploads/", StringComparison.Ordinal)) return body;
        string Rewrite(string plain)
        {
            foreach (string lead in new[] { "](", "]: ", "src=\"", "src='", "href=\"", "href='" })
                plain = plain.Replace(lead + "/uploads/", lead + projectUrl + "/uploads/", StringComparison.Ordinal);
            return plain;
        }
        var lines = body.Split('\n');
        string? fence = null;
        for (int i = 0; i < lines.Length; i++)
        {
            var line = lines[i];
            var indent = line.TrimStart(' ');
            if (indent.Length > 0 && line.Length - indent.Length <= 3 && indent[0] is '~' or '\u0060')
            {
                int count = indent.Length - indent.TrimStart(indent[0]).Length;
                if (count >= 3)
                {
                    if (fence == null) fence = indent[..count];
                    else if (indent.StartsWith(fence, StringComparison.Ordinal) && string.IsNullOrWhiteSpace(indent[count..])) fence = null;
                    continue;
                }
            }
            if (fence != null || !line.Contains("/uploads/", StringComparison.Ordinal)) continue;
            var result = new StringBuilder();
            int start = 0;
            while (line.IndexOf('\u0060', start) is var marker && marker >= 0)
            {
                int after = marker + 1;
                while (after < line.Length && line[after] == '\u0060') after++;
                int end = line.IndexOf(line[marker..after], after, StringComparison.Ordinal);
                result.Append(Rewrite(line[start..marker]));
                start = end == -1 ? after : end + after - marker;
                result.Append(line[marker..start]);
            }
            lines[i] = result.Append(Rewrite(line[start..])).ToString();
        }
        return string.Join('\n', lines);
    }

    private static string ShortId(JsonNode item) => item.Identity().Split('/')[^1];

    private static JsonArray Awards(JsonNode entry, string? viewer) => Items(entry["awardEmoji"]?["nodes"].Rows()
        .GroupBy(award => ReactionName(award.Text("name"))).Where(group => group.Key != null)
        .Select(group => Reaction(group.Key!, group.LongCount(),
            viewer != null && group.Any(award => string.Equals(award["user"].Field("username"), viewer, StringComparison.OrdinalIgnoreCase)))) ?? []);

    internal static JsonObject DiscussionView(PullKey key, JsonNode mr, string? viewer, IEnumerable<JsonObject> rows, bool complete)
    {
        string? Avatar(JsonNode? user) => user.Field("avatarUrl") is { } avatar && avatar.StartsWith('/')
            ? $"https://{key.Host}{avatar}" : user.Field("avatarUrl");
        JsonObject? Author(JsonNode? user) => Actor(user.Field("username"), Avatar(user));
        string Expand(string body) => ExpandUploads(body, $"https://{key.Host}/{key.Repository}");
        bool May(string field) => viewer != null && mr["userPermissions"].Yes(field);
        var notes = new List<JsonObject>();
        var threads = new List<JsonObject>();
        foreach (var row in rows)
        {
            var entries = (row["notes"]?["nodes"].Rows() ?? []).Where(note => !note.Yes("system")).ToList();
            if (entries.Count == 0) continue;
            var comments = entries.Select(note =>
                Comment(ShortId(note), Author(note["author"]), Expand(note.Text("body")), note.Text("createdAt"),
                    note["lastEditedBy"] == null ? null : note.Field("lastEditedAt"), note.Field("url"),
                    note["userPermissions"].Yes("adminNote"), note["userPermissions"].Yes("awardEmoji"), reactions: Awards(note, viewer)));
            var position = entries[0]["position"];
            if (position == null || position.Field("positionType") != "text")
            {
                notes.AddRange(comments);
                continue;
            }
            bool current = position.CountValue("newLine") is > 0;
            var path = position.Text(current ? "newPath" : "oldPath");
            var revision = position["diffRefs"].Field(current ? "headSha" : "baseSha");
            var line = position.CountValue(current ? "newLine" : "oldLine");
            threads.Add(Discussion(ShortId(row), path, Items(comments), Anchor(revision, path, current ? "new" : "old", line, line),
                row.Yes("resolved"), false, May("createNote"), viewer != null && row.Yes("resolvable") && entries[0]["userPermissions"].Yes("resolveNote")));
        }

        var labels = (mr["labels"]?["nodes"].Rows() ?? []).Select(row => GitLabLabel(row.Required("title"), row));
        var reviewers = new Dictionary<string, JsonObject>(StringComparer.OrdinalIgnoreCase);
        foreach (var user in mr["reviewers"]?["nodes"].Rows() ?? [])
        {
            string login = user.Required("username");
            string? verdict = user["mergeRequestInteraction"].Field("reviewState") switch
            {
                "APPROVED" => "approved", "REQUESTED_CHANGES" => "changes_requested", "REVIEWED" => "commented", _ => null
            };
            reviewers[login] = Requested(Reviewer(ShortId(user), login), Avatar(user), verdict);
        }
        foreach (var user in mr["approvedBy"]?["nodes"].Rows() ?? [])
        {
            string login = user.Required("username");
            reviewers[login] = Requested(Reviewer(ShortId(user), login), Avatar(user), "approved");
        }
        var summary = Comment("pr", Author(mr["author"]), Expand(mr.Text("description")), mr.Text("createdAt"), null,
            mr.Field("webUrl"), May("updateMergeRequest"), viewer != null, reactions: Awards(mr, viewer));
        string[] verdicts = !May("createNote") ? [] : May("canApprove") ? ["comment", "approve"] : ["comment"];
        return Conversation($"{key.Host}:{viewer ?? "anonymous"}", Capabilities("gitlab"),
            Permissions(May("updateMergeRequest"), verdicts, May("adminMergeRequest"), May("adminMergeRequest")),
            summary, notes, threads, complete, labels, reviewers.Values);
    }

    internal override async Task<JsonObject> ConversationAsync()
    {
        JsonNode? first = null;
        string? viewer = null, cursor = null;
        var rows = new List<JsonObject>();
        for (int page = 0; page < 10; page++)
        {
            var data = await GraphAsync(ConversationQuery, new() { ["path"] = Key.Repository, ["iid"] = Number, ["after"] = cursor });
            var mr = data["project"]?["mergeRequest"] ?? throw new ForgeFailure("not_found", "GitLab merge request not found.");
            first ??= mr;
            viewer ??= data["currentUser"].Field("username");
            rows.AddRange(mr["discussions"]?["nodes"].Rows() ?? []);
            var info = mr["discussions"]?["pageInfo"];
            cursor = info.Yes("hasNextPage") ? info.Field("endCursor") : null;
            if (cursor == null) break;
        }
        return DiscussionView(Key, first!, viewer, rows, cursor == null);
    }
}
