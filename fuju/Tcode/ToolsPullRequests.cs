using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] public partial string PullRequestReference { get; set; } = "";
    [State] public partial string PullRequestComment { get; set; } = "";
    [State] public partial long PullRequestVersion { get; set; }
    [State] public partial string PullRequestFile { get; set; } = "";

    private JsonNode? selectedPrKey;
    private JsonNode? prConversation;
    private JsonNode? prActionState;
    private readonly List<JsonNode> prFiles = [];
    private string? prFilesCursor;
    private long prGeneration;
    private Task<JsonNode?>? prActionPending;
    private string prBase = "", prHead = "";
    private readonly HashSet<string> prViewed = new(StringComparer.Ordinal);

    private void ClearPullRequests()
    {
        prGeneration++;
        selectedPrKey = prConversation = prActionState = null;
        prFiles.Clear();
        prViewed.Clear();
        prBase = prHead = "";
        prFilesCursor = null;
        PullRequestComment = PullRequestReference = PullRequestFile = "";
        PullRequestVersion++;
    }

    private Node PullRequestsView() => Column(
        Row(TextField(() => PullRequestReference, value => PullRequestReference = value)
                .Placeholder(L("pull_requests.dialog_placeholder")).Grow(),
            Button(L("pull_requests.dialog_link"), LinkPullRequest)
                .Enabled(() => !ViewOnly && PullRequestReference.Trim().Length > 0)).Gap(4),
        Dynamic(() =>
        {
            _ = Revision;
            var list = Column().Gap(4);
            var links = ToolItems(SessionMeta?["pull_requests"])
                .Where(link => ToolString(link, "source") != "dismissed").ToList();
            if (links.Count == 0)
                list.Add(Text(L("pull_requests.empty_title")));
            if (!ViewOnly && links.Any(link => link["watch"] != null))
            {
                bool paused = ToolBool(SessionMeta, "pull_request_watches_paused");
                list.Add(Button(L(paused ? "pull_requests.resume_monitoring" : "pull_requests.pause_monitoring"),
                    () => Command("set_pull_request_watches_paused", new() { ["session_id"] = SessionId, ["paused"] = !paused })));
            }
            foreach (var link in links)
            {
                if (link["key"] is not JsonNode key)
                    continue;
                var snapshot = link["snapshot"];
                string title = $"#{key["number"]} {ToolString(snapshot, "title")}";
                var row = Wrap(Button(title, () => ReadPullRequest(key))).Gap(4);
                if (link["url"] is JsonNode url)
                    row.Add(Button(L("pull_requests.media.open_in_browser"), () => OpenExternal(url.ToString())));
                if (!ViewOnly)
                {
                    bool watched = link["watch"] is not null;
                    row.Add(Button(L(watched ? "pull_requests.stop_watching" : "pull_requests.watch"),
                        () => Command("watch_pull_request", new()
                        {
                            ["session_id"] = SessionId, ["key"] = key.DeepClone(), ["watching"] = !watched,
                        })));
                    row.Add(Button(L("pull_requests.unlink"), async () =>
                    {
                        var session = SessionId;
                        var response = await SendCommand("unlink_pull_request", PrTarget(key));
                        if (response is not null && SessionId == session && JsonNode.DeepEquals(key, selectedPrKey))
                            ClearPullRequests();
                    }));
                }
                list.Add(row);
            }
            return list;
        }),
        Dynamic(() =>
        {
            _ = PullRequestVersion;
            if (selectedPrKey is not JsonNode key)
                return null;
            var details = Column().Gap(6);
            details.Add(Row(Text($"{key["repository"]} #{key["number"]}"),
                Button(L("pull_requests.detail.refresh_unloaded"), () => ReadPullRequest(key, true))).Gap(4));
            if (prConversation is not null)
                details.Add(PrDiscussion(key, prConversation));
            if (prActionState is not null)
                details.Add(PrActions(key, prActionState, prConversation?["permissions"]));
            if (prFiles.Count > 0)
            {
                details.Add(Text(L("pull_requests.detail.files")));
                foreach (var file in prFiles)
                {
                    var path = ToolString(file, "path");
                    var row = Wrap(Button($"{path}   +{file["additions"]} −{file["deletions"]}",
                        () => PullRequestFile = PullRequestFile == path ? "" : path)).Gap(4);
                    if (!ViewOnly)
                    {
                        bool viewed = prViewed.Contains(path);
                        row.Add(Button(L(viewed ? "pull_requests.files.mark_unviewed" : "pull_requests.files.mark_viewed"),
                            () => SetPrViewed(key, path, !viewed)));
                    }
                    details.Add(row);
                    details.Add(Show(() => PullRequestFile == path, () => PrFileView(key, file)));
                }
            }
            if (prFilesCursor is not null)
                details.Add(Button(L("pull_requests.detail.files"), () => NextPrFiles(key, prGeneration)));
            return details;
        })).Gap(8);

    private JsonObject PrTarget(JsonNode key) =>
        new() { ["session_id"] = SessionId, ["key"] = key.DeepClone() };

    private async Task LinkPullRequest()
    {
        string session = SessionId, reference = PullRequestReference.Trim();
        var result = await SendCommand("link_pull_request", new() { ["session_id"] = session, ["reference"] = reference });
        if (SessionId != session || result?["content"]?["key"] is not JsonNode key)
            return;
        PullRequestReference = "";
        await ReadPullRequest(key);
    }

    private async Task<JsonNode?> PrRead(JsonNode key, string type, JsonObject? args = null)
    {
        var data = PrTarget(key);
        var read = new JsonObject { ["type"] = type };
        if (args is not null)
            read["content"] = args;
        data["read"] = read;
        var response = await Query("pull_request", data);
        return response?["content"]?["response"]?["content"];
    }

    private async Task ReadPullRequest(JsonNode key, bool refresh = false)
    {
        var generation = ++prGeneration;
        if (!JsonNode.DeepEquals(key, selectedPrKey))
            PullRequestComment = "";
        selectedPrKey = key;
        prFiles.Clear();
        prViewed.Clear();
        prBase = prHead = "";
        prFilesCursor = null;
        prConversation = prActionState = null;
        PullRequestFile = "";
        PullRequestVersion++;
        if (refresh)
            await SendCommand("refresh_pull_request", PrTarget(key));
        if (generation != prGeneration)
            return;
        var conversation = PrRead(key, "conversation");
        var state = PrRead(key, "action_state");
        var viewed = PrRead(key, "viewed_files");
        await Task.WhenAll(conversation, state, viewed, NextPrFiles(key, generation));
        if (generation != prGeneration)
            return;
        foreach (var pair in ToolItems((await viewed)?["files"]).OfType<JsonArray>())
            if (pair.Count == 2 && pair[1]?.ToString() == "viewed")
                prViewed.Add(pair[0]!.ToString());
        prConversation = await conversation;
        prActionState = await state;
        PullRequestVersion++;
    }

    private async Task NextPrFiles(JsonNode key, long generation)
    {
        var result = await PrRead(key, "files", new() { ["cursor"] = prFilesCursor });
        if (generation != prGeneration || result is null)
            return;
        prBase = ToolString(result, "base");
        prHead = ToolString(result, "head");
        prFiles.AddRange(ToolItems(result["files"]));
        prFilesCursor = (string?)result["next_cursor"];
        PullRequestVersion++;
    }

    private async Task ApplyPrAction(JsonNode key, string type, JsonObject? content = null)
    {
        if (ViewOnly || prActionPending is { IsCompleted: false } || !JsonNode.DeepEquals(key, selectedPrKey))
            return;
        var generation = prGeneration;
        var data = PrTarget(key);
        var action = new JsonObject { ["type"] = type };
        if (content is not null)
            action["content"] = content;
        data["action"] = action;
        prActionPending = SendCommand("run_pull_request_action", data);
        var response = await prActionPending;
        if (response is null || generation != prGeneration)
            return;
        var result = response["content"];
        if (ToolString(result, "type") is "rejected" or "partial" or "failed" or "uncertain" or "merge_unconfirmed" or "rebase_stopped")
        {
            Error = result!.ToJsonString();
            return;
        }
        if (type == "comment")
            PullRequestComment = "";
        await ReadPullRequest(key);
    }

    private Node PrDiscussion(JsonNode key, JsonNode discussion)
    {
        var column = Column().Gap(8);
        foreach (var item in new[] { discussion["description"] }.Concat(ToolItems(discussion["comments"])))
            if (item is not null)
                column.Add(PrComment(key, item, ReferenceEquals(item, discussion["description"])));
        foreach (var thread in ToolItems(discussion["threads"]))
        {
            var replies = Column(Text(ToolString(thread, "path")).Font(CodeFont)).Gap(4);
            foreach (var item in ToolItems(thread["comments"]))
                replies.Add(PrComment(key, item));
            if (thread["replies_after"] is JsonNode cursor)
                replies.Add(Button(L("pull_requests.conversation.more_replies_unknown"), async () =>
                {
                    var generation = prGeneration;
                    var page = await PrRead(key, "thread_replies", new() { ["thread_id"] = ToolString(thread, "id"), ["after"] = cursor.ToString() });
                    if (generation != prGeneration || page == null || ToolString(thread,"replies_after") != cursor.ToString()) return;
                    if (thread["comments"] is JsonArray comments)
                        foreach (var item in ToolItems(page["comments"])) comments.Add(item.DeepClone());
                    thread["replies_after"] = page["after"]?.DeepClone();
                    PullRequestVersion++;
                }));
            if (!ViewOnly && ToolBool(thread, "viewer_can_reply"))
                replies.Add(Button(L("pull_requests.compose.reply"), () => PrEditText(key, "pull_requests.compose.reply", "", text =>
                    ApplyPrAction(key, "reply_to_thread", new() { ["thread_id"] = ToolString(thread, "id"), ["body"] = text }))));
            if (!ViewOnly && ToolBool(thread, "viewer_can_resolve"))
            {
                bool resolved = ToolBool(thread, "resolved");
                replies.Add(Button(L(resolved ? "pull_requests.compose.unresolve" : "pull_requests.compose.resolve"),
                    () => ApplyPrAction(key, "resolve_thread", new()
                    {
                        ["thread_id"] = ToolString(thread, "id"), ["resolved"] = !resolved,
                    })));
            }
            column.Add(replies);
        }
        if (!ToolBool(discussion, "complete"))
            column.Add(Text(L("pull_requests.conversation.capped_unknown")));
        if (!ViewOnly)
            column.Add(Row(TextField(() => PullRequestComment, v => PullRequestComment = v)
                    .Placeholder(L("pull_requests.compose.comment_placeholder")).Grow(),
                Button(L("pull_requests.compose.comment"), () => ApplyPrAction(key, "comment",
                    new() { ["body"] = PullRequestComment.Trim() })).Enabled(() => PullRequestComment.Trim().Length > 0)).Gap(4));
        return column;
    }

    private Node PrActions(JsonNode key, JsonNode state, JsonNode? permissions)
    {
        var link = ToolItems(SessionMeta?["pull_requests"]).FirstOrDefault(x => JsonNode.DeepEquals(x["key"], key));
        var form = Column().Gap(6);
        if (link?["snapshot"] is JsonNode snapshot)
            form.Add(PrLifecycle(key, link, snapshot, state));
        if (prConversation != null)
            form.Add(PrMetadata(key, prConversation));
        if (!ViewOnly && ToolString(state, "head").Length > 0)
            form.Add(PrReview(key, state, permissions));
        return form;
    }
}
