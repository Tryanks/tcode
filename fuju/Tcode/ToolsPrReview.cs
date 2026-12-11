using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private bool PrIsCurrent(JsonNode key, long generation) =>
        !ViewOnly && generation == prGeneration && JsonNode.DeepEquals(key, selectedPrKey);

    private async Task PrEditText(JsonNode key, string label, string initial, Func<string, Task> save, bool allowEmpty = false)
    {
        var generation = prGeneration;
        var field = TextArea(initial).Height(135).AccessibleName(L(label));
        if (await Form(L(label), field, "pull_requests.compose.save") && PrIsCurrent(key, generation)
            && (allowEmpty || !string.IsNullOrWhiteSpace(field.Text)))
            await save(field.Text);
    }

    private Node PrComment(JsonNode key, JsonNode item, bool description = false)
    {
        var body = ToolString(item, "body");
        var row = Wrap().Gap(4);
        var id = ToolString(item, "id");
        if (!ViewOnly && ToolBool(item, "viewer_can_update"))
        {
            var label = description ? "pull_requests.compose.edit_description" : "pull_requests.compose.edit";
            row.Add(Button(L(label), () => PrEditText(key, label, body, text => description
                ? ApplyPrAction(key, "edit", new() { ["body"] = text })
                : ApplyPrAction(key, "edit_comment", new() { ["comment_id"] = id, ["body"] = text }), description)));
        }
        var reactions = ToolItems(item["reactions"]).ToList();
        bool canReact = !ViewOnly && ToolBool(item, "viewer_can_react");
        foreach (var reaction in reactions)
        {
            string kind = ToolString(reaction, "content");
            string caption = $"{L("pull_requests.reactions." + kind)} {reaction["count"]}";
            row.Add(canReact ? Button(caption, () => React(kind, !ToolBool(reaction, "viewer_reacted"))) : Text(caption));
        }
        if (canReact)
        {
            string[] kinds = ["thumbs_up", "thumbs_down", "laugh", "hooray", "confused", "heart", "rocket", "eyes"];
            var kind = new Signal<string>(kinds[0]);
            row.Add(Button(L("pull_requests.reactions.add"), async () =>
            {
                var generation = prGeneration;
                var picker = ComboBox(() => kind.Value, v => kind.Value = v, () => kinds, v => v,
                    v => L("pull_requests.reactions." + v));
                if (await Form(L("pull_requests.reactions.add"), picker, "pull_requests.reactions.add") && PrIsCurrent(key, generation))
                    await React(kind.Value, true);
            }));
        }
        return Column(Text(ToolString(item["author"], "login")).FontWeight(600), Text(body).Selectable().Wrap(), row).Gap(2);

        Task React(string kind, bool reacted) => ApplyPrAction(key, "react", new()
            { ["subject_id"] = id, ["content"] = kind, ["reacted"] = reacted });
    }

    private async Task SetPrViewed(JsonNode key, string path, bool viewed)
    {
        var generation = prGeneration;
        var command = PrTarget(key);
        command["paths"] = new JsonArray(path);
        command["viewed"] = viewed;
        if (await SendCommand("set_pull_request_files_viewed", command) != null && PrIsCurrent(key, generation))
        {
            if (viewed) prViewed.Add(path); else prViewed.Remove(path);
            PullRequestVersion++;
        }
    }

    private Node PrFileView(JsonNode key, JsonNode file)
    {
        var patch = file["patch"];
        var text = ToolString(patch, "type") switch
        {
            "hunks" => ToolString(patch, "content"),
            "binary" => L("diff.binary"),
            "oversized" => L("diff.truncated"),
            _ => L("diff.no_text"),
        };
        var column = Column(ToolString(patch, "type") == "hunks" ? RenderDiff(file, text, false) : Text(text).Wrap());
        if (!ViewOnly && prHead.Length > 0 && ToolString(patch, "type") == "hunks")
            column.Add(Button(L("pull_requests.review.add_review_comment"), () => PrLineComment(key, file, text)));
        return column;
    }

    private async Task PrLineComment(JsonNode key, JsonNode file, string patch)
    {
        var generation = prGeneration;
        var old = new Signal<bool>(false);
        var range = TextField().Placeholder("12–14").AccessibleName(L("pull_requests.review.line_context")
            .Replace("%{start}", "…").Replace("%{end}", "…").Replace("%{path}", ToolString(file, "path")));
        var body = TextArea().Header(L("pull_requests.review.line_placeholder")).Height(110);
        var form = Column(CheckBox(L("pull_requests.conversation.base_side"), () => old.Value, v => old.Value = v), range, body).Gap(6);
        if (!await Form(ToolString(file, "path"), form, "pull_requests.review.add_to_review")
            || !PrIsCurrent(key, generation) || string.IsNullOrWhiteSpace(body.Text)) return;
        var numbers = range.Text.Replace('–', '-').Split('-', 2, StringSplitOptions.TrimEntries);
        if (!int.TryParse(numbers[0], out int start) || !int.TryParse(numbers[^1], out int end) ||
            !new UnifiedDiff(patch).Range(old.Value, start, end, out _, out _, out _))
        {
            Error = L("pull_requests.review.not_in_diff").Replace("%{host_name}", ToolString(key, "host"));
            return;
        }
        var path = ToolString(file, "path");
        await PrDraftEdit(key, "add_comment", new()
        {
            ["head"] = prHead, ["revision"] = old.Value ? prBase : prHead, ["path"] = path,
            ["side"] = old.Value ? "old" : "new", ["start_line"] = start, ["end_line"] = end, ["body"] = body.Text,
        });
    }

    private async Task PrDraftEdit(JsonNode key, string type, JsonObject? content = null)
    {
        var generation = prGeneration;
        if (!PrIsCurrent(key, generation)) return;
        var edit = new JsonObject { ["type"] = type };
        if (content != null) edit["content"] = content;
        var command = PrTarget(key);
        command["edit"] = edit;
        if (await SendCommand("edit_pull_request_review_draft", command) != null && PrIsCurrent(key, generation))
            PullRequestVersion++;
    }

    private Node PrReview(JsonNode key, JsonNode state, JsonNode? permissions)
    {
        return Dynamic(() =>
        {
            _ = Revision;
            var draft = ToolItems(SessionMeta?["pull_request_reviews"]).FirstOrDefault(d => JsonNode.DeepEquals(d["key"], key)
                && ToolString(d, "account") == ToolString(prConversation, "account"));
            string head = ToolString(state, "head");
            var body = ToolString(draft, "body");
            var panel = Column().Gap(4);
            foreach (var comment in ToolItems(draft?["comments"]))
            {
                string text = ToolString(comment, "body");
                panel.Add(Column(Text($"{comment["path"]}:{comment["start_line"]}–{comment["end_line"]}").Font(CodeFont),
                    Text(text).Wrap().Selectable(), Wrap(
                        Button(L("pull_requests.review.edit_pending"), () => PrEditText(key, "pull_requests.review.edit_pending", text,
                            v => PrDraftEdit(key, "edit_comment", new() { ["id"] = comment["id"]!.DeepClone(), ["body"] = v }))),
                        Button(L("pull_requests.review.remove_pending"), () => PrDraftEdit(key, "remove_comment",
                            new() { ["id"] = comment["id"]!.DeepClone() }))).Gap(4)));
            }
            if (body.Length > 0) panel.Add(Text(body).Wrap().Selectable());
            var row = Wrap(Button(L("pull_requests.review.summary_label"), () =>
                PrEditText(key, "pull_requests.review.summary_placeholder", body,
                    v => PrDraftEdit(key, "set_body", new() { ["body"] = v }), true))).Gap(4);
            if (draft != null)
                row.Add(Button(L("pull_requests.review.discard"), async () =>
                {
                    var generation = prGeneration;
                    if (await Form(L("pull_requests.review.discard_title"), Text(body).Wrap(), "pull_requests.review.discard_confirm")
                        && PrIsCurrent(key, generation)) await PrDraftEdit(key, "discard");
                }));
            if (ToolString(draft, "head") is { Length: > 0 } previous && previous != head)
                row.Add(Button(L("pull_requests.review.move_to_head"), () => PrDraftEdit(key, "move_to_head")));
            else foreach (var verdict in ToolItems(permissions?["verdicts"]))
            {
                string value = verdict.ToString();
                row.Add(Button(L("pull_requests.review.verdict_" + value), async () =>
                {
                    var generation = prGeneration;
                    if (await Form(L("pull_requests.review.verdict_" + value), Text(body).Wrap(), "pull_requests.review.submit")
                        && PrIsCurrent(key, generation))
                        await ApplyPrAction(key, "submit_review", new() { ["head"] = head, ["verdict"] = value });
                }));
            }
            panel.Add(row);
            return panel;
        });
    }
}
