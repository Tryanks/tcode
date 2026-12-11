using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Dictionary<(string Host, string Session), MessageDraft> messageDrafts = [];
    private readonly ConversationLog conversationLog = new();
    private ListNode<ConversationEntry, string>? messageList;
    private readonly string rewindClient = Guid.NewGuid().ToString("N");
    private string timelineThread = "";
    private (string Session, string Entry)? messageHit;
    private bool searchingPage;

    private void OpenMessageHit(JsonNode hit)
    {
        string session = Field(hit, "session_id");
        messageHit = (session, Field(hit, "entry_id"));
        SelectSession(session);
        window.Post(RevealMessageHit);
    }

    private void RevealMessageHit()
    {
        if (messageHit is not { } hit || hit.Session != SessionId || messageList is not { IsMounted: true } list) return;
        foreach (var key in new[] { "item//" + hit.Entry, "steer/" + hit.Entry })
        {
            int index = list.IndexOf(key);
            if (index >= 0)
            {
                messageHit = null;
                list.ScrollToIndex(index, ScrollAlignment.Center);
                return;
            }
        }
        if (HistoryFrom > 0 && !searchingPage) _ = FetchHitPage(hit, HistoryFrom);
        else if (HistoryFrom == 0 && Records.Count > 0) messageHit = null;
    }

    private async Task FetchHitPage((string Session, string Entry) hit, long before)
    {
        searchingPage = true;
        var page = await Query("session_history_page", new() { ["session_id"] = hit.Session, ["before"] = before, ["limit"] = 256 })
            .ConfigureAwait(false);
        window.Post(() =>
        {
            searchingPage = false;
            if (Unmounted.IsCancellationRequested || SessionId != hit.Session || messageHit != hit) return;
            replica.Prepend(hit.Session, before, page?["content"]);
            if (before == HistoryFrom) { messageHit = null; return; }
            Refresh();
            window.Post(RevealMessageHit);
        });
    }
    [State] private partial long ConversationControlsRevision { get; set; }

    private void OnConversationEvent(JsonNode envelope)
    {
        var message = envelope["event"];
        var content = message?["content"];
        switch (Field(message, "type"))
        {
            case "session_status_replaced": case "session_plan_replaced":
            case "providers_replaced": case "settings_snapshot": case "settings_replaced": case "scope_snapshot":
                ConversationControlsRevision++;
                break;
            case "rewind_prefill" when Field(content, "session_id") == SessionId && Field(content, "client_id") == rewindClient:
                var draft = CurrentMessageDraft();
                draft.Text.Value = Field(content, "text");
                draft.Files.Clear();
                foreach (var file in Elements(content?["attachments"]))
                    draft.Files.Add(new(Path.GetFileName(file.ToString()), file.ToString(), true, false));
                draft.Changes.Value++;
                break;
            case "session_snapshot": case "session_event":
                if (messageHit is { } hit && hit.Session == SessionId) { window.Post(RevealMessageHit); break; }
                if (messageList is { IsMounted: true } list && (SessionId != timelineThread || list.Count == 0 ||
                    list.LastVisibleIndex >= list.Count - 1))
                {
                    string thread = SessionId;
                    timelineThread = thread;
                    window.Post(() =>
                    {
                        if (list.IsMounted && thread == SessionId && list.Count > 0)
                            list.ScrollToIndex(list.Count - 1, ScrollAlignment.End);
                    });
                }
                break;
        }
    }

    private static string Field(JsonNode? value, string name) =>
        value is JsonObject obj ? obj[name]?.ToString() ?? "" : "";

    private static bool Flag(JsonNode? value, string name) =>
        value is JsonObject obj && obj[name] is JsonValue field && field.TryGetValue(out bool flag) && flag;

    private static IEnumerable<JsonNode> Elements(JsonNode? value) =>
        value is JsonArray array ? array.OfType<JsonNode>() : [];

    private sealed class MessageDraft
    {
        public Signal<string> Text { get; } = new("");
        public Signal<bool> Busy { get; } = new(false);
        public Signal<int> Changes { get; } = new(0);
        public List<MessageFile> Files { get; } = [];
        public int TextVersion { get; set; }
        public Action<bool>? FinishSpeech { get; set; }
    }


    private MessageDraft CurrentMessageDraft()
    {
        var key = (HostId, SessionId);
        if (!messageDrafts.TryGetValue(key, out MessageDraft? draft))
        {
            draft = new();
            draft.Text.Value = Field(SessionMeta, "draft_text");
            messageDrafts.Add(key, draft);
        }
        return draft;
    }

    private Node Conversation() => Column(
        Text(() => { _ = Revision; return Field(SessionStatus, "title"); })
            .FontSize(20).FontWeight(600).Wrap(),
        Show(() => { _ = Revision; return HistoryFrom > 0; },
            () => Button(L("chat.load_record"), async () => await LoadEarlier()).TestId("load-earlier")),
        ConversationHistory(),
        ScrollView(Dynamic(() => { _ = ConversationControlsRevision; _ = SessionId; return PendingDecisions(); })).MaxHeight(220),
        ScrollView(Dynamic(() => { _ = ConversationControlsRevision; _ = SessionId; return ActionsAboveComposer(); })).MaxHeight(175),
        Dynamic(() =>
        {
            string id = SessionId;
            string host = HostId;
            if (id.Length == 0)
                return Text(L("composer.no_session"));
            return MessageComposer(host, id, CurrentMessageDraft());
        }))
        .Gap(8).AlignItems(Align.Stretch).Grow().TestId("conversation");

    private Node ConversationHistory()
    {
        var list = List(() =>
            {
                _ = Revision;
                return conversationLog.Read(HostId, SessionId, Records);
            },
            entry => entry.Key,
            entry => RenderConversationEntry(entry)).Gap(8).Grow().TestId("conversation-timeline");
        messageList = list;
        return Column(
            list,
            Button(L("chat.scroll_end"), () => list.ScrollTo(0, float.PositiveInfinity)))
            .SelectionArea().AlignItems(Align.Stretch).Grow();
    }

    private Node MessageComposer(string host, string id, MessageDraft draft)
    {
        var editor = TextArea(() => draft.Text.Value, value => UpdateMessageText(id, draft, value))
            .Placeholder(L("mobile.message")).AccessibleName(L("mobile.message")).Height(82)
            .OnKeyDown(e =>
            {
                if (e.Key != Key.Enter) return;
                var modifiers = e.Modifiers & ~(KeyModifiers.CapsLock | KeyModifiers.NumLock);
                bool steer = modifiers == ((OperatingSystem.IsMacOS() || OperatingSystem.IsIOS()) ? KeyModifiers.Meta : KeyModifiers.Control);
                if (modifiers != KeyModifiers.None && !steer) return;
                e.Handled = true;
                if (!CanSend(draft)) return;
                _ = SubmitMessage(host, id, draft, steer);
            }).TestId("message-input");

        return Column(
            Dynamic(() =>
            {
                _ = draft.Changes.Value;
                var files = Wrap().Gap(4);
                foreach (var file in draft.Files)
                    files.Add(Button(file.Name + " ×", async () => await RemoveFile(host, id, draft, file))
                        .AccessibleName(L("attach.remove_file") + " " + file.Name));
                return files;
            }),
            editor,
            Wrap(
                VoiceInput(editor, host, id, draft),
                Button("@ / $", async () => await SuggestComposerContent(host, id, draft)).AccessibleName(L("composer.trigger_results")),
                Button(L("attach.attach_files"), async () => await ChooseFiles(host, id, draft)).Enabled(() => !draft.Busy.Value),
                Dynamic(() =>
                {
                    _ = ConversationControlsRevision;
                    var running = SessionStatus?["running_turn"] is not null;
                    var relay = SessionStatus?["relay_confirmation"] is not null;
                    var bar = Wrap().Gap(6);
                    if (relay)
                        bar.Add(Text(L("composer.relay_description")
                            .Replace("%{from}", SessionStatus?["relay_confirmation"]?[0]?.ToString())
                            .Replace("%{to}", SessionStatus?["relay_confirmation"]?[1]?.ToString())).Wrap());
                    bar.Add(Button(L(relay ? "composer.relay_confirm" : running ? "mobile.queue" : "composer.send"),
                        async () => await SubmitMessage(host, id, draft, false)).Enabled(() => CanSend(draft)).TestId("send-message"));
                    if (running && Flag(SessionStatus, "supports_steering"))
                        bar.Add(Button(L("mobile.steer"), async () => await SubmitMessage(host, id, draft, true))
                            .Enabled(() => CanSend(draft)));
                    if (running)
                        bar.Add(Button(L("composer.stop"), () => Command("interrupt", new() { ["session_id"] = id }))
                            .Enabled(!Flag(SessionStatus, "stopping")).TestId("stop-turn"));
                    return bar;
                })).Gap(6))
            .Gap(6).AlignItems(Align.Stretch)
            .Enabled(() => { _ = Revision; return !ViewOnly && !Flag(SessionStatus, "conversation_read_only"); });
    }

    private async void UpdateMessageText(string id, MessageDraft draft, string text)
    {
        draft.Text.Value = text;
        int version = ++draft.TextVersion;
        if (!Flag(SessionStatus, "draft")) return;
        try
        {
            await Task.Delay(200, Unmounted);
            if (draft.TextVersion == version && !Unmounted.IsCancellationRequested)
                Command("set_draft_text", new() { ["session_id"] = id, ["text"] = text });
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested) { }
    }

    private bool CanSend(MessageDraft draft)
    {
        _ = Revision;
        _ = draft.Changes.Value;
        return SessionId.Length != 0 && !ViewOnly && !Flag(SessionStatus, "conversation_read_only") &&
            !Flag(SessionStatus, "checkout_blocked") && !draft.Busy.Value &&
            (draft.FinishSpeech != null || !string.IsNullOrWhiteSpace(draft.Text.Value) || draft.Files.Count != 0 || Elements(SessionStatus?["terminal_contexts"]).Any());
    }

    private async Task SubmitMessage(string host, string id, MessageDraft draft, bool steer)
    {
        if (HostId != host || SessionId != id || !CanSend(draft)) return;
        if (draft.FinishSpeech is { } finish) { finish(steer); return; }
        string original = draft.Text.Value;
        if (await TryLocalComposerCommand(id, draft, original.Trim())) return;
        var files = draft.Files.ToArray();
        var paths = string.Join("\n", files.Where(file => !file.Whole).Select(file => file.Path));
        string text = string.Join("\n\n", new[] { original.Trim(), paths }.Where(part => part.Length != 0));
        var args = new JsonObject
        {
            ["session_id"] = id, ["text"] = text,
            ["attachment_paths"] = new JsonArray(files.Where(file => file.Whole).Select(file => (JsonNode?)JsonValue.Create(file.Path)).ToArray())
        };
        var planRequest = Elements(SessionStatus?["pending_approvals"]).FirstOrDefault(x => Field(x["kind"], "kind") == "plan");
        string command;
        if (planRequest is not null && text.Length != 0)
        {
            command = "respond_approval";
            args = new() { ["session_id"] = id, ["request_id"] = Field(planRequest, "id"),
                ["decision"] = new JsonObject { ["feedback"] = string.Join("\n", new[]{original.Trim()}.Concat(files.Select(f => f.Path))) } };
        }
        else if (SessionStatus?["relay_confirmation"] is JsonArray { Count: 2 } relay)
        {
            if (await Fuju.Fluent.Dialog.Show(L("composer.relay_title"),
                L("composer.relay_description").Replace("%{from}", relay[0]?.ToString()).Replace("%{to}", relay[1]?.ToString()),
                L("composer.relay_confirm"), close: L("composer.relay_cancel")) != Fuju.Fluent.ContentDialogResult.Primary ||
                SessionId != id || host != HostId || !CanSend(draft)) return;
            command = "confirm_relay_and_send";
        }
        else if (steer && SessionStatus?["running_turn"] is not null && Flag(SessionStatus, "supports_steering"))
            command = "steer";
        else
            command = "send_turn";

        draft.Busy.Value = true;
        var reply = await SendCommand(command, args).ConfigureAwait(false);
        window.Post(() =>
        {
            draft.Busy.Value = false;
            if (reply is null || Unmounted.IsCancellationRequested) return;
            if (draft.Text.Value == original) UpdateMessageText(id, draft, "");
            foreach (var file in files) draft.Files.Remove(file);
            draft.Changes.Value++;
        });
    }

    private Node ActionsAboveComposer()
    {
        var rows = Column().Gap(4).AlignItems(Align.Stretch);
        if (SessionStatus is not null)
        {
            string model = Field(SessionStatus, "requested_model");
            if (model.Length == 0) model = Field(SessionStatus, "running_model");
            rows.Add(Button(L("mobile.model") + " · " + ProviderTitle(Field(SessionStatus, "provider")) +
                (model.Length == 0 ? "" : " · " + model), async () => await ChooseConversationModel()).Enabled(!ViewOnly));
        }
        if (Plan?["steps"] is JsonArray { Count: > 0 } steps)
            rows.Add(Expander(L("chat.plan_title"), () => Column(
                Text(Field(Plan, "explanation")).Wrap(),
                Column(Elements(steps).Select(step => (Node)Text(
                    (Field(step, "status") switch { "completed" => "✓ ", "inProgress" => "● ", _ => "○ " }) + Field(step, "step")).Wrap()).ToArray()))));
        rows.Add(SessionActivity());
        var settings = Elements(SessionStatus?["provider_option_descriptors"]).ToArray();
        if (settings.Length != 0)
            rows.Add(Expander(L("composer.more_controls"), () => ProviderChoices(settings)));
        string id = SessionId;
        var queue = Elements(SessionStatus?["queued_messages"]).ToArray();
        for (int index = 0; index < queue.Length; index++)
        {
            JsonNode item = queue[index];
            var key = item["id"]?.DeepClone();
            JsonObject QueueArgs() => new() { ["session_id"] = id, ["id"] = key?.DeepClone() };
            var line = Wrap(Text(Field(item, "text")).Wrap()).Gap(6);
            if (Flag(item, "editable") && !ViewOnly)
            {
                if (Flag(SessionStatus, "supports_steering") && SessionStatus?["running_turn"] is not null)
                    line.Add(Button(L("mobile.steer"), () => Command("steer_queued", QueueArgs())));
                if (index > 0)
                {
                    var before = queue[index - 1]["id"]?.DeepClone();
                    line.Add(Button("↑", () => { var args = QueueArgs(); args["before"] = before?.DeepClone(); Command("move_queued", args); })
                        .AccessibleName(L("composer.reorder_queued")));
                }
                line.Add(Button(L("composer.drop_queued"), () => Command("drop_queued", QueueArgs())));
            }
            rows.Add(line);
        }
        foreach (var context in Elements(SessionStatus?["terminal_contexts"]))
        {
            var key = context["id"]?.DeepClone();
            rows.Add(Wrap(Text(Field(context, "terminal_label") + " · " + Field(context, "text")).Wrap(),
                Button(L("composer.remove_context"), () => Command("remove_terminal_context",
                    new() { ["session_id"] = id, ["context_id"] = key?.DeepClone() })).Enabled(!ViewOnly)).Gap(6));
        }
        return rows;
    }

    private Node ProviderChoices(JsonNode[] descriptors)
    {
        var options = Column().Gap(4);
        var selected = Elements(SessionStatus?["provider_option_selections"]);
        var session = SessionId;
        foreach (var descriptor in descriptors)
        {
            string id = Field(descriptor, "id"), label = Field(descriptor, "label");
            JsonNode? current = selected.FirstOrDefault(s => Field(s, "id") == id)?["value"] ?? descriptor["default_value"];
            void SetOption(JsonNode? value) => Command("set_active_option",
                new() { ["session_id"] = session, ["id"] = id, ["value"] = value?.DeepClone() });
            if (Field(descriptor, "kind") == "boolean")
                options.Add(CheckBox(label, () => (bool?)current == true, value => SetOption(JsonValue.Create(value))));
            else
            {
                var choices = Wrap().Gap(4);
                foreach (var choice in Elements(descriptor["options"]))
                {
                    string approval = Field(choice, "approval");
                    string policy = Field(Scope?["content"]?["policy"], "approval");
                    if (approval.Length != 0 && (policy == "reviewed_only" && approval != "reviewed" ||
                        policy == "no_unrestricted" && approval == "unrestricted")) continue;
                    var value = choice["value"];
                    choices.Add(Button((JsonNode.DeepEquals(value, current) ? "✓ " : "") + Field(choice, "label"), () => SetOption(value))
                        .Enabled(choice["unavailable"] is null));
                }
                options.Add(Column(Text(label).FontWeight(600), choices));
            }
        }
        return options.Enabled(!ViewOnly && !Flag(SessionStatus, "conversation_read_only"));
    }
}
