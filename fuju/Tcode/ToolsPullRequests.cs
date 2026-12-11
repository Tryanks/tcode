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

    private void ClearPullRequests()
    {
        prGeneration++;
        selectedPrKey = prConversation = prActionState = null;
        prFiles.Clear();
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
                    details.Add(Button($"{path}   +{file["additions"]} −{file["deletions"]}",
                        () => PullRequestFile = PullRequestFile == path ? "" : path));
                    details.Add(Show(() => PullRequestFile == path, () =>
                        Text(ToolString(file["patch"], "type") switch
                        {
                            "hunks" => ToolString(file["patch"], "content"),
                            "binary" => L("diff.binary"),
                            "oversized" => L("diff.truncated"),
                            _ => L("diff.no_text"),
                        }).Font(CodeFont).Selectable().Wrap()));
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
        await Task.WhenAll(conversation, state, NextPrFiles(key, generation));
        if (generation != prGeneration)
            return;
        prConversation = await conversation;
        prActionState = await state;
        PullRequestVersion++;
    }

    private async Task NextPrFiles(JsonNode key, long generation)
    {
        var result = await PrRead(key, "files", new() { ["cursor"] = prFilesCursor });
        if (generation != prGeneration || result is null)
            return;
        prFiles.AddRange(ToolItems(result["files"]));
        prFilesCursor = (string?)result["next_cursor"];
        PullRequestVersion++;
    }

    private async Task ApplyPrAction(JsonNode key, string type, JsonObject? content = null)
    {
        var generation = prGeneration;
        var data = PrTarget(key);
        var action = new JsonObject { ["type"] = type };
        if (content is not null)
            action["content"] = content;
        data["action"] = action;
        var response = await SendCommand("run_pull_request_action", data);
        if (response is null || generation != prGeneration)
            return;
        var result = response["content"];
        if (ToolString(result, "type") is "rejected" or "partial" or "failed" or "uncertain")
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
                column.Add(PrComment(item));
        foreach (var thread in ToolItems(discussion["threads"]))
        {
            var replies = Column(Text(ToolString(thread, "path")).Font(CodeFont)).Gap(4);
            foreach (var item in ToolItems(thread["comments"]))
                replies.Add(PrComment(item));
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

    private static Node PrComment(JsonNode item) =>
        Column(Text(ToolString(item["author"], "login")).FontWeight(600),
            Text(ToolString(item, "body")).Wrap().Selectable()).Gap(2);

    private Node PrActions(JsonNode key, JsonNode state, JsonNode? permissions)
    {
        var actions = Wrap().Gap(4);
        if (ViewOnly)
            return actions;
        string head = ToolString(state, "head");
        if (head.Length == 0)
            return actions;
        foreach (var verdict in ToolItems(permissions?["verdicts"]))
        {
            var value = verdict.ToString();
            actions.Add(Button(L($"pull_requests.review.verdict_{value}"), () => ApplyPrAction(key, "submit_review",
                new() { ["head"] = head, ["verdict"] = value })));
        }
        return actions;
    }
}
