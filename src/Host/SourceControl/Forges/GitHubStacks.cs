using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;

namespace Tcode.Host.Forges;

internal sealed partial class GitHubForge
{
    private async Task<JsonObject?> StackAsync(bool detail)
    {
        if (Key.Host != "github.com") throw ForgeFailure.Unsupported();
        var listed = await OptionalGet($"{Repo}/stacks?pull_request={Number}", 404);
        var match = listed.Rows().FirstOrDefault();
        if (match == null) return null;
        if (!detail && match["pull_requests"] is JsonArray) return match;
        var number = match.CountValue("number") ?? throw ForgeFailure.Invalid();
        return (await Get($"{Repo}/stacks/{number}")).AsObject();
    }

    private async Task<JsonObject> StackTopologyAsync()
    {
        var stack = await StackAsync(false);
        if (stack == null) return new JsonObject { ["status"] = "none" };
        var layers = new JsonArray();
        foreach (var row in stack["pull_requests"].Rows())
        {
            if (!ulong.TryParse(row.Field("number"), out var number) || number == 0) throw ForgeFailure.Invalid();
            layers.Add(new JsonObject
            {
                ["url"] = (Key with { Number = number }).Page(Kind), ["number"] = number,
                ["head_branch"] = row["head"].Text("ref"), ["state"] = State(row)
            });
        }
        return new JsonObject
        {
            ["status"] = "native", ["stack"] = new JsonObject
            {
                ["id"] = stack.Field("id"), ["number"] = stack.CountValue("number"),
                ["base"] = stack["base"].Text("ref"), ["layers"] = layers
            }
        };
    }

    private async Task<JsonObject> LayerStateAsync(bool rebase)
    {
        var current = await StackAsync(true) ?? throw new ForgeFailure("stack_changed", "This pull request no longer belongs to the stack.");
        var layers = new JsonArray();
        foreach (var row in current["pull_requests"].Rows())
        {
            layers.Add(new JsonObject
            {
                ["number"] = row.CountValue("number"), ["title"] = row.Text("title"),
                ["head_branch"] = row["head"].Text("ref"), ["head"] = row["head"].Field("sha"),
                ["state"] = State(row), ["draft"] = row.Yes("draft"), ["push"] = null
            });
        }
        if (rebase)
        {
            var selected = layers.Rows().Where(row => row.Field("state") != "merged").ToArray();
            var query = new StringBuilder();
            foreach (var row in selected)
            {
                var n = row.CountValue("number") ?? throw ForgeFailure.Invalid();
                query.Append($" pr{n}:pullRequest(number:{n}) {{ headRepository {{ viewerPermission }} maintainerCanModify }}");
            }
            if (selected.Length != 0)
            {
                var result = await QueryAsync("id", repository: query.ToString());
                foreach (var row in selected)
                {
                    var access = result["repository"]?[$"pr{row.Field("number")}"];
                    row["push"] = Writes(access?["headRepository"]) ? "write" :
                        access?["headRepository"] != null && access.Yes("maintainerCanModify") ? "maintainer_can_modify" : "denied";
                }
            }
        }
        return new JsonObject
        {
            ["stack"] = current.CountValue("number"), ["base"] = current["base"].Text("ref"), ["layers"] = layers
        };
    }

    protected override async Task<JsonObject> StackStateAsync(bool rebase)
    {
        var current = await LayerStateAsync(rebase);
        var action = await ActionStateAsync();
        current["merge_methods"] = action["merge_methods"]?.DeepClone();
        current["merge_queue"] = action.Yes("merge_queue");
        current["can_merge"] = action.Yes("can_merge");
        current["git_identity"] = rebase ? await StackRebase.IdentityAsync(Cancel) != null : null;
        return current;
    }

    internal static JsonObject? ValidateLayerHeads(JsonObject current, JsonObject input, ulong? target, out JsonObject[] selected)
    {
        selected = [];
        if (current.CountValue("stack") == null || current.CountValue("stack") != input.CountValue("stack"))
            return ForgeFailure.Reject("stack_changed");
        var rows = current["layers"].Rows().ToArray();
        int end = target == null ? rows.Length : Array.FindIndex(rows, row => row.CountValue("number") == (long?)target) + 1;
        if (end == 0) return ForgeFailure.Reject("stack_changed");
        static JsonObject NotOpen(JsonObject row) => ForgeFailure.Reject("layer_not_open", new JsonObject
        {
            ["number"] = row.CountValue("number"), ["state"] = row.Field("state")
        });
        if (target != null && rows[end - 1].Field("state") != "open") return NotOpen(rows[end - 1]);
        selected = rows[..end].Where(row => row.Field("state") != "merged").ToArray();
        var expected = input["heads"].Rows().ToArray();
        if (selected.Length == 0 || selected.Length != expected.Length) return ForgeFailure.Reject("stack_changed");
        for (int i = 0; i < selected.Length; i++)
        {
            var row = selected[i];
            if (expected[i].CountValue("number") != row.CountValue("number") || row.Field("head") is not { } head)
                return ForgeFailure.Reject("stack_changed");
            if (expected[i].Field("head") != head)
                return ForgeFailure.Reject("layer_changed", new JsonObject
                {
                    ["number"] = row.CountValue("number"), ["expected"] = expected[i].Field("head"), ["actual"] = head
                });
            if (row.Field("state") != "open") return NotOpen(row);
            if (target != null && row.Yes("draft"))
                return ForgeFailure.Reject("layer_draft", new JsonObject { ["number"] = row.CountValue("number") });
        }
        if (target == null)
        {
            var denied = selected.Where(row => row.Field("push") is not ("write" or "maintainer_can_modify")).ToArray();
            if (denied.Length != 0)
                return ForgeFailure.Reject("no_push_access", new JsonObject
                {
                    ["numbers"] = new JsonArray(denied.Select(row => row["number"]!.DeepClone()).ToArray())
                });
        }
        return null;
    }

    internal async Task<(JsonObject Outcome, StackRebase? Plan)> StartStackAsync(JsonObject args, bool rebase)
    {
        var current = await LayerStateAsync(rebase);
        if (ValidateLayerHeads(current, args, rebase ? null : Key.Number, out var selected) is { } rejection) return (rejection, null);
        if (rebase)
        {
            var identity = await StackRebase.IdentityAsync(Cancel);
            if (identity == null) return (ForgeFailure.Reject("no_git_identity"), null);
            var layers = selected.Select(item => new RebaseLayer(item.CountValue("number")!.Value, item.Required("head_branch"),
                item.Required("head"))).ToArray();
            var remote = $"https://{Key.Host}/{Key.Repository}.git";
            var token = Api.Authorization?.Parameter ?? throw ForgeFailure.NoCredential();
            var header = "Basic " + Convert.ToBase64String(Encoding.UTF8.GetBytes($"x-access-token:{token}"));
            return (Wire.Tag("rebase_started"), new StackRebase(remote, current.Required("base"), layers, identity, header));
        }
        if (args.Field("method") is not ("merge" or "squash" or "rebase")) throw ForgeFailure.Invalid();
        var body = new JsonObject
        {
            ["merge_method"] = args.Field("method"), ["merge_action"] = "default", ["sha"] = selected[^1].Field("head")
        };
        var reply = await Api.SendAsync(HttpMethod.Put, $"{Pull}/merge-async", Cancel, body);
        if (reply.Status == 409)
        {
            var json = reply.Json();
            var id = json["details"].Field("uuid") ?? json.Field("uuid");
            return (string.IsNullOrEmpty(id) ? ForgeFailure.Reject("merge_running") :
                Wire.Tag("pending", new JsonObject { ["id"] = id, ["adopted"] = true }), null);
        }
        reply.Check(true);
        try { return (MergeOutcome(reply.Json()), null); }
        catch (ForgeFailure) { return (Wire.Tag("uncertain"), null); }
    }

    internal static JsonObject MergeOutcome(JsonNode data)
    {
        var details = data["details"];
        return data.Field("status") switch
        {
            "merged" => Applied(),
            "enqueued" => Wire.Tag("queued", new JsonObject { ["position"] = null }),
            "failed" => ForgeFailure.Reject("refused", new JsonObject
            {
                ["messages"] = details.Field("message") is { } message ? new JsonArray(message) : new JsonArray()
            }),
            "pending" when details.Field("uuid") is { Length: > 0 } id => Wire.Tag("pending", new JsonObject { ["id"] = id, ["adopted"] = false }),
            _ => Wire.Tag("uncertain")
        };
    }

    internal async Task<JsonObject> PollMergeAsync(string id) => MergeOutcome(await Get($"{Pull}/merge-async/{Escape(id)}"));
}
