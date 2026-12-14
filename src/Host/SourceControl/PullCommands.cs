using System.Text.Json.Nodes;
using Tcode.Host.Forges;

namespace Tcode.Host;

public sealed partial class SourceControlModule
{
    private ViewedMarks marks = null!;
    private readonly ConversationMedia media = new();
    private readonly HashSet<PullKey> pullWrites = [];
    private long submissions;

    private void RegisterReviews()
    {
        marks = new ViewedMarks(host.DataDirectory);
        host.Query("pull_request", ReadPullAsync);
        host.Command("run_pull_request_action", ActAsync);
        host.Command("stop_stack_rebase", StopRebase);
        host.Command("set_pull_request_files_viewed", SetViewedAsync);
        host.Command("edit_pull_request_review_draft", EditDraftAsync);
        host.Started += StartPullSync;
    }

    private async Task<PullForge> OpenPullAsync(PullKey key, CancellationToken cancel)
    {
        var repository = new ForgeHosts(host.Settings).Selector(key.Host, key.Repository);
        if (repository.Key(key.Number) != key) throw ForgeFailure.Invalid();
        var api = await accounts.ConnectAsync(key.Host, cancel);
        return api.Kind switch
        {
            "github" => new GitHubForge(api, key, marks, cancel),
            "gitlab" => new GitLabForge(api, key, marks, cancel),
            "forgejo" or "gitea" => new ForgejoForge(api, key, marks, cancel),
            "bitbucket" => new BitbucketForge(api, key, marks, cancel),
            "azure" => new AzureForge(api, key, marks, cancel),
            _ => throw ForgeFailure.Unsupported()
        };
    }

    private async Task<JsonObject> ReadPullAsync(HostCall call)
    {
        var (session, key, link) = Linked(call);
        var read = call.Args["read"]?.DeepClone().AsObject() ?? throw new ProtocolException("decode_error", "Missing read operation.");
        var since = submissions;
        try
        {
            var forge = await OpenPullAsync(key, call.Cancel);
            var answer = await Task.Run(() => forge.ReadAsync(read, media), call.Cancel);
            if (answer.Field("type") == "conversation" && since == submissions && answer["content"].Field("account") is { } account
                && ReviewDrafts.Find(session, key, account) is { } draft && draft.Yes("uncertain"))
            {
                draft["uncertain"] = false;
                PullChanged(session);
            }
            long fresh = answer.Field("type") switch
            {
                "action_state" or "stack_state" => 0,
                "file_text" => 600, "viewed_files" => 15,
                "media" => Math.Max((answer["content"]?["content"].CountValue("expires_at") ?? 0) - Wire.Now / 1000, 0),
                _ => link["snapshot"].Field("state") == "merged" ? 600 : 60
            };
            return Wire.Tag("pull_request", new JsonObject { ["response"] = answer, ["fresh_for"] = fresh });
        }
        catch (ForgeFailure error) { throw error.ReadError(); }
    }

    private async Task<JsonObject> SetViewedAsync(HostCall call)
    {
        var (session, key, _) = Linked(call);
        PullRequestLinks.Writable(session);
        var paths = (call.Args["paths"]?.AsArray() ?? []).Select(item => item?.GetValue<string>() ?? "").ToArray();
        if (paths.Length == 0 || paths.Any(path => path.Length == 0) || call.Args["viewed"] == null)
            throw new ProtocolException("pull_request_invalid_read", "Choose files to mark.");
        var viewed = call.Args.Yes("viewed");
        try
        {
            var forge = await OpenPullAsync(key, call.Cancel);
            await Task.Run(() => forge.SetViewedAsync(paths, viewed), call.Cancel);
            return Wire.Unit();
        }
        catch (ForgeFailure error) { throw error.ReadError(); }
    }

    private async Task<JsonObject> EditDraftAsync(HostCall call)
    {
        var (session, key, _) = Linked(call);
        PullRequestLinks.Writable(session);
        var edit = call.Args["edit"]?.DeepClone().AsObject() ?? throw new ProtocolException("decode_error", "Missing draft operation.");
        try
        {
            var forge = await OpenPullAsync(key, call.Cancel);
            var account = await forge.AccountAsync();
            if (edit.Field("type") == "move_to_head")
            {
                var draft = ReviewDrafts.Find(session, key, account)?.DeepClone().AsObject();
                if (draft == null) return Wire.Unit();
                var page = await Task.Run(() => forge.AnchorDiffAsync(draft["comments"].Rows().Select(row => row.Required("path"))), call.Cancel);
                var revisions = await Task.Run(() => ReviewDrafts.ReanchorAsync(draft, page, forge.TextAsync), call.Cancel);
                Linked(call);
                ReviewDrafts.Move(session, key, account, draft.Text("head"), page.Head, revisions);
            }
            else
            {
                var page = edit.Field("type") == "add_comment" ? await Task.Run(
                    () => forge.AnchorDiffAsync([edit["content"].Identity("path")]), call.Cancel) : null;
                Linked(call);
                ReviewDrafts.Update(session, key, account, edit, page);
            }
            PullChanged(session);
            return Wire.Unit();
        }
        catch (ForgeFailure error) { throw error.ReadError(); }
    }

    private async Task<JsonObject> ActAsync(HostCall call)
    {
        var (session, key, link) = Linked(call);
        PullRequestLinks.Writable(session);
        var action = call.Args["action"]?.DeepClone().AsObject() ?? throw new ProtocolException("decode_error", "Missing pull request action.");
        var type = action.Required("type");
        static JsonObject Answer(JsonObject outcome) => Wire.Tag("pull_request_action", outcome);
        if (type is "merge" or "update_branch")
        {
            if (PullRequestLinks.NativeStack(session, key) != null) return Answer(ForgeFailure.Reject("invalid"));
            if (link["stack"].Field("status") != "none") return Answer(ForgeFailure.Reject("stack_unknown"));
        }
        if (!pullWrites.Add(key)) return Answer(ForgeFailure.Reject("operation_running"));
        try
        {
            var forge = await OpenPullAsync(key, call.Cancel);
            if (type is "merge_stack" or "rebase_stack")
                return Answer(await StartStackAsync(session, forge, action["content"]!.AsObject(), type == "rebase_stack", call.Cancel));
            string? account = null;
            JsonObject? draft = null;
            if (type == "submit_review")
            {
                account = await forge.AccountAsync();
                draft = ReviewDrafts.Find(session, key, account)?.DeepClone().AsObject();
                if (draft.Yes("uncertain")) return Answer(ForgeFailure.Reject("refused", new JsonObject
                {
                    ["messages"] = new JsonArray("Refresh the conversation before submitting this review again.")
                }));
            }
            Linked(call);
            JsonObject outcome;
            try { outcome = await Task.Run(() => forge.ActAsync(action, draft), call.Cancel); }
            catch (ForgeFailure error) { outcome = error.ActionError(); }
            if (outcome.Field("type") != "rejected")
            {
                if (type == "submit_review" && account != null && draft != null)
                {
                    submissions++;
                    ReviewDrafts.Submitted(session, key, account, draft, outcome);
                }
                if (outcome.Field("type") == "opened" && ulong.TryParse(outcome["content"].Field("number"), out var number)
                    && outcome["content"].Field("url") is { } url)
                {
                    var opened = key with { Number = number };
                    PullRequestLinks.Add(session, opened, url, "opened", true);
                    RequestPull(opened);
                }
                PullChanged(session);
                RequestPull(key);
            }
            return Answer(outcome);
        }
        catch (ForgeFailure error) { return Answer(error.ActionError()); }
        finally { pullWrites.Remove(key); }
    }
}
