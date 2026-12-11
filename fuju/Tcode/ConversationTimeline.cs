using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Imaging;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node RenderConversationEntry(ConversationEntry entry)
    {
        var value = entry.Data;
        string id = SessionId, host = HostId;
        Node Body(string text) => Text(text).Wrap().Selectable();
        Node Code(string text) => Text(text).Font(CodeFont).Wrap().Selectable();
        Node item;
        switch (entry.Kind)
        {
            case "user_message":
            case "steer_requested":
            case "steer_accepted":
            case "steer_rejected":
                var bubble = Column().Gap(4).Padding(14, 10, 14, 10).CornerRadius(14)
                    .Background(FluentColors.SystemFillColorNeutralBackground).MaxWidth(680);
                if (entry.Author.Length > 0) bubble.Add(Text(entry.Author).FontWeight(600).FontSize(12));
                bubble.Add(LinkedMarkdown(entry.Text));
                foreach (var path in Elements(value["attachments"])) bubble.Add(AttachmentPreview(path.ToString()));
                var user = Column(bubble).Gap(2).AlignItems(Align.End).AlignSelf(Align.End);
                if (entry.Kind is "steer_requested" or "steer_accepted")
                    user.Add(Text(L(entry.Kind == "steer_accepted" ? "chat.steered" : "chat.steering")));
                if (entry.Kind == "user_message") user.Add(TurnActions(entry, id, host));
                item = user;
                break;
            case "assistant_message":
            case "plan":
                item = Column(LinkedMarkdown(entry.Text), CopyMessage(entry.Text).AlignSelf(Align.Start)).Gap(2);
                break;
            case "reasoning":
                item = Expander(L("harness_options.reasoning"), () => LinkedMarkdown(entry.Text));
                break;
            case "image_read":
                item = value["image"]?["data_base64"]?.ToString() is { Length: > 0 } encoded
                    ? Image(ImageSource.FromBytes(Convert.FromBase64String(encoded))).Height(220).AccessibleName(Field(value, "path"))
                    : AttachmentPreview(Field(value, "path"));
                break;
            case "file_change":
            case "turn_changes_updated":
                item = ChangedFiles(value["changes"]);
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
                item = Expander(title.Length == 0 ? L("chat.work_log") : title, () =>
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
                    foreach (var image in Elements(value["image_reads"]))
                        if (Field(image, "data_base64") is { Length: > 0 } data)
                            tool.Add(Image(ImageSource.FromBytes(Convert.FromBase64String(data))).Height(180));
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
            case "provider_start_failed": item = Body(Field(value, "error")); break;
            default: item = Body(Field(value, "message")); break;
        }
        return Column(item).Padding(6).AlignItems(Align.Stretch);
    }

    private Node CopyMessage(string text) => SubtleButton(L("chat.copy"), async () =>
    {
        if (window.Clipboard is { } clipboard) await clipboard.SetTextAsync(text);
    }).AccessibleName(L("chat.copy_message")).FontSize(11);

    private Node TurnActions(ConversationEntry entry, string id, string host) => Dynamic(() =>
    {
        _ = ConversationControlsRevision;
        var actions = Wrap(CopyMessage(entry.Text)).Gap(2);
        if (ViewOnly || SessionStatus is null) return actions;
        long position = HistoryFrom + entry.Position;
        var options = new List<MenuEntry>();
        if (SessionStatus["fork_at"] is { } fork && !Flag(fork, "blocked"))
            options.Add(MenuFlyoutItem(L("fork.action"), () => _ = ForkMessage()));
        async Task ForkMessage()
        {
            if (await Dialog.Show(L("fork.confirm_title"), L("fork.confirm_turn"), L("fork.confirm"), close: L("rewind.cancel")) != ContentDialogResult.Primary) return;
            if (host != HostId || SessionId != id) return;
            var turn = await ResolveEntryTurn(id, position, entry);
            if (turn is { } index && host == HostId && SessionId == id)
                await SelectResult(SendCommand("fork_thread", new() { ["id"] = id, ["at"] = new JsonObject
                    { ["turn"] = index, ["checkpoint_id"] = conversationLog.CheckpointFor(entry.Position) } }));
        }
        if (SessionStatus["rewind"] is { } rewind && rewind["blocked"] is null)
            foreach (var choice in Elements(rewind["modes"]))
            {
                var mode = choice.ToString();
                options.Add(MenuFlyoutItem(L("rewind.mode." + mode),
                    () => _ = RewindMessage(host, id, position, entry, mode, Field(rewind, "preview"))));
            }
        if (options.Count != 0)
            actions.Add(SubtleButton("⋯").MenuFlyout(options.ToArray()).MinWidth(28)
                .AccessibleName(L("rewind.action_menu")).ToolTip(L("rewind.action_menu")));
        return actions;
    });

    private async Task<long?> ResolveEntryTurn(string id, long position, ConversationEntry entry)
    {
        if (id != SessionId) return null;
        if (replica.HistoryEnd - HistoryFrom == Records.Count)
        {
            var result = await Query("thread_anchor_turn", new() { ["session_id"] = id, ["position"] = position });
            return id == SessionId ? (long?)result?["content"] : null;
        }
        var marks = await Query("thread_turn_marks", new() { ["session_id"] = id });
        if (marks?["content"] is not JsonArray turns || SessionId != id) return null;
        var selected = new Signal<long?>(null);
        var choices = Elements(turns).Select(mark =>
        {
            long turn = (long)mark["turn"]!;
            string message = Field(mark, "message");
            return (Node)ToggleButton((turn + 1).ToString() + " · " + message, () => selected.Value == turn,
                active => selected.Value = active ? turn : null);
        }).ToArray();
        if (!await Form(entry.Text, ScrollView(Column(choices)).Height(280), "composer.context_window_apply")) return null;
        return selected.Value;
    }

    private async Task RewindMessage(string host, string id, long position, ConversationEntry entry, string mode, string previewKind)
    {
        if (host != HostId || SessionId != id) return;
        var turn = await ResolveEntryTurn(id, position, entry);
        if (turn is not { } index || host != HostId || SessionId != id) return;
        var args = new JsonObject { ["session_id"] = id, ["turn"] = index, ["mode"] = mode,
            ["checkpoint_id"] = conversationLog.CheckpointFor(entry.Position) };
        string detail = L("rewind.mode." + mode);
        if (mode != "conversation" && previewKind != "none")
        {
            var preview = (await SendCommand("preview_rewind", args))?["content"];
            if (preview is null) return;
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
            host == HostId && SessionId == id)
        {
            args["client_id"] = rewindClient;
            Command("rewind_turn", args);
        }
    }

    private Node ChangedFiles(JsonNode? changes)
    {
        var files = Column().Gap(4).AlignItems(Align.Stretch);
        foreach (var change in Elements(changes))
        {
            string path = Field(change, "path"), diff = Field(change, "diff");
            files.Add(Expander(path, () =>
            {
                if (diff.Length == 0) return Text(L("diff.no_text"));
                var lines = diff.Split('\n').Select(line =>
                {
                    var text = Span(line + "\n");
                    if (line.StartsWith('+')) text.Color(FluentColors.SystemFillColorSuccess);
                    else if (line.StartsWith('-')) text.Color(FluentColors.SystemFillColorCritical);
                    return text;
                }).ToArray();
                return Text(lines).Font(CodeFont).Wrap().Selectable();
            }));
        }
        return files;
    }

    private static async Task<JsonNode?> ReadOriginalRecord(Connection machine, JsonObject target, CancellationToken token)
    {
        var buffer = new MemoryStream();
        await machine.CopyOriginalAsync(target, buffer, token).ConfigureAwait(false);
        buffer.Position = 0;
        return await JsonNode.ParseAsync(buffer, cancellationToken: token).ConfigureAwait(false);
    }

    private static bool IsImagePath(string path) => Path.GetExtension(path).ToLowerInvariant() is
        ".jpg" or ".jpeg" or ".png" or ".webp" or ".gif" or ".svg" or ".bmp" or ".avif" or ".heic";

    private Node AttachmentPreview(string path)
    {
        var source = new Signal<ImageSource?>(null);
        var controls = Wrap();
        if (IsImagePath(path)) controls.Add(Button(path, async () =>
        {
            string host = HostId, session = SessionId;
            var response = await Query("read_image_preview", new() { ["path"] = path, ["pixels"] = 900, ["cover"] = false });
            if (session == SessionId && host == HostId && Field(response, "type") == "file_bytes")
                source.Value = ImageSource.FromBytes(Convert.FromBase64String(Field(response, "content")));
        }));
        else controls.Add(Text(path).Wrap());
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
        return Column(controls.Gap(4), Show(() => source.Value != null, () => Image(() => source.Value).Height(220).AccessibleName(path))).Gap(4);
    }
}
