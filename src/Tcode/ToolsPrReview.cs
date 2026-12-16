using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private bool PrIsCurrent(JsonNode key, long generation) =>
        !ViewOnly && generation == prGeneration && JsonNode.DeepEquals(key, selectedPrKey);

    private Action? focusPrComment;
    private readonly Dictionary<string, PrEditDraft> prCommentEdits = new(StringComparer.Ordinal);

    private Node PrCommentComposer(JsonNode key)
    {
        string title = PrLabel(key, "pull_requests.compose.comment_label");
        bool compact = Design.Compact;
        Node Editor(Action? posted)
        {
            bool CanPost() => !ViewOnly && JsonNode.DeepEquals(key, selectedPrKey)
                && !string.IsNullOrWhiteSpace(PullRequestComment) && prActionPending is not { IsCompleted: false };
            async Task Post()
            {
                if (!CanPost()) return;
                await ApplyPrAction(key, "comment", new() { ["body"] = PullRequestComment.Trim() });
                if (JsonNode.DeepEquals(key, selectedPrKey) && PullRequestComment.Length == 0)
                    posted?.Invoke();
            }

            var field = CollaborationField(TextArea(() => PullRequestComment, value => PullRequestComment = value)
                .Placeholder(L("pull_requests.compose.comment_placeholder")).AccessibleName(title), 3, 12);
            if (!compact) focusPrComment = () => field.Focus();
            field.OnKeyDown(e =>
            {
                if (e.Key != Key.Enter) return;
                var modifiers = e.Modifiers & ~(KeyModifiers.CapsLock | KeyModifiers.NumLock);
                var submit = OperatingSystem.IsMacOS() || OperatingSystem.IsIOS() ? KeyModifiers.Meta : KeyModifiers.Control;
                if (modifiers != submit) return;
                e.Handled = true;
                _ = Post();
            });
            var send = AccentButton(L("pull_requests.compose.comment"), () => _ = Post()).Enabled(CanPost);
            return Column(field, Row(send).Justify(Justify.End)).Gap(8).AlignItems(Align.Stretch);
        }

        Node control;
        if (compact)
        {
            var label = L(ViewOnly ? "pull_requests.compose.read_only" : "pull_requests.compose.add_comment_row");
            void Open()
            {
                if (!ViewOnly && JsonNode.DeepEquals(key, selectedPrKey))
                    _ = SettingsDialog(title, close => Editor(() => close(true)), compactSheet: true);
            }
            focusPrComment = Open;
            control = Button(label, Open).Height(44).Enabled(() => !ViewOnly);
        }
        else control = ViewOnly ? Text(L("pull_requests.compose.read_only")).FontSize(12).Color(Design.Muted) : Editor(null);
        return Column(Spacer().Height(1).Background(Design.Border), control).Gap(12)
            .AlignItems(Align.Stretch).Padding(0, 0, 0, 12);
    }

    private async Task PrEditText(JsonNode key, string label, string initial, Func<string, Task> save, bool allowEmpty = false)
    {
        var generation = prGeneration;
        var field = TextArea(initial).Height(135).AccessibleName(L(label));
        if (await Form(L(label), field, "pull_requests.compose.save") && PrIsCurrent(key, generation)
            && (allowEmpty || !string.IsNullOrWhiteSpace(field.Text)))
            await save(field.Text);
    }

    private static readonly (string Kind, string Emoji)[] PrReactions =
    [
        ("thumbs_up", "👍"), ("thumbs_down", "👎"), ("laugh", "😄"), ("hooray", "🎉"),
        ("confused", "😕"), ("heart", "❤️"), ("rocket", "🚀"), ("eyes", "👀")
    ];

    private Node PrComment(JsonNode key, JsonNode item, bool description = false, JsonNode? thread = null)
    {
        var body = ToolString(item, "body");
        string id = ToolString(item, "id");
        bool compact = Design.Compact;
        int font = compact ? 14 : 12, avatarSize = compact ? 24 : 20;
        string login = (string?)item["author"]?["login"] ?? L("pull_requests.conversation.ghost");
        string verdict = ToolString(item, "review_state") switch
        {
            "approved" => "approved", "changes_requested" => "changes_requested", "dismissed" => "dismissed",
            _ => description ? "opened" : "commented"
        };
        var avatar = Row(Text(System.Globalization.StringInfo.GetNextTextElement(login).ToUpperInvariant())
            .FontSize(avatarSize / 2).FontWeight(500).Color(Design.Muted)).Width(avatarSize).Height(avatarSize)
            .AlignItems(Align.Center).Justify(Justify.Center).CornerRadius(avatarSize / 2).Background(Design.MutedSurface);
        var header = Row(avatar, Text(login).FontWeight(500).FontSize(font).MaxLines(1),
            Text(PrLabel(key, "pull_requests.conversation." + verdict)).FontSize(font).Color(Design.Muted))
            .Gap(8).AlignItems(Align.Center);
        if (DateTimeOffset.TryParse(ToolString(item, "created_at"), out var created))
            header.Add(Text(ThreadAge(created.ToUnixTimeSeconds())).FontSize(font).Color(Design.Muted)
                .ToolTip(created.ToLocalTime().ToString("yyyy-MM-dd HH:mm")));
        if (item["edited_at"] != null)
            header.Add(Text(L("pull_requests.conversation.edited")).FontSize(font).Color(Design.Muted));
        header.Add(Spacer().Grow());

        var menu = new List<MenuEntry>();
        void Add(string label, Action action) => menu.Add(MenuFlyoutItem(L(label), WindowMenuAnchor.Action(window, action)));
        var reactions = ToolItems(item["reactions"]).Where(r => (long?)r["count"] > 0).ToArray();
        bool canReact = !ViewOnly && ToolBool(prConversation?["capabilities"], "reactions") && ToolBool(item, "viewer_can_react");
        Task React(string kind, bool reacted) => ApplyPrAction(key, "react", new()
            { ["subject_id"] = id, ["content"] = kind, ["reacted"] = reacted });

        void ReactionPicker()
        {
            _ = SettingsDialog(L("pull_requests.reactions.add"), close =>
            {
                var choices = Wrap().AlignItems(Align.Center).Gap(4);
                foreach (var (kind, emoji) in PrReactions)
                {
                    var name = L("pull_requests.reactions." + kind);
                    bool active = reactions.Any(r => ToolString(r, "content") == kind && ToolBool(r, "viewer_reacted"));
                    choices.Add(Button(emoji, () => { close(true); _ = React(kind, !active); })
                        .AccessibleName(name).ToolTip(name));
                }
                return choices;
            }, compactSheet: true);
        }
        if (!ViewOnly)
        {
            bool canEdit = description ? ToolBool(prConversation?["permissions"], "update")
                : ToolBool(item, "viewer_can_update") && item["review_state"] == null;
            if (canEdit)
            {
                var label = description ? "pull_requests.compose.edit_description" : "pull_requests.compose.edit";
                Add(label, () => _ = PrEditText(key, label, body, text => description
                    ? ApplyPrAction(key, "edit", new() { ["body"] = text })
                    : ApplyPrAction(key, "edit_comment", new() { ["comment_id"] = id, ["body"] = text }), description));
            }
            Add("pull_requests.compose.quote_reply", () =>
            {
                var quote = string.Join("\n", body.ReplaceLineEndings("\n").TrimEnd('\n').Split('\n').Select(line => "> " + line)) + "\n\n";
                if (thread != null)
                    _ = PrEditText(key, "pull_requests.compose.reply", quote, text => ApplyPrAction(key, "reply_to_thread",
                        new() { ["thread_id"] = ToolString(thread, "id"), ["body"] = text }));
                else
                {
                    PullRequestComment = string.IsNullOrWhiteSpace(PullRequestComment) ? quote : PullRequestComment + "\n\n" + quote;
                    window.Post(() => focusPrComment?.Invoke());
                }
            });
            if (canReact) Add("pull_requests.reactions.add_menu", ReactionPicker);
            menu.Add(MenuFlyoutSeparator());
        }
        if ((string?)item["url"] is { Length: > 0 } url)
        {
            Add("pull_requests.conversation.copy_comment_link", () => { if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(url); });
            menu.Add(MenuFlyoutItem(PrLabel(key, "pull_requests.open_on_host"), WindowMenuAnchor.Action(window, () => _ = OpenExternal(url))));
        }
        Add("pull_requests.conversation.copy_text", () => { if (window.Clipboard is { } clipboard) _ = clipboard.SetTextAsync(body); });
        if (canReact && reactions.Length == 0)
        {
            var add = Design.IconButton("sticker", L("pull_requests.reactions.add"), ReactionPicker, 14);
            if (!compact) add.Opacity(0).Hover(s => s.Opacity(1)).FocusVisible(s => s.Opacity(1)).InteractionStateFrom(header);
            header.Add(add);
        }
        header.Add(Design.IconButton("ellipsis", L("pull_requests.actions_for").Replace("%{number}", ToolString(key, "number")),
            () => { }, 14).MenuFlyout(menu.ToArray()));

        var content = Column(header).Gap(4).AlignItems(Align.Stretch).Padding(0, 8);
        if (!ViewOnly && prCommentEdits.TryGetValue(id, out var editDraft))
            content.Add(PrBodyEditor(key, item, description, editDraft));
        else if (body.Length > 0) content.Add(LinkedMarkdown(body));
        else if (description) content.Add(Text(L("pull_requests.conversation.no_description")).Color(Design.Muted));
        if (reactions.Length > 0)
        {
            var chips = Wrap().AlignItems(Align.Center).Gap(4);
            foreach (var reaction in reactions)
            {
                string kind = ToolString(reaction, "content");
                string emoji = PrReactions.FirstOrDefault(r => r.Kind == kind).Emoji ?? kind;
                var chip = Button($"{emoji} {reaction["count"]}", () => _ = React(kind, !ToolBool(reaction, "viewer_reacted")))
                    .AccessibleName(L("pull_requests.reactions." + kind)).Enabled(() => canReact);
                chips.Add(chip);
            }
            if (canReact) chips.Add(Design.IconButton("sticker", L("pull_requests.reactions.add"), ReactionPicker, 14));
            content.Add(chips);
        }
        return Column(content, Spacer().Height(1).Background(Design.Border)).AlignItems(Align.Stretch);
    }

    private Node PrBodyEditor(JsonNode key, JsonNode item, bool description, PrEditDraft edit)
    {
        string id = ToolString(item, "id");
        var field = CollaborationField(TextArea(() => edit.Text.Value, value => edit.Text.Value = value)
            .Placeholder(L("pull_requests.compose.comment_placeholder")).AccessibleName(L("pull_requests.compose.edit")), 3, 12);
        void Close()
        {
            if (prCommentEdits.TryGetValue(id, out var active) && ReferenceEquals(active, edit))
            {
                prCommentEdits.Remove(id);
                PullRequestVersion++;
            }
        }
        bool CanSave() => !ViewOnly && JsonNode.DeepEquals(key, selectedPrKey) && !edit.Busy.Value &&
            !string.IsNullOrWhiteSpace(edit.Text.Value) && (description ? ToolBool(prConversation?["permissions"], "update") : ToolBool(item, "viewer_can_update"));
        async Task Save()
        {
            if (!CanSave()) return;
            edit.Busy.Value = true;
            bool ok = description ? await ApplyPrAction(key, "edit", new() { ["body"] = edit.Text.Value })
                : await ApplyPrAction(key, "edit_comment", new() { ["comment_id"] = id, ["body"] = edit.Text.Value });
            edit.Busy.Value = false;
            if (ok) Close();
        }
        field.OnKeyDown(e =>
        {
            if (e.Key == Key.Escape && edit.Text.Value == edit.Initial && !edit.Busy.Value) { e.Handled = true; Close(); }
            var submit = OperatingSystem.IsMacOS() || OperatingSystem.IsIOS() ? KeyModifiers.Meta : KeyModifiers.Control;
            if (e.Key == Key.Enter && (e.Modifiers & ~(KeyModifiers.CapsLock | KeyModifiers.NumLock)) == submit)
            { e.Handled = true; _ = Save(); }
        });
        var editor = Column(field).AlignItems(Align.Stretch).Gap(8);
        if (edit.Initial != ToolString(item, "body"))
            editor.Add(Text(PrLabel(key, "pull_requests.compose.edit_conflict")).FontSize(12).Color(Design.Warning).Wrap());
        editor.Add(Row(Button(L("pull_requests.compose.cancel"), Close), AccentButton(L("pull_requests.compose.save"), () => _ = Save())
            .Enabled(CanSave)).Gap(8).Justify(Justify.End));
        window.Post(() =>
        {
            if (edit.FocusOnOpen && field.IsMounted) { edit.FocusOnOpen = false; field.Focus(); }
        });
        return editor;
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

    private async Task PrLineComment(JsonNode key, JsonNode file, string patch, bool oldSide, int? line)
    {
        var generation = prGeneration;
        var old = new Signal<bool>(oldSide);
        var range = TextField(line?.ToString() ?? "").Placeholder("12–14").AccessibleName(L("pull_requests.review.line_context")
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

    private async Task<bool> PrDraftEdit(JsonNode key, string type, JsonObject? content = null)
    {
        var generation = prGeneration;
        if (!PrIsCurrent(key, generation)) return false;
        var edit = new JsonObject { ["type"] = type };
        if (content != null) edit["content"] = content;
        var command = PrTarget(key);
        command["edit"] = edit;
        if (await SendCommand("edit_pull_request_review_draft", command) != null && PrIsCurrent(key, generation))
        {
            PullRequestVersion++;
            return true;
        }
        return false;
    }

    private JsonNode? ReviewDraft(JsonNode key) => ToolItems(SessionMeta?["pull_request_reviews"])
        .FirstOrDefault(d => JsonNode.DeepEquals(d["key"], key) && ToolString(d, "account") == ToolString(prConversation, "account"));

    private async Task OpenPrReview(JsonNode key, Rect anchor)
    {
        var generation = prGeneration;
        if (!PrIsCurrent(key, generation)) return;
        var summary = new Signal<string>(ToolString(ReviewDraft(key), "body"));
        var verdict = new Signal<string>("comment");
        var busy = new Signal<bool>(false);
        string saved = summary.Value;
        long changes = 0;
        Task writes = Task.CompletedTask;
        Task<bool> Save()
        {
            var previous = writes;
            string body = summary.Value;
            var next = Write();
            writes = next;
            return next;
            async Task<bool> Write()
            {
                await previous;
                if (!PrIsCurrent(key, generation)) return false;
                if (body == saved) return true;
                if (!await PrDraftEdit(key, "set_body", new() { ["body"] = body })) return false;
                saved = body;
                return true;
            }
        }
        async Task SaveAfterPause(long revision)
        {
            try { await Task.Delay(500, Unmounted); }
            catch (OperationCanceledException) { return; }
            if (revision == changes && PrIsCurrent(key, generation)) await Save();
        }
        var title = PrLabel(key, "pull_requests.review.sheet_title");
        await SettingsDialog(title, close =>
        {
            var allowed = ToolItems(prConversation?["permissions"]?["verdicts"]).Select(v => v.ToString()).ToHashSet();
            var comments = () => ToolItems(ReviewDraft(key)?["comments"]).ToArray();
            bool IsStale() => ToolString(ReviewDraft(key), "head") is { Length: > 0 } previous && prHead != previous;
            bool CanSubmit()
            {
                _ = Revision;
                return PrIsCurrent(key, generation) && prHead.Length > 0 && !busy.Value && allowed.Contains(verdict.Value)
                    && !IsStale() && !ToolBool(ReviewDraft(key), "uncertain") && comments().All(c => ToolBool(c, "placed"))
                    && (verdict.Value == "approve" || !string.IsNullOrWhiteSpace(summary.Value) || comments().Length > 0);
            }
            async Task Submit()
            {
                if (!CanSubmit()) return;
                busy.Value = true;
                changes++;
                bool applied = await Save() && await ApplyPrAction(key, "submit_review",
                    new() { ["head"] = prHead, ["verdict"] = verdict.Value });
                busy.Value = false;
                if (applied) close(true);
            }
            var field = CollaborationField(TextArea(() => summary.Value, value =>
            {
                summary.Value = value;
                _ = SaveAfterPause(++changes);
            }).Placeholder(L("pull_requests.review.summary_placeholder")).AccessibleName(L("pull_requests.review.summary_label")), 4, 10);
            field.OnKeyDown(e =>
            {
                var submitKey = OperatingSystem.IsMacOS() || OperatingSystem.IsIOS() ? KeyModifiers.Meta : KeyModifiers.Control;
                if (e.Key == Key.Enter && (e.Modifiers & ~(KeyModifiers.CapsLock | KeyModifiers.NumLock)) == submitKey)
                { e.Handled = true; _ = Submit(); }
            });
            var segments = Row().AlignItems(Align.Center).Gap(2).Padding(2).CornerRadius(8).Background(Design.Secondary);
            foreach (var option in new[] { "comment", "approve", "request_changes" })
            {
                if (option == "request_changes" && !ToolBool(prConversation?["capabilities"], "request_changes")) continue;
                string label = L("pull_requests.review.verdict_" + option);
                var choice = Row(Text(label).FontSize(Design.Compact ? 16 : 14)).AlignItems(Align.Center).Justify(Justify.Center)
                    .Height(Design.Compact ? 40 : 26).Grow().CornerRadius(6)
                    .Background(() => option == verdict.Value ? window.Theme.Get(Design.Popover) : Color.Transparent)
                    .Enabled(() => allowed.Contains(option)).Clickable(() => verdict.Value = option).AccessibleName(label);
                segments.Add(choice);
            }
            var status = Dynamic(() =>
            {
                _ = Revision;
                var draft = ReviewDraft(key);
                var panel = Column().AlignItems(Align.Stretch).Gap(4);
                if (IsStale())
                    panel.Add(Button(L("pull_requests.review.move_to_head"), () => PrDraftEdit(key, "move_to_head")));
                if (ToolBool(draft, "uncertain")) panel.Add(Text(L("pull_requests.review.uncertain_notice")).Wrap());
                var pending = comments();
                if (pending.Length > 0)
                    panel.Add(Row(Text(L(pending.Length == 1 ? "pull_requests.review.pending_count_one" : "pull_requests.review.pending_count")
                        .Replace("%{count}", pending.Length.ToString())).Color(Design.Muted),
                        Button(L("pull_requests.review.show"), () => { close(false); PrShowConversation = false; ShowPendingComments(key); })).Gap(8));
                return panel;
            });
            status.Visible(() =>
            {
                _ = Revision;
                return IsStale() || ToolBool(ReviewDraft(key), "uncertain") || comments().Length > 0;
            });
            var caption = Text(() => allowed.Contains("approve") ? L("pull_requests.review.caption_" + verdict.Value)
                : PrLabel(key, "pull_requests.review.author_only_comment")).FontSize(Design.Compact ? 14 : 12).Color(Design.Muted).Wrap();
            string SubmitLabel() => L(busy.Value ? "pull_requests.review.submitting" : "pull_requests.review.submit");
            var submit = Row(Text(SubmitLabel).FontSize(Design.Compact ? 16 : 14).Color(Color.White))
                .AlignItems(Align.Center).Justify(Justify.Center).Height(Design.Compact ? 44 : 26).Padding(8, 0)
                .CornerRadius(8).Background(Design.Blue).Opacity(() => CanSubmit() ? 1f : .5f)
                .Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(SubmitLabel).Focusable()
                .Clickable(() => _ = Submit()).Enabled(CanSubmit);
            return Column(status, field, segments, caption, Row(Spacer().Grow(), submit)).Gap(12).AlignItems(Align.Stretch);
        }, closeButton: false, compactSheet: true, anchor: anchor, popoverWidth: 450, alignPopoverRight: true);
        changes++;
        if (PrIsCurrent(key, generation)) await Save();
    }

    private void ShowPendingComments(JsonNode key)
    {
        _ = SettingsDialog(L("pull_requests.review.pending"), _ =>
        {
            var panel = Column().Gap(6).AlignItems(Align.Stretch);
            foreach (var comment in ToolItems(ReviewDraft(key)?["comments"]))
            {
                var id = comment["id"];
                string text = ToolString(comment, "body");
                panel.Add(Column(Text($"{comment["path"]}:{comment["start_line"]}–{comment["end_line"]}").Font(CodeFont),
                    Text(text).Wrap(), Row(
                        Button(L("pull_requests.review.edit_pending"), () => PrEditText(key, "pull_requests.review.edit_pending", text,
                            v => PrDraftEdit(key, "edit_comment", new() { ["id"] = id?.DeepClone(), ["body"] = v }))),
                        Button(L("pull_requests.review.remove_pending"), () => PrDraftEdit(key, "remove_comment",
                            new() { ["id"] = id?.DeepClone() }))).Gap(4)));
            }
            return panel;
        }, compactSheet: true);
    }
}
