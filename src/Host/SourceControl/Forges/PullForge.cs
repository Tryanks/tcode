using System.Globalization;
using System.Text.Json.Nodes;
using static Tcode.Host.Forges.ForgeJson;

namespace Tcode.Host.Forges;

internal sealed record PullCheck(string Name, string Status, string? Url = null, bool? Required = null)
{
    internal bool Failed => Status is "failure" or "cancelled" or "action_required";
    internal static string? Overall(IReadOnlyList<PullCheck> checks)
    {
        if (checks.Count == 0) return null;
        if (checks.Any(check => check.Failed)) return "failing";
        return checks.Any(check => check.Status == "pending") ? "pending" : "passing";
    }
}

internal sealed record PullObservation(JsonObject Snapshot, string Head, JsonObject Stack, IReadOnlyList<PullCheck> Checks, JsonObject Source);

internal abstract class PullForge(ForgeConnection connection, PullKey key, ViewedMarks marks, CancellationToken cancel)
{
    protected ForgeConnection Api => connection;
    internal PullKey Key => key;
    protected string Kind => connection.Kind;
    protected CancellationToken Cancel => cancel;
    protected string Number => key.Number.ToString(CultureInfo.InvariantCulture);
    protected string Url => key.Page(Kind);

    private Task<JsonObject?>? viewer;
    private Task<PullObservation>? observation;
    private Task<ReviewPage>? fullDiff;

    protected Task<JsonNode> Get(string path) => Api.GetAsync(path, Cancel);
    protected Task<JsonNode> Write(HttpMethod method, string path, JsonNode? body = null)
        => Api.WriteAsync(method, path, body, Cancel);

    protected async Task SendAsync(HttpMethod method, string path, JsonNode? body = null)
        => (await Api.SendAsync(method, path, Cancel, body)).Check(true);

    protected async Task<JsonObject> GraphAsync(string query, JsonObject variables, bool mutation = false)
    {
        var body = new JsonObject { ["query"] = query, ["variables"] = variables };
        var response = (await Api.SendAsync(HttpMethod.Post, "/graphql", Cancel, body, mutation)).Check(mutation);
        JsonNode json;
        try { json = response.Json(); }
        catch (ForgeFailure) when (mutation) { throw new ForgeFailure("failed", "Could not confirm the mutation.", uncertain: true); }
        if (json["errors"].Rows().FirstOrDefault() is { } error)
        {
            var kind = error.Field("type") ?? error["extensions"].Field("code");
            if (kind == "RATE_LIMITED")
                throw new ForgeFailure("rate_limited", "The source control host asked to delay the next request.",
                    retryAt: long.TryParse(response.Header("X-RateLimit-Reset"), out var reset) ? reset : Wire.Now / 1000 + 60);
            throw new ForgeFailure(kind == "NOT_FOUND" ? "not_found" : "refused",
                error.Text("message", "The source control host rejected the query."), uncertain: mutation && json["data"] != null);
        }
        return json["data"]?.AsObject() ?? throw new ForgeFailure("failed", "Missing source control data.", uncertain: mutation);
    }
    protected async Task<JsonNode?> OptionalGet(string path, params int[] statuses)
    {
        try { return await Get(path); }
        catch (ForgeFailure failure) when (failure.Status is { } status && statuses.Contains(status)) { return null; }
    }

    protected abstract Task<PullObservation> FetchSummaryAsync();
    internal Task<PullObservation> ObserveAsync() => observation ??= FetchSummaryAsync();
    internal virtual Task<PullObservation> WatchAsync() => ObserveAsync();

    internal virtual async Task<JsonObject?> ActivityAsync()
    {
        var conversation = await ConversationAsync();
        return conversation.Yes("complete") ? conversation : null;
    }

    internal abstract Task<ReviewPage> FilesAsync(string? cursor);
    internal virtual Task<ReviewPage> AnchorDiffAsync(IEnumerable<string> paths) => EntireDiffAsync();
    protected static int PageNumber(string? cursor, int maximum = 100)
    {
        if (cursor == null) return 1;
        if (!int.TryParse(cursor, NumberStyles.None, CultureInfo.InvariantCulture, out var page) || page <= 1 || page > maximum)
            throw ForgeFailure.Invalid("Invalid file page.");
        return page;
    }
    protected abstract Task<JsonObject> LoadTextAsync(string revision, string path);
    internal abstract Task<JsonObject> ConversationAsync();
    internal abstract Task<JsonObject> ActionStateAsync();
    protected abstract Task<JsonObject> ReviewersAsync();
    protected abstract Task<JsonObject> ExecuteAsync(string action, JsonObject args, JsonObject? draft);

    protected virtual Task<JsonObject> LabelsAsync() => throw ForgeFailure.Unsupported();
    protected virtual Task<JsonObject> StackStateAsync(bool rebase) => throw ForgeFailure.Unsupported();

    internal Task<JsonObject?> ViewerAsync() => viewer ??= LoadViewerAsync();

    protected virtual async Task<JsonObject?> LoadViewerAsync()
    {
        if (Api.Authorization == null) return null;
        if (Kind == "azure")
        {
            var data = await Get("/_apis/connectionData?api-version=7.1");
            return data["authenticatedUser"]?.AsObject() ?? throw ForgeFailure.NoCredential();
        }
        var result = Kind == "bitbucket"
            ? await OptionalGet("/user?fields=uuid,nickname,display_name", Api.Authorization.Scheme == "Bearer" ? [401, 403] : [403])
            : await Get("/user");
        return result?.AsObject();
    }

    internal string? ViewerId(JsonNode? user) => Kind switch
    {
        "gitlab" => user.Field("username"), "bitbucket" => user.Field("uuid"),
        "azure" => user.Field("id"), _ => user.Field("login")
    };

    internal async Task<string> AccountAsync() =>
        Api.AccountId(Kind == "github" ? null : ViewerId(await ViewerAsync()));

    protected virtual async Task<JsonObject> RepliesAsync(JsonObject args)
    {
        var conversation = await ConversationAsync();
        var thread = conversation["threads"].Rows().FirstOrDefault(item => item.Field("id") == args.Required("thread_id"))
            ?? throw ForgeFailure.Foreign();
        var comments = thread["comments"].Rows().ToList();
        int first = comments.FindIndex(item => item.Field("id") == args.Required("after"));
        if (first < 0) throw ForgeFailure.Invalid("The reply cursor is no longer valid.");
        return new JsonObject { ["comments"] = Items(comments.Skip(first + 1)), ["after"] = null };
    }

    internal Task<ReviewPage> EntireDiffAsync() => fullDiff ??= ReadAllPagesAsync();

    private async Task<ReviewPage> ReadAllPagesAsync()
    {
        var data = await FilesAsync(null);
        var visited = new HashSet<string>();
        while (data.Next is { } page && visited.Count < 200)
        {
            if (!visited.Add(page)) throw ForgeFailure.Invalid("Circular page cursor.");
            var next = await FilesAsync(page);
            if (next.Head != data.Head || next.Base != data.Base) throw ReviewPage.ChangedHead();
            data.Files.AddRange(next.Files);
            data = data with { Complete = next.Complete, Next = next.Next };
        }
        return data;
    }

    internal async Task<JsonObject> TextAsync(string revision, string path)
    {
        if (revision.Length is < 7 or > 64 || !revision.All(char.IsAsciiHexDigit) ||
            path.Length == 0 || path.StartsWith('/') || path.Split('/').Any(component => component is "." or ".." or ""))
            throw ForgeFailure.Invalid("Choose a valid revision and path.");
        try { return await LoadTextAsync(revision, path); }
        catch (ForgeFailure failure) when (failure.Reason == "not_found") { return Wire.Tag("missing"); }
        catch (ForgeFailure failure) when (failure.Reason == "too_large") { return Wire.Tag("oversized"); }
    }

    protected virtual Task<ReviewPage> ViewedDiffAsync() => EntireDiffAsync();

    protected virtual async Task<JsonObject> ViewedAsync()
        => await marks.StatesAsync(await AccountAsync(), Key, await ViewedDiffAsync(), Cancel);

    internal virtual async Task SetViewedAsync(string[] paths, bool viewed)
        => await marks.SetAsync(await AccountAsync(), Key, await ViewedDiffAsync(), paths, viewed, Cancel);

    private async Task<JsonObject> ReadMediaAsync(JsonObject args, ConversationMedia media)
    {
        var url = args.Required("url");
        if (ForgeMedia.Target(Api, Key, url) is not { } target) return Wire.Tag("unsupported");
        var account = await AccountAsync();
        bool Named() => media.Names(Key, account, url, target.Host == "avatars.githubusercontent.com");
        if (!Named())
        {
            media.Remember(Key, account, Kind, await ConversationAsync());
            if (!Named()) throw ForgeFailure.Invalid("Media not in the conversation.");
        }
        return await ForgeMedia.LoadAsync(Api, Key, target, args.Field("validator"), Cancel);
    }

    internal async Task<JsonObject> ReadAsync(JsonObject read, ConversationMedia media)
    {
        var kind = read.Required("type");
        var args = read["content"]?.AsObject() ?? new JsonObject();
        JsonObject content;
        switch (kind)
        {
            case "files":
                content = (await FilesAsync(args.Field("cursor"))).ToJson();
                break;
            case "file_text": content = await TextAsync(args.Required("revision"), args.Required("path")); break;
            case "conversation": content = await ConversationAsync(); break;
            case "thread_replies": content = await RepliesAsync(args); break;
            case "viewed_files": content = await ViewedAsync(); break;
            case "media": content = await ReadMediaAsync(args, media); break;
            case "label_candidates": content = await LabelsAsync(); break;
            case "reviewer_candidates": content = await ReviewersAsync(); break;
            case "action_state": content = await ActionStateAsync(); break;
            case "stack_state": content = await StackStateAsync(args.Yes("rebase")); break;
            default: throw ForgeFailure.Invalid("Unknown pull request read.");
        }
        if (kind is "conversation" or "thread_replies")
            media.Remember(Key, content.Field("account") ?? await AccountAsync(), Kind, content);
        return Wire.Tag(kind, content);
    }

    internal async Task<JsonObject> ActAsync(JsonObject action, JsonObject? draft)
    {
        if (Api.Authorization == null) throw ForgeFailure.NoCredential();
        var kind = action.Required("type");
        var args = action["content"]?.DeepClone().AsObject() ?? new JsonObject();
        if (kind == "submit_review")
        {
            var verdict = args.Required("verdict");
            if (verdict is not ("approve" or "comment" or "request_changes")) throw ForgeFailure.Invalid();
            bool inline = draft?["comments"].Rows().Any() == true;
            if (verdict == "comment" && !inline && string.IsNullOrWhiteSpace(draft.Field("body")))
                throw ForgeFailure.Invalid("A comment needs a summary or inline comment.");
            if (inline)
            {
                args["head"] = draft!.Required("head");
                var diff = await AnchorDiffAsync(draft!["comments"].Rows().Select(row => row.Required("path")));
                if (args.Field("head") != diff.Head) return Stale(diff.Head);
                if (draft!["comments"].Rows().Any(comment => !comment.Yes("placed", true) || !diff.InDiff(comment)))
                    throw ForgeFailure.Invalid("Reposition unplaced comments before submitting.");
            }
        }
        if (kind is "submit_review" or "merge" or "update_branch")
        {
            var current = await ObserveAsync();
            if (args.Required("head") != current.Head) return Stale(current.Head);
        }
        if (kind is "reply_to_thread" or "comment" or "edit_comment") args.Required("body");
        if (kind is "merge" && args.Required("method") is not ("merge" or "squash" or "rebase"))
            throw ForgeFailure.Invalid("Invalid merge method.");
        if (kind == "edit" && args["title"] == null && args["body"] == null) throw ForgeFailure.Invalid();
        return await ExecuteAsync(kind, args, draft);
    }

    protected static JsonObject Applied() => Wire.Tag("applied");
    protected static JsonObject Stale(string head) => ForgeFailure.Reject("stale_head", new JsonObject { ["head"] = head });
    protected static JsonObject AutoMerge(string method) => Wire.Tag("auto_merge_enabled", new JsonObject { ["method"] = method });

    protected static JsonObject EditFields(JsonObject args, string bodyField)
    {
        var fields = new JsonObject();
        if (args["title"] != null) fields["title"] = args.Required("title");
        if (args.Field("body") is { } body) fields[bodyField] = body;
        if (fields.Count == 0) throw ForgeFailure.Invalid();
        return fields;
    }

    protected static IEnumerable<(bool Added, JsonNode Value)> Changes(JsonObject args)
    {
        bool any = false;
        foreach (string operation in new[] { "add", "remove" })
            foreach (var item in args[operation]?.AsArray() ?? [])
            {
                any = true;
                yield return (operation == "add", item ?? throw ForgeFailure.Invalid());
            }
        if (!any) throw ForgeFailure.Invalid();
    }

    protected static async Task<JsonObject> SequentialAsync(IEnumerable<(string Name, Func<Task> Send)> operations)
    {
        var pending = operations.ToList();
        var done = new List<string>();
        foreach (var (name, send) in pending)
        {
            try { await send(); }
            catch (ForgeFailure failure)
            {
                if (done.Count == 0) throw;
                return Wire.Tag("partial", new JsonObject
                {
                    ["applied"] = Strings(done), ["unapplied"] = Strings(pending.Skip(done.Count).Select(op => op.Name)),
                    ["failure"] = failure.ActionError()
                });
            }
            done.Add(name);
        }
        return Applied();
    }

    protected static IEnumerable<JsonObject> Comments(JsonObject conversation) =>
        conversation["comments"].Rows().Concat(conversation["threads"].Rows().SelectMany(t => t["comments"].Rows()));

    protected static JsonObject Subject(JsonObject discussion, string id, bool includeDescription = false)
        => includeDescription && discussion["description"].Field("id") == id
            ? discussion["description"]!.AsObject() : Comments(discussion).FirstOrDefault(item => item.Field("id") == id) ?? throw ForgeFailure.Foreign();

    protected static JsonObject Thread(JsonObject discussion, string id)
        => discussion["threads"].Rows().FirstOrDefault(item => item.Field("id") == id) ?? throw ForgeFailure.Foreign();
}
