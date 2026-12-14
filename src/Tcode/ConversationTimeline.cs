using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Imaging;
using Fuju.Theming;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly ColorToken BubbleFill = ColorToken.Define(Fuju.Color.Argb(0x0f1f2328), Fuju.Color.Argb(0x0feceef1));

    private readonly Signal<string?> focusedMessageAction = new(null);
    private void TrackMessageFocus(string key, bool focused)
    {
        if (focused) focusedMessageAction.Value = key;
        else if (focusedMessageAction.Value == key) focusedMessageAction.Value = null;
    }

    private Node MessageActions(ConversationEntry entry, Node actions, bool end)
    {
        var available = Row(actions).AlignItems(Align.Center).Justify(end ? Justify.End : Justify.Start);
        // Keep keyboard navigation and the action row in place while its controls are visually at rest.
        available.Opacity(() => Design.Compact || hoveredEntry.Value == entry.Key || focusedMessageAction.Value == entry.Key || entry.Key == latestUserKey ? 1 : 0);
        return available.Height(Design.Compact ? 44 : 24).FocusVisible(style => style.Opacity(1));
    }

    private Node RenderConversationEntry(ConversationEntry entry, Signal<ConversationPresentation.Answer>? response)
    {
        Node body;
        if (entry.Kind is "user_message" or "steer_requested" or "steer_accepted" or "assistant_message" or "plan" or "turn_time")
        {
            // A checkpoint or relay changes only the actions it offers. An unrelated snapshot
            // must keep the focused control and any open context menu attached to the message.
            var targets = new Signal<(RewindChoice? Rewind, ForkChoice? Fork)>(default);
            Effect.Start(() =>
            {
                _ = ConversationControlsRevision;
                var log = LiveTurn(HostId, SessionId);
                var user = entry.Kind is "user_message" or "steer_requested" or "steer_accepted";
                var answer = entry.FooterMessage?.Key ?? (entry.Kind is "assistant_message" or "plan" ? entry.Key : null);
                targets.Value = (user ? log?.RewindFor(entry.Key, SessionStatus) : null,
                    answer != null ? log?.ForkFor(answer, SessionStatus) : null);
            });
            body = Dynamic(() =>
            {
                var (rewind, fork) = targets.Value;
                return Reactive.Untracked(() => BuildConversationEntry(entry, rewind, fork, response));
            });
        }
        else body = BuildConversationEntry(entry);
        // A host update can change the available actions while a reader is on the message.
        // Keep the row and its accessibility subtree rooted at the same journal entry.
        return Column(body).AlignItems(Align.Stretch).Padding(0, 0, 0, entry.HasFollowingTurn ? 20 : 0)
            .TestId("chat-message/" + entry.Key);
    }

    private Node BuildConversationEntry(ConversationEntry entry, RewindChoice? availableRewind = null, ForkChoice? fork = null,
        Signal<ConversationPresentation.Answer>? response = null)
    {
        var value = entry.Data;
        string id = SessionId, host = HostId;
        Node Body(string text) => Text(text).FontSize(14).Color(Design.Muted).Wrap().Selectable();
        Node Code(string text) => Text(text).Font(CodeFont).Wrap().Selectable();
        Node item;
        switch (entry.Kind)
        {
            case "user_message":
            case "steer_requested":
            case "steer_accepted":
            case "steer_rejected":
                float px = Design.Compact ? 14 : 16, py = Design.Compact ? 9 : 10;
                var bubble = Column().Gap(4).Padding(px, py, px, py).CornerRadius(18).Background(BubbleFill);
                if (entry.Author.Length > 0) bubble.Add(Text(entry.Author).FontWeight(600).FontSize(12));
                bubble.Add(LinkedMarkdown(entry.Text));
                var user = Column().Gap(2).AlignItems(Align.Stretch);
                foreach (var path in Elements(value["attachments"]))
                    user.Add(AttachmentPreview(path.ToString()).AlignSelf(Align.End));
                if (!string.IsNullOrWhiteSpace(entry.Text)) user.Add(new ReadingColumn(bubble, bubble: true));
                if (entry.Kind is "steer_requested" or "steer_accepted")
                    user.Add(Text(L(entry.Kind == "steer_accepted" ? "chat.steered" : "chat.steering")));
                var controls = Wrap().Gap(2);
                var menu = CopyMenu(entry.Text);
                if (menu.Count > 0) controls.Add(CopyMessage(entry.Text, entry.Key));
                if (availableRewind is { } rewindTarget)
                {
                    var modes = rewindTarget.Modes.Select(mode => (MenuEntry)MenuFlyoutItem(L("rewind.mode." + mode),
                        () => _ = RewindMessage(host, id, entry.Key, rewindTarget, mode))).ToArray();
                    bool enabled = !rewindTarget.Blocked && !rewindTarget.Pending;
                    string label = L(rewindTarget.Pending ? "rewind.in_progress" : "rewind.action_menu");
                    controls.Add(Design.IconButton("undo", label, () => {}, 14, Design.Compact ? 30 : 24)
                        .MenuFlyout(modes).Enabled(enabled).AccessibleName(label).ToolTip(label).OnFocusChanged(focused => TrackMessageFocus(entry.Key, focused)));
                    menu.Add(MenuFlyoutSubItem(L("rewind.action_menu"), null, () => enabled, modes));
                }
                if (menu.Count > 0) user.Add(MessageActions(entry, controls, true));
                item = menu.Count == 0 ? user : user.ContextMenu(menu.ToArray());
                break;
            case "assistant_message":
            case "plan":
                string CurrentText() => response?.Value.Text ?? entry.Text;
                var assistant = Column(MessageMarkdown(CurrentText, () => response?.Value.Streaming == true, this)).Gap(2);
                var answerMenu = CopyMenu(CurrentText);
                assistant.Add(Show(() => !(response?.Value.ActionsInFooter ?? entry.ActionsInFooter),
                    () => MessageActions(entry, AnswerActions(entry, host, id, fork, CurrentText), false)));
                if (fork is {} through)
                    answerMenu.Add(MenuFlyoutItem(L("fork.action"), () => _ = ForkMessage(host, id, entry.Key, through), isEnabled: () => !through.Blocked));
                item = answerMenu.Count == 0 ? assistant : assistant.ContextMenu(answerMenu.ToArray());
                break;
            case "turn_time": item = TurnTime(entry, fork); break;
            case "work_log": item = WorkLog(entry); break;
            case "error": case "warning": case "provider_start_failed":
                var alert = entry.Kind != "warning" ? Design.Negative : Design.Warning;
                var message = Field(value, entry.Kind == "provider_start_failed" ? "error" : "message");
                item = ChatPanel(Column(Row(Design.Icon("triangle-alert", 14), Text(entry.Kind == "warning" ? message : L("chat.error_label")).FontSize(12))
                    .Foreground(alert).AlignItems(Align.Center).Gap(6), Show(() => entry.Kind != "warning", () => Text(message).Wrap().Selectable())).Gap(6));
                break;
            case "reasoning":
                item = ChatDisclosure(L("harness_options.reasoning"), () => LinkedMarkdown(entry.Text));
                break;
            case "image_read":
                string imagePath = Field(value, "path");
                item = ImageTile(Path.GetFileName(imagePath.Replace('\\', '/')), OriginalItem(id, entry.ItemId, 0),
                    120, 80, Field(value["image"], "data_base64"));
                break;
            case "file_change":
            case "turn_changes_updated":
                item = ChangedFiles(value["changes"], Field(value, "turn_id"), Field(value, "completeness") == "partial");
                break;
            case "command_execution":
            case "tool_call":
                if (entry.Kind == "tool_call" && Field(value, "name") is "tcode_visualize/visualize" or "mcp__tcode_visualize__visualize" &&
                    Field(value, "status") is "completed" or "in_progress" && value["input"] is JsonObject visual)
                {
                    item = new VisualCard(this, visual, Field(value, "status") == "in_progress");
                    break;
                }
                var isCommand = entry.Kind == "command_execution";
                string title = Field(value, isCommand ? "command" : "name");
                var output = new Signal<string>(isCommand ? entry.Text : Field(value, "output"));
                item = ToolDisclosure(entry, () =>
                {
                    var tool = Column().Gap(4).AlignItems(Align.Stretch);
                    if (value["input"] is { } input) tool.Add(Code(input is JsonArray array ? string.Join("\n", Elements(array)) : input.ToString()));
                    tool.Add(Text(() => output.Value).Font(CodeFont).Wrap().Selectable());
                    if (entry.Elided != 0)
                        tool.Add(Button(L("chat.load_full_output"), async () =>
                        {
                            if (host != HostId || id != SessionId) return;
                            var answer = await Query("read_item_output", new() { ["session_id"] = id, ["item_id"] = entry.ItemId });
                            if (Field(answer, "type") == "item_output") output.Value = Field(answer, "content");
                        }));
                    if (value["exit_code"] is { } exit) tool.Add(Body("$? = " + exit));
                    var images = Wrap().Gap(8);
                    int index = 0;
                    foreach (var image in Elements(value["image_reads"]))
                    {
                        images.Add(ImageTile($"{title} · {index + 1}", OriginalItem(id, entry.ItemId, index),
                            120, 80, Field(image, "data_base64")));
                        index++;
                    }
                    if (index > 0) tool.Add(images);
                    return tool;
                });
                break;
            case "subagent":
                item = Expander(Field(value, "agent_type") + " · " + Field(value, "description"), () => LinkedMarkdown(Field(value, "summary")));
                break;
            case "web_search": item = Body(Field(value, "query")); break;
            case "other": item = Body(Field(value, "summary")); break;
            case "provider_relay":
                item = Column(Body(L("chat.handed_over").Replace("%{to}", Field(value, "to_provider"))),
                    Expander(L("chat.relay_content"), () => Body(Field(value, "prompt"))));
                break;
            case "rewind_completed":
                var rewind = Column(Body(L("rewind.action")));
                var checkpoint = Field(value, "checkpoint_id");
                if (value["undo_token"] is not null)
                    rewind.Add(Button(L("rewind.undo"), () => Command("undo_rewind", new() { ["session_id"] = id, ["checkpoint_id"] = checkpoint })).Enabled(!ViewOnly));
                item = rewind;
                break;
            case "turn_completed":
                item = Body(L(Field(value, "status") == "failed" ? "chat.work_log_failed" : "chat.work_log_interrupted"));
                break;
            case "plan_mode_entered": item = Body(L("chat.plan_mode_entered")); break;
            case "context_compacted": item = Body(L("chat.context_compacted")); break;
            case "settings_kept": item = Body(L("chat.settings_kept")); break;
            case "session_moved":
                item = Body(L("chat.session_moved").Replace("%{from}", Field(value, "from")).Replace("%{to}", Field(value, "to")));
                break;
            case "record_withheld":
                var withheld = Column(Body(L("chat.record_withheld").Replace("%{size}", Field(value, "bytes") + " B")));
                if (value["row"] is { } at)
                    withheld.Add(Button(L("chat.load_record"), async token =>
                    {
                        var machine = connection;
                        if (machine is null) return;
                        try
                        {
                            var target = new JsonObject { ["type"] = "record", ["session_id"] = id, ["row"] = at.DeepClone() };
                            var loaded = await ReadOriginalRecord(machine, target, token);
                            if (SessionId != id || machine != connection || loaded?["event"] is null) return;
                            int offset = replica.Records.FindIndex(record => ReferenceEquals(record["event"], value));
                            if (offset >= 0)
                            {
                                replica.Records[offset] = loaded;
                                conversationLog.Invalidate();
                                Refresh();
                            }
                        }
                        catch (Exception exception) when (!token.IsCancellationRequested) { Error = exception.Message; }
                    }));
                item = withheld;
                break;
            case "unreadable_record": item = Body(L("chat.unreadable_record_one")); break;
            case "user_input_resolved": item = Body(L("chat.callback_card.answered_plain") + " · " + Field(value, "answers")); break;
            case "control_action": item = Body(Field(value, "action") + " " + Field(value, "detail")); break;
            case "worktree_resolved": item = Code(Field(value, "answer")); break;
            case "rewind_failed": item = Body(Field(value, "failure")); break;
            case "rewind_undone": item = Body(L("rewind.undo")); break;
            default: item = Body(Field(value, "message")); break;
        }
        return item;
    }

    private Node CopyMessage(string text, string? key = null, bool code = false) => CopyMessage(() => text, key, code);

    private Node CopyMessage(Func<string> text, string? key = null, bool code = false)
    {
        var copied = new Signal<bool>(false);
        async void Copy()
        {
            if (window.Clipboard is not { } clipboard) return;
            await clipboard.SetTextAsync(text());
            if (Unmounted.IsCancellationRequested) return;
            window.Post(() => copied.Value = true);
            try { await Task.Delay(2000, Unmounted); window.Post(() => copied.Value = false); }
            catch (OperationCanceledException) { }
        }
        return Dynamic(() => Design.IconButton(copied.Value ? "check" : "copy", L(code ? (copied.Value ? "chat.copied" : "chat.copy") : "chat.copy_message"), Copy, 14, Design.Compact ? 30 : 24)
            .Foreground(copied.Value ? Design.Positive : Design.Muted).OnFocusChanged(focused => { if (key != null) TrackMessageFocus(key, focused); }));
    }

    private ConversationLog? LiveTurn(string host, string id)
    {
        if (ViewOnly || host != HostId || id != SessionId || SessionStatus == null) return null;
        conversationLog.Read(host, id, Records, replica.SnapshotTurns, replica.SnapshotLength);
        return conversationLog;
    }

    private List<MenuEntry> CopyMenu(string text) => string.IsNullOrWhiteSpace(text) ? [] : CopyMenu(() => text);

    private List<MenuEntry> CopyMenu(Func<string> text) =>
        [MenuFlyoutItem(L("chat.copy_message"), () => { if (window.Clipboard is { } cb) _ = cb.SetTextAsync(text()); })];

    private Node AnswerActions(ConversationEntry entry, string host, string id, ForkChoice? choice,
        Func<string>? liveText = null)
    {
        var row = Wrap(CopyMessage(liveText ?? (() => entry.Text), entry.Key)).Gap(2);
        if (choice is {} fork)
        {
            string label = L(fork.Blocked ? "fork.blocked" : "fork.action");
            row.Add(Design.IconButton("git-branch", label, () => _ = ForkMessage(host, id, entry.Key, fork),
                14, Design.Compact ? 30 : 24).Enabled(!fork.Blocked).Foreground(Design.Muted).OnFocusChanged(focused => TrackMessageFocus(entry.Key, focused)));
        }
        return row;
    }

    private async Task<long?> AbsoluteActionTurn(string host, string id, string key, long projected)
    {
        if (host != HostId || id != SessionId) return null;
        if (replica.HistoryEnd - HistoryFrom != Records.Count) return projected;
        var row = conversationLog.Read(host, id, Records, replica.SnapshotTurns, replica.SnapshotLength).FirstOrDefault(row => row.Key == key);
        if (row == null) return null;
        var reply = await Query("thread_anchor_turn", new() { ["session_id"] = id, ["position"] = HistoryFrom + row.Position });
        return host == HostId && id == SessionId ? (long?)reply?["content"] : null;
    }

    private async Task ForkMessage(string host, string id, string key, ForkChoice choice)
    {
        bool Available() => !choice.Blocked && LiveTurn(host, id)?.ForkFor(key, SessionStatus) == choice;
        if (!Available() || await Dialog.Show(L("fork.confirm_title"), L("fork.confirm_turn"), L("fork.confirm"),
            close: L("rewind.cancel")) != ContentDialogResult.Primary || !Available()) return;
        var absolute = await AbsoluteActionTurn(host, id, key, choice.Turn);
        if (absolute == null || !Available()) return;
        await SelectResult(SendCommand("fork_thread", new() { ["id"] = id, ["at"] = new JsonObject
            { ["turn"] = absolute.Value, ["checkpoint_id"] = choice.Checkpoint } }));
    }

    private async Task RewindMessage(string host, string id, string key, RewindChoice choice, string mode)
    {
        bool Available() => LiveTurn(host, id)?.RewindFor(key, SessionStatus) is { Blocked: false, Pending: false } current &&
            current.Checkpoint == choice.Checkpoint && current.Turn == choice.Turn && current.Steer == choice.Steer && current.Modes.Contains(mode);
        if (!Available()) return;
        var absolute = await AbsoluteActionTurn(host, id, key, choice.Turn);
        if (absolute == null || !Available()) return;
        if (absolute == 0 && choice.Turn != 0 && choice.Steer == null && mode != "files" &&
            !Flag(SessionStatus?["rewind"], "first_turn_conversation")) return;
        var args = new JsonObject { ["session_id"] = id, ["turn"] = absolute.Value, ["mode"] = mode,
            ["checkpoint_id"] = choice.Checkpoint };
        if (choice.Steer != null) args["steer"] = choice.Steer;
        string previewKind = choice.Preview;
        string detail = L("rewind.mode." + mode);
        if (mode != "conversation" && previewKind != "none")
        {
            var preview = (await SendCommand("preview_rewind", args))?["content"];
            if (preview is null || !Available()) return;
            if (Field(preview, "type") == "refused")
            {
                Error = Field(preview["content"], "detail");
                if (Error.Length == 0) Error = Field(preview["content"], "reason");
                return;
            }
            var files = Elements(preview["content"]?["files"]?["files"]).Select(file => Field(file, "path"));
            var conflicts = Elements(preview["content"]?["conflicts"]).ToArray();
            detail += "\n" + string.Join("\n", files);
            if (conflicts.Length > 0)
                detail += "\n" + L("rewind.preview.conflicts").Replace("%{count}", conflicts.Length.ToString()) +
                    "\n" + string.Join("\n", conflicts.Select(file => Field(file, "path")));
        }
        if (await Dialog.Show(L("rewind.title"), detail, L("rewind.confirm"), close: L("rewind.cancel")) == ContentDialogResult.Primary &&
            Available())
        {
            args["client_id"] = rewindClient;
            Command("rewind_turn", args);
        }
    }

    private static readonly ColorToken EventFill = ColorToken.Define(Fuju.Color.Hex(0x1f2328).WithAlpha(.03f), Fuju.Color.Hex(0xeceef1).WithAlpha(.03f));
    private static readonly ColorToken FileAdd = ColorToken.Define(Fuju.Color.Hex(0x34c759), Fuju.Color.Hex(0x30d158));

    private Node ChangedFiles(JsonNode? changes, string turn = "", bool partial = false)
    {
        var data = Elements(changes).Select(change =>
        {
            string path = Field(change, "path"), patch = Field(change, "diff");
            var lines = patch.Split('\n');
            return (Path: path, Counted: patch.Length > 0,
                Added: lines.Count(line => line.StartsWith('+') && !line.StartsWith("+++")),
                Removed: lines.Count(line => line.StartsWith('-') && !line.StartsWith("---")));
        }).ToArray();
        if (data.Length == 0) return Stack();
        void Diff() { OpenTool("diff"); if (turn.Length > 0) ChooseScope(turn); }
        static Node Counts(int plus, int minus) => Row(
            Text("+" + plus).Font(CodeFont).FontSize(12).Color(FileAdd),
            Text("−" + minus).Font(CodeFont).FontSize(12).Color(Design.Negative)).Gap(4).AlignItems(Align.Center);
        string title = L("chat.changed_files").Replace("%{count}", data.Length.ToString());
        if (partial) title += " " + L("chat.changed_files_partial");
        var header = Row(RequestTile("files"), Text(title).FontSize(14).MaxLines(1).MinWidth(0).Grow(),
                Counts(data.Sum(f => f.Added), data.Sum(f => f.Removed)),
                ChatAction("", L("chat.view_diff"), Diff, secondary: true, height: 24).Padding(10, 0).ToolTip(L("chat.view_diff_tooltip")))
            .Gap(10).Padding(12, 9).AlignItems(Align.Center);
        var all = new Signal<bool>(false);
        return Column(header, Separator(), Dynamic(() =>
        {
            var chips = Wrap().Gap(6).Padding(12, 11).AlignItems(Align.Center);
            foreach (var file in data.Take(all.Value ? data.Length : 3))
            {
                var chip = Row(Text(Path.GetFileName(file.Path.Replace('\\','/')))
                    .Font(CodeFont).FontSize(12)).Gap(6).Height(28).Padding(8, 0).AlignItems(Align.Center);
                if (file.Counted) chip.Add(Counts(file.Added, file.Removed));
                chips.Add(chip.Border(1, Design.Border).CornerRadius(6).Hover(s => s.Background(Design.Hover))
                    .Clickable(Diff).AccessibleName(file.Path).ToolTip(file.Path));
            }
            if (data.Length > 3) chips.Add(ChatAction("", all.Value ? L("chat.show_fewer_files") :
                L("chat.more_files").Replace("%{count}", (data.Length - 3).ToString()), () => all.Value = !all.Value, height: 24));
            return chips;
        })).Padding(1).CornerRadius(14).Border(1, Design.Border).Background(EventFill).AlignItems(Align.Stretch);
    }

    private static async Task<JsonNode?> ReadOriginalRecord(Connection machine, JsonObject target, CancellationToken token)
    {
        var buffer = new MemoryStream();
        await machine.CopyOriginalAsync(target, buffer, token).ConfigureAwait(false);
        buffer.Position = 0;
        return await JsonNode.ParseAsync(buffer, cancellationToken: token).ConfigureAwait(false);
    }

    private static bool IsImagePath(string path) => Path.GetExtension(path).ToLowerInvariant() is
        ".jpg" or ".jpeg" or ".png" or ".webp" or ".gif" or ".svg" or ".bmp" or ".tiff" or ".tif" or ".avif" or ".heic";

    private Node AttachmentPreview(string path)
    {
        if (IsImagePath(path))
            return ImageTile(Path.GetFileName(path.Replace('\\', '/')), OriginalFile(path), 120, 120);
        var controls = Wrap(Text(path).Wrap());
        controls.Add(Button(L("export.download"), async token =>
        {
            if (connection is not { } machine) return;
            try
            {
                await FilePicker.Save(new() { SuggestedName = Path.GetFileName(path.Replace('\\', '/')) },
                    (stream, cancel) => machine.CopyOriginalAsync(new JsonObject { ["type"] = "file", ["path"] = path },
                        stream, cancel), token);
            }
            catch (Exception error) when (!token.IsCancellationRequested) { Error = error.Message; }
        }));
        return controls.Gap(4);
    }
}
