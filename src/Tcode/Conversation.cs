using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Dictionary<(string Host, string Session), MessageDraft> messageDrafts = [];
    private readonly ConversationLog conversationLog = new();
    private ListNode<ConversationPresentation.Row, string>? messageList;
    private readonly string rewindClient = Guid.NewGuid().ToString("N");
    private readonly Signal<string?> hoveredEntry = new(null);
    private string? latestUserKey;
    private (string Host, string Session)? focusRequestedFor;
    private string timelineThread = "";
    private (string Session, string Entry)? messageHit;
    private bool searchingPage;

    private void OpenMessageHit(JsonNode hit)
    {
        string session = Field(hit, "session_id");
        OpenAtEntry(session, Field(hit, "entry_id"));
    }

    private void OpenAtEntry(string session, string? entry)
    {
        SelectSession(session);
        var slot = (paneOwner ?? this).ActivePane;
        slot.PendingEntry = null;
        if (string.IsNullOrEmpty(entry)) return;
        if (slot.View is { } view)
        {
            view.messageHit = (session, entry);
            window.Post(view.RevealMessageHit);
        }
        else slot.PendingEntry = entry;
    }

    private void RevealMessageHit()
    {
        if (messageHit is not { } hit || hit.Session != SessionId || messageList is not { IsMounted: true } list) return;
        if (hit.Entry.StartsWith('#') && long.TryParse(hit.Entry.AsSpan(1), out var target) && target >= HistoryFrom &&
            replica.HistoryEnd > target && replica.HistoryEnd - HistoryFrom == Records.Count)
        {
            var nearest = conversationLog.Read(HostId, SessionId, Records, replica.SnapshotTurns, replica.SnapshotLength).LastOrDefault(entry => HistoryFrom + entry.Position <= target);
            if (nearest != null && list.IndexOf(visibleEntryKeys.GetValueOrDefault(nearest.Key, nearest.Key)) is >= 0 and var index)
            {
                list.ScrollToIndex(index, ScrollAlignment.Center);
                messageHit = null;
                return;
            }
        }
        foreach (var key in new[] { "item//" + hit.Entry, "steer/" + hit.Entry })
        {
            int index = list.IndexOf(visibleEntryKeys.GetValueOrDefault(key, key));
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
            case "index_snapshot":
                foreach (var (key, saved) in messageDrafts)
                    if (key.Host == HostId && ThreadMeta(key.Session) is { } meta)
                    {
                        saved.Synchronize((string?)meta["draft_text"], saved.Editor?.IsComposing == true);
                        if (meta["draft_text"] != null) ResumePendingDraft(key.Session, saved);
                    }
                break;
            case "index_upsert_session":
                if (messageDrafts.TryGetValue((HostId, Field(content, "id")), out var changed))
                {
                    changed.Synchronize((string?)content?["draft_text"], changed.Editor?.IsComposing == true);
                    if (content?["draft_text"] != null) ResumePendingDraft(Field(content, "id"), changed);
                }
                break;
            case "index_remove_session":
                if (messageDrafts.Remove((HostId, Field(content, "session_id")), out var removed))
                    foreach (var transfer in removed.Transfers) transfer.Active?.Cancel();
                break;
            case "session_status_replaced":
                if (Flag(SessionStatus, "draft") && messageDrafts.TryGetValue((HostId, SessionId), out var active))
                    ResumePendingDraft(SessionId, active);
                TrackStops();
                DiscardResolvedRequests();
                RefillQueuedMessage();
                goto case "session_plan_replaced";
            case "session_plan_replaced":
            case "providers_replaced": case "settings_snapshot": case "settings_replaced": case "scope_snapshot":
                ConversationControlsRevision++;
                break;
            case "rewind_prefill" when Field(content, "session_id") == SessionId && Field(content, "client_id") == rewindClient:
                var draft = CurrentMessageDraft();
                UpdateMessageText(SessionId, draft,
                    MessageDraft.Join(Field(content, "text").TrimEnd(), draft.Text.Value.Trim()));
                foreach (var file in Elements(content?["attachments"]))
                    if (!draft.Files.Any(f => f.Path == file.ToString()))
                        draft.Files.Add(new(Path.GetFileName(file.ToString()), file.ToString(), true, false));
                draft.Changes.Value++;
                break;
            case "session_snapshot": case "session_event":
                if (Field(message, "type") == "session_snapshot" || Field(content?["event"], "type") is
                    "turn_checkpoint" or "steer_checkpoint" or "turn_started" or "turn_completed" or "provider_relay" or "checkpoints_cleared" or
                    "relay_undone" or "rewind_completed" or "rewind_undone" or "steer_accepted" or "steer_requested")
                    ConversationControlsRevision++;
                if (messageHit is { } hit && hit.Session == SessionId) { window.Post(RevealMessageHit); break; }
                if (messageList is { IsMounted: true } list && (SessionId != timelineThread || list.Count == 0 ||
                    AtTranscriptEnd(list)))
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

    private MessageDraft CurrentMessageDraft()
    {
        var key = (HostId, SessionId);
        if (!messageDrafts.TryGetValue(key, out MessageDraft? draft))
        {
            draft = new((string?)SessionMeta?["draft_text"]);
            messageDrafts.Add(key, draft);
        }
        return draft;
    }

    private bool EmptyDesktopDraft()
    {
        _ = Revision;
        return !Design.Compact && !Flag(SessionStatus, "conversation_read_only") && Flag(SessionStatus, "draft") &&
            !Elements(SessionStatus?["queued_messages"]).Any() && conversationLog.Read(HostId, SessionId, Records, replica.SnapshotTurns, replica.SnapshotLength).Count == 0;
    }

    private Node Conversation(Signal<bool>? inlineTools = null)
    {
        if (SessionId.Length == 0)
        {
            if (Field(Scope, "type") == "space" || ViewOnly || Design.Compact)
            {
                bool limited = Field(Scope, "type") == "space";
                string title = L(limited ? "member.empty_title" : ViewOnly ? "machines.access.mark" : "mobile.projects_empty");
                string detail = L(limited ? "member.empty_description" : ViewOnly ? "machines.access.composer" : "mobile.projects_help")
                    .Replace("%{machine}", Field(Hosting, "name"));
                return Column(Design.Icon("folder", 32), Text(title).FontSize(18).FontWeight(600),
                        Text(detail).Wrap().FontSize(14).Color(Design.Muted))
                    .AlignItems(Align.Center).Justify(Justify.Center).Gap(8).Grow();
            }
            return Stack().Grow();
        }
        var content = Column(
            Show(EmptyDesktopDraft, () => Stack().Grow()),
            Show(EmptyDesktopDraft, DraftGreeting),
            Show(() => { _ = Revision; return HistoryFrom > 0; },
                () => ChatAction("chevron-up", L("chat.load_record"), () => _ = LoadEarlier()).AlignSelf(Align.Center).TestId("load-earlier")),
            ConversationHistory().Visible(() => !EmptyDesktopDraft()),
            Show(() => { _ = ConversationControlsRevision; return SessionStatus?["running_turn"] != null; },
                () => new WorkingIndicator(this)),
            Show(() =>
            {
                _ = ConversationControlsRevision; _ = SessionId;
                return Elements(SessionStatus?["pending_approvals"]).Any() || SessionStatus?["pending_user_input"] != null ||
                    Elements(SessionStatus?["child_requests"]).Any();
            }, () => ScrollView(Dynamic(() => { _ = ConversationControlsRevision; return PendingDecisions(); })).MaxHeight(Math.Clamp(window.Size.Height * .42f, 140, 360))),
            Show(() =>
            {
                _ = ConversationControlsRevision; _ = SessionId;
                return Flag(SessionStatus, "stopping") || SessionStatus?["goal"] != null || SessionStatus?["turn_retry"] != null ||
                    Elements(SessionStatus?["queued_messages"]).Any() || Elements(SessionStatus?["terminal_contexts"]).Any() ||
                    Elements(SessionStatus?["review_comment_drafts"]).Any();
            }, () => ScrollView(Dynamic(() => { _ = ConversationControlsRevision; return ActionsAboveComposer(); })).MaxHeight(160)),
            Dynamic(() => inlineTools?.Value == true ? ToolActivityShortcuts() : null),
            Dynamic(() => SessionId.Length == 0 ? Text(L("composer.no_session")) :
                MessageComposer(HostId, SessionId, CurrentMessageDraft())),
            Show(() => { _ = ConversationControlsRevision; return !Design.Compact && Field(SessionStatus, "git_branch").Length > 0; },
                () => Dynamic(() => { _ = ConversationControlsRevision; return CheckoutFooter(); })),
            Show(EmptyDesktopDraft, RecentDraftThreads),
            Show(EmptyDesktopDraft, () => Stack().Grow())
        ).Gap(6).Padding(() => new Insets(0, 0, 0, EmptyDesktopDraft() ? 48 : 8)).AlignItems(Align.Stretch);
        var column = new ReadingColumn(content, resize: narrow => window.Post(() => narrowComposer.Value = narrow));
        if (OperatingSystem.IsBrowser()) column.Clip();
        AttachmentDropTarget(column);
        return column.Grow().TestId("conversation").OnPointerMoved(e =>
            {
                string? key = null;
                for (Node? n = e.Target; n != null; n = n.Parent)
                    if (n.TestIdentifier is { } tag && tag.StartsWith("chat-message/", StringComparison.Ordinal))
                    { key = tag["chat-message/".Length..]; break; }
                hoveredEntry.Value = key;
            });
    }

    private Node DraftGreeting()
    {
        string current = Field(SessionStatus, "project_id");
        var project = Common.Projects.GetValueOrDefault(current);
        bool scratch = project is null || Flag(project, "quick_chat");
        var projectButton = Row(scratch ? Design.Icon("message-square", 14) : ProjectArtwork(project, 18),
                Text(scratch ? L("sidebar.quick_chat") : Field(project, "name")).FontSize(scratch ? 14 : 20).FontWeight(scratch ? 400 : 600),
                Design.Icon("chevron-down", 12)).Gap(6).Padding(8, 2, 8, 2)
            .AlignItems(Align.Center).Border(1, Design.Border).CornerRadius(8)
            .Hover(s => s.Background(Design.Hover)).Clickable(() => (paneOwner ?? this).OpenPalette(scratch ? "" : current))
            .Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(L("chat.choose_project")).TestId("draft-project-picker");
        if (OperatingSystem.IsBrowser()) projectButton.Height(28);
        var hero = Column().Gap(12).Padding(0, 0, 0, 14).AlignItems(Align.Center);
        if (scratch)
        {
            hero.Add(Text(L("chat.slogan_quick.1")).FontSize(20).FontWeight(600));
            hero.Add(Row(projectButton, ChatAction("folder-plus", L("sidebar.add_project"), () => _ = AddProject())).Gap(8));
        }
        else
        {
            var words = L("chat.slogan_project.1").Split("%{project}", 2);
            var parts = new List<Node>();
            if (words[0].Trim().Length > 0) parts.Add(Text(words[0].Trim()).FontSize(20).FontWeight(600));
            parts.Add(projectButton);
            if (words.Length == 2 && words[1].Trim().Length > 0) parts.Add(Text(words[1].Trim()).FontSize(20).FontWeight(600));
            hero.Add(OperatingSystem.IsBrowser() ? new DraftHeading(parts) :
                Wrap(parts.ToArray()).Gap(8).AlignItems(Align.Center).Justify(Justify.Center));
        }
        return hero;
    }

    private Node RecentDraftThreads()
    {
        string project = Field(SessionStatus, "project_id");
        var owner = paneOwner ?? this;
        var recent = Common.Sessions.Values.Concat(owner.browsedThreads.Values).DistinctBy(s => Field(s, "id"))
            .Where(s => Field(s, "id") != SessionId && Field(s, "project_id") == project && s["archived_at"] == null &&
                s["parent_session_id"] == null && s["native_subagent"] == null && (string?)s["draft_text"] != "")
            .OrderByDescending(s => (long?)s["updated_at"] ?? 0).Take(3).ToArray();
        if (recent.Length == 0) return Stack();
        string caption = L("chat.continue_recent");
        var heading = OperatingSystem.IsBrowser()
            ? Row(SidebarChrome.FadingLabel(caption, 12, 500, Design.Muted).Height(16))
            : (Node)Text(caption).FontSize(12).Color(Design.Muted);
        var rows = Column(heading.Padding(10, 0, 10, 4)).Gap(2).AlignItems(Align.Stretch).Padding(0, 8, 0, 0);
        foreach (var session in recent)
        {
            string title = Field(session, "title"), id = Field(session, "id");
            var age = ThreadAge((long?)session["updated_at"] ?? 0);
            var label = OperatingSystem.IsBrowser() ? SidebarChrome.FadingLabel(title, 14, 400, Design.Ink)
                : Text(title).Grow().MinWidth(0).MaxLines(1).FontSize(14);
            rows.Add(Row(label, Text(age).FontSize(12).Color(Design.Muted)).Gap(12).Padding(10, 6, 10, 6)
                .AlignItems(Align.Center).CornerRadius(6).Hover(s => s.Background(Design.Hover))
                .Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(title).Clickable(() => SelectSession(id)));
        }
        return rows;
    }

    private Node ConversationHistory()
    {
        var presentation = new ConversationPresentation();
        var list = List(() =>
            {
                _ = Revision;
                return presentation.Update(HostId, SessionId, ConversationRows(), SessionStatus?["running_turn"] != null);
            },
            row => row.Entry.Key,
            row => RenderConversationEntry(row.Entry, row.Response)).Gap(16).Grow().TestId("conversation-timeline");
        messageList = list;
        var jump = Show(() => list.ViewportSize.Height > 0 &&
                list.MaxScrollOffset.Y - list.ScrollOffset.Y > list.ViewportSize.Height,
            () => ChatAction("chevron-down", L("chat.scroll_end"), () => list.ScrollToIndex(list.Count - 1, ScrollAlignment.End), height: 24)
                .Padding(12, 0).Background(Design.Secondary).Border(1, Design.Border).CornerRadius(10).TestId("scroll-to-end"));
        return Column(new BottomAlignedHistory(this, list, jump).Grow())
            // Allow for the composer's 1px painted border, then the 8px last-item
            // inset and desktop viewport inset. The column already provides 6px.
            .SelectionArea().Padding(0, 0, 0, Design.Compact ? 3 : 11).AlignItems(Align.Stretch).Grow();
    }

    private string? ComposerRestriction()
    {
        _ = ConversationControlsRevision;
        var owner = paneOwner ?? this;
        _ = owner.SettingsRevision;
        if (ViewOnly)
            return L("machines.access.composer").Replace("%{machine}", owner.HostLabel?.Invoke() ??
                (IsLocalHost ? L("hosts.this_computer") : Field(Hosting, "name")));
        if (Flag(SessionStatus, "conversation_read_only") || SessionMeta?["native_subagent"] != null)
            return L("agents.readonly");
        if (!Online && connection is { CanRetry: false }) return L("mobile.offline_message");
        if (owner.projectMoves?["moving"] is JsonArray { Count: > 0 } moves &&
            (string?)(SessionStatus?["project_id"] ?? SessionMeta?["project_id"]) is { } project &&
            Elements(moves).FirstOrDefault(m => Field(m, "project_id") == project) is { } move)
            return L("machines.move.composer").Replace("%{machine}", owner.GroupMachineTitle(Field(move, "machine")));
        return null;
    }

    private bool ComposerEditable => ComposerRestriction() == null;

    private string ComposerPlaceholder() => ComposerRestriction() ??
        L(Elements(SessionStatus?["pending_approvals"]).Any(row => Field(row["kind"], "kind") == "plan")
            ? "composer.plan_feedback_placeholder" : Design.Compact ? "mobile.message" : "composer.placeholder");

    private Node MessageComposer(string host, string id, MessageDraft draft)
    {
        var surface = new ComposerSurface(Design.Compact);
        var completions = new ComposerSuggestions(this, host, id, draft);
        var editor = TextArea(() => draft.Text.Value, value =>
            {
                UpdateMessageText(id, draft, value);
                completions.Edited(value);
            })
            .Placeholder(ComposerPlaceholder)
            .AccessibleName(L("mobile.message")).MinWidth(0).MinHeight(Design.Compact ? 60 : 36).MaxHeight(118).FontSize(15).LineHeight(22).Padding(10, Design.Compact ? 8 : 4)
            .Background(Fuju.Color.Transparent).Border(0, Fuju.Color.Transparent)
            .Hover(s => s.Background(Fuju.Color.Transparent))
            .Focused(s => s.Background(Fuju.Color.Transparent).Border(0, Fuju.Color.Transparent))
            .Disabled(s => s.Background(Fuju.Color.Transparent).Border(0, Fuju.Color.Transparent))
            .OnKeyDown(e =>
            {
                if (e.Target is TextEditorNode { IsComposing: true }) return;
                var modifiers = e.Modifiers & ~(KeyModifiers.CapsLock | KeyModifiers.NumLock);
                if (!OperatingSystem.IsBrowser() && window.Clipboard != null && e.Target is TextEditorNode target &&
                    (modifiers == (OperatingSystem.IsMacOS() || OperatingSystem.IsIOS() ? KeyModifiers.Meta : KeyModifiers.Control) &&
                     (e.Key.IsCharacter && e.Key.CodePoint is 'v' or 'V' || e.Code == Fuju.Platform.KeyCode.KeyV) ||
                     modifiers == KeyModifiers.Shift && e.Code == Fuju.Platform.KeyCode.Insert))
                {
                    e.Handled = true;
                    PasteAttachments(host, id, draft, target);
                    return;
                }
                if (BlockingQuestion is { } request)
                {
                    if (modifiers == KeyModifiers.None && e.Key.IsCharacter && e.Key.CodePoint is >= '1' and <= '9' &&
                        AnswerFromComposer(request, draft, e.Key.CodePoint - '1'))
                    {
                        e.Handled = true;
                        return;
                    }
                }
                else if (completions.Handle(e)) return;
                if (e.Key != Key.Enter) return;
                bool steer = modifiers == ((OperatingSystem.IsMacOS() || OperatingSystem.IsIOS()) ? KeyModifiers.Meta : KeyModifiers.Control);
                if (modifiers != KeyModifiers.None && !steer) return;
                e.Handled = true;
                if (!CanSend(draft))
                {
                    if (draft.FilesUnsettled) Error = L("attach.wait_for_files");
                    return;
                }
                _ = SubmitMessage(host, id, draft, steer);
            })
            .OnKeyUp(e =>
            {
                if (e.Key == Key.ArrowLeft || e.Key == Key.ArrowRight || e.Key == NamedKey.Home || e.Key == NamedKey.End)
                    completions.Moved();
            })
            .OnPointerReleased(_ => completions.Moved()).TestId("message-input");
        editor.OnFocusChanged(focused =>
        {
            surface.SetFocus(focused);
            if (!focused && ThreadMeta(id) is { } meta)
                draft.Synchronize((string?)meta["draft_text"], editor.IsComposing);
        });
        completions.Editor = editor;
        draft.Editor = editor;
        if (focusRequestedFor != (host, id) && !Design.Compact)
        {
            window.Post(() =>
            {
                if (focusRequestedFor == (host, id) || !editor.IsMounted || SessionId != id || HostId != host || Page != "chat" || ViewOnly ||
                    (paneOwner ?? this).ActivePane.Id != (paneSlot?.Id ?? 0)) return;
                for (Node? n = editor; n != null; n = n.Parent) if (!n.IsVisible) return;
                focusRequestedFor = (host, id);
                // A click on a thread moves typing to that thread. An active dialog or editor keeps focus.
                var current = window.FocusedNode;
                if (current is TextEditorNode) return;
                if (current != null)
                {
                    for (Node? n = current; n != null; n = n.Parent)
                    {
                        if (n.TestIdentifier?.StartsWith("thread-", StringComparison.Ordinal) != true) continue;
                        editor.Focus();
                        return;
                    }
                }
                else editor.Focus();
            });
        }

        var leading = Row().Gap(4).AlignItems(Align.Center).Grow().MinWidth(0);
        var attachments = new List<MenuEntry>();
        if (FilePicker.IsSupported)
        {
            attachments.Add(MenuFlyoutItem(L("attach.attach_files"), () => _ = ChooseFiles(host, id, draft)));
            attachments.Add(MenuFlyoutItem(L("attach.photo_library"), () => _ = ChooseFiles(host, id, draft, true)));
        }
        if (FilePicker.CanPickFolder && IsLocalHost)
            attachments.Add(MenuFlyoutItem(L("attach.attach_folder"), () => _ = ChooseFolder(host, id, draft)));
        if (!OperatingSystem.IsBrowser() && window.Clipboard != null)
            attachments.Add(MenuFlyoutItem(L("attach.paste"), () => PasteAttachments(host, id, draft, null)));
        attachments.Add(MenuFlyoutItem(L("composer.trigger_results"), completions.ShowAll));
        leading.Add(Design.IconButton("plus", L("attach.add"), () => { }, 16, Design.Compact ? 44 : 32)
            .MenuFlyout(attachments.ToArray()).Enabled(() => !draft.Busy.Value && !draft.SelectingFiles.Value));
        leading.Add(Dynamic(() => { _ = ConversationControlsRevision; return ComposerModelControls(); }));
        if (Design.Compact) leading.Add(Spacer().Grow());
        leading.Add(VoiceInput(editor, host, id, draft));

        var form = Column(
            Dynamic(() =>
            {
                _ = draft.Changes.Value;
                var files = Wrap().Gap(4);
                foreach (var file in draft.Files)
                {
                    if (!IsImagePath(file.Path))
                    {
                        files.Add(Button(file.Name + " ×", () => RemoveFile(host, id, draft, file))
                            .AccessibleName(L("attach.remove_file") + " " + file.Name));
                        continue;
                    }
                    var original = OriginalFile(file.Path);
                    var thumbnail = ImageTile(file.Name, original, 18, 18);
                    var open = Row(thumbnail, Text(file.Name).Font(Design.Mono).FontSize(12).MaxLines(1))
                        .Gap(4).AlignItems(Align.Center).Focusable().Clickable(() => OpenImage(file.Name, null, original));
                    if (file.Scale is { } scale)
                        open.Add(Text(L("attach.scaled").Replace("%{size}", scale.Result)).FontSize(12).Color(Design.Muted)
                            .ToolTip(L("attach.scaled_detail").Replace("%{from}", scale.Original).Replace("%{to}", scale.Result)));
                    files.Add(Row(open, Design.IconButton("close", L("composer.remove_image"),
                            () => RemoveFile(host, id, draft, file), 12, 20))
                        .Gap(4).AlignItems(Align.Center).Padding(4, 2).CornerRadius(6).Background(Design.Secondary));
                }
                foreach (var transfer in draft.Transfers) files.Add(TransferTile(host, id, draft, transfer));
                return files;
            }),
            editor,
            Row(
                leading,
                Dynamic(() => { _ = ConversationControlsRevision; return SendControls(host, id, draft); })
            ).Gap(4).AlignItems(Align.Center).Padding(0, Design.Compact ? 6 : 0, 0, 0))
            .Gap(Design.Compact ? 0 : 4)
            .Padding(Design.Compact ? 13 : 15, Design.Compact ? 11 : 13)
            .Border(1, Fuju.Color.Transparent).AlignItems(Align.Stretch);
        surface.SetForm(form);
        surface.Enabled(() => ComposerEditable);
        if (!Design.Compact) return Column(completions, surface).AlignItems(Align.Stretch);
        return Column(completions, surface, Show(() => ComposerEditable,
                () => Dynamic(() => { _ = ConversationControlsRevision; return CompactComposerDrawer(); })))
            .AlignItems(Align.Stretch);
    }

    private Node ComposerModelControls()
    {
        if (SessionStatus == null) return Row();
        string model = Field(SessionStatus, "requested_model");
        if (model.Length == 0) model = Field(SessionStatus, "running_model");
        if (model.Length == 0) model = L("composer.default_model");
        else
        {
            string provider = Field(SessionStatus, "provider");
            var catalog = Field(SessionStatus, "acp_agent_id") is { Length: > 0 } acp
                ? Providers?["acp_models"]?[acp] : Providers?["model_catalogs"]?[provider];
            var entry = Elements(catalog).FirstOrDefault(m => Field(m, "id") == model);
            if (Field(entry, "display_name") is { Length: > 0 } label) model = label;
        }
        bool narrow = narrowComposer.Value || Design.Compact;
        if (SessionStatus["collaboration_id"] is { } team &&
            Elements(Settings?["collaborations"]).FirstOrDefault(c => Field(c, "id") == team.ToString()) is { } active &&
            OptionalValue(Field(active, "name")) is { } name) model = name;
        var (providerIcon, brandColor) = ModelBrand(Field(SessionStatus, "provider"),
            (string?)SessionStatus["requested_profile_id"], (string?)SessionStatus["acp_agent_id"]);
        var modelControl = ChatAction(providerIcon, model, () => _ = ChooseConversationModel(), chevron: true, height: Design.Compact ? 44 : 26, chip: true);
        modelPickerAnchor = modelControl;
        if (brandColor != 0 && modelControl.Children.Length > 0 && modelControl.Children[0] is ImageNode mark) mark.Foreground(Fuju.Color.Hex(brandColor));
        var controls = Row(modelControl
            .MaxWidth(narrow ? 116 : 180).TestId("composer-model").AccessibleName(L("mobile.model") + " · " + model).ToolTip(model))
            .Gap(4).AlignItems(Align.Center).MinWidth(0);
        var options = Elements(SessionStatus["provider_option_descriptors"]).ToArray();
        if (Design.Compact)
        {
            var traits = options.Where(option => Field(option, "role") is not ("permission" or "context_window")).ToArray();
            if (CompactTraitsLabel(traits) is { Length: > 0 } label)
                controls.Add(ChatAction("", label, () => _ = ComposerPanel(L("composer.more_controls"), () => ProviderChoices(traits)),
                    chevron: true, height: 44, chip: true));
            if (Flag(SessionStatus, "conversation_read_only") || ViewOnly)
            {
                controls.Add(ContextMeter());
                if (options.FirstOrDefault(option => Field(option, "role") == "permission") is { } permission)
                    controls.Add(PermissionChip(permission));
            }
            return controls;
        }
        if (!narrow) controls.Add(Stack().Width(1).Height(16).Background(Design.Border));
        controls.Add(ContextMeter());
        foreach (var descriptor in options.Where(option => Field(option, "role") == "permission"))
        {
            if (narrow) break;
            if (Elements(descriptor["options"]).Any()) controls.Add(PermissionChip(descriptor));
            break;
        }
        var extras = new List<MenuEntry>();
        if (options.Length != 0) extras.Add(MenuFlyoutItem(L("composer.more_controls"),
            () => _ = ComposerPanel(L("composer.more_controls"), () => ProviderChoices(options))));
        if (SessionStatus?["injected_tools"] != null)
            extras.Add(MenuFlyoutItem(L("pull_requests.agent_sees"), () => _ = OpenAgentTools()));
        if (narrow)
            controls.Add(Design.IconButton("ellipsis", L("composer.more_controls"), () => {}, 15, 24).MenuFlyout(extras.ToArray()));
        else controls.ContextMenu(extras.ToArray());
        return controls;
    }

    private string? CompactTraitsLabel(JsonNode[] traits)
    {
        var selected = Elements(SessionStatus?["provider_option_requested_selections"])
            .Concat(Elements(SessionStatus?["provider_option_selections"]));
        var effort = traits.FirstOrDefault(option => Field(option, "role") == "effort");
        var labels = new List<string>();
        foreach (var descriptor in effort == null ? traits : [effort])
        {
            string key = Field(descriptor, "id"), label = locale.OptionName(Field(descriptor, "label"));
            var value = selected.FirstOrDefault(option => Field(option, "id") == key)?["value"];
            if (Field(descriptor, "kind") == "boolean" && value is JsonValue boolean && boolean.TryGetValue<bool>(out bool on))
                label = Field(descriptor, "role") == "speed" ? L(on ? "composer.trait_fast" : "composer.trait_normal") :
                    label + " " + L(on ? "composer.on" : "composer.off");
            else if (value != null)
            {
                var choice = Elements(descriptor["options"]).FirstOrDefault(option => JsonNode.DeepEquals(option["value"], value));
                label = Field(choice, "label") is { Length: > 0 } name ? locale.OptionName(name) : value.ToString();
            }
            if (label.Length > 0) labels.Add(label);
        }
        return labels.Count == 0 ? null : string.Join(" · ", labels);
    }

    private Node CompactComposerDrawer()
    {
        var drawer = Row().AlignItems(Align.Center).Gap(4).Padding(5, 0, 5, 1)
            .CornerRadius(new CornerRadii(0, 0, 12, 12)).Border(new Insets(1, 0, 1, 1), Design.Border)
            .Background(Design.Secondary).TestId("composer-settings-drawer");
        var permission = Elements(SessionStatus?["provider_option_descriptors"]).FirstOrDefault(option => Field(option, "role") == "permission");
        if (permission != null && Elements(permission["options"]).Any())
            drawer.Add(PermissionChip(permission).Height(44).MaxWidth(210));
        else if (Field(SessionStatus, "provider") == "pi")
            drawer.Add(Row(Design.Icon("lock", 14), Text(locale.FromEnglish("permission.notice", "No permission control")).FontSize(14))
                .AlignItems(Align.Center).Gap(6).Padding(8, 4).Foreground(Design.Muted));
        drawer.Add(Spacer().Grow());
        drawer.Add(ContextMeter().Padding(14));
        return Column(drawer).AlignItems(Align.Stretch).Padding(8, 0);
    }

    private Node ContextMeter()
    {
        var (_, _, percentage) = ContextUsage(SessionStatus);
        string label = L("composer.context_window_title");
        var meter = Canvas(context =>
        {
            var center = new Point(8, 8);
            context.StrokePath(context.NewPath().AddCircle(center, 7), context.Resolve(Design.Muted).WithAlpha(.35f), 2.5f);
            if (percentage is not > 0) return;
            int ticks = Math.Clamp((int)Math.Round(64d * percentage.Value / 100), 1, 64);
            Point At(int tick)
            {
                double angle = tick * Math.PI / 32 - Math.PI / 2;
                return new Point(center.X + 7 * (float)Math.Cos(angle), center.Y + 7 * (float)Math.Sin(angle));
            }
            for (int i = 0; i < ticks; i++) context.DrawLine(At(i), At(i + 1), context.Resolve(percentage > 90 ? Design.Danger : Design.Blue), 2);
        }).Width(16).Height(16);
        Node? anchor = null;
        anchor = Stack(meter).Padding(Design.Compact ? 4 : 7).CornerRadius(6).Hover(s => s.Background(Design.Hover))
            .Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(label).ToolTip(label)
            .Focusable().Clickable(() => OpenContextUsage(anchor!)).TestId("composer-context-meter");
        return anchor;
    }

    private async Task ComposerPanel(string title, Func<Node> build) => await Dialog.Show(this, new ContentDialog
    {
        Title = title, CloseButtonText = L("hosts.close"),
        Content = () => ScrollView(Dynamic(() => { _ = ConversationControlsRevision; return build(); })).MaxHeight(380)
    });

    private void SetProviderOption(string key, JsonNode? value) => Command("set_active_option",
        new() { ["session_id"] = SessionId, ["id"] = key, ["value"] = value?.DeepClone() });

    private bool AllowedProviderChoice(JsonNode choice)
    {
        string approval = Field(choice, "approval");
        return approval.Length == 0 || Field(Scope?["content"]?["policy"], "approval") switch
        {
            "reviewed_only" => approval == "reviewed", "no_unrestricted" => approval != "unrestricted", _ => true
        };
    }

    private void UpdateMessageText(string id, MessageDraft draft, string text)
    {
        draft.Edit(text);
        _ = PublishDraft(HostId, id, draft, draft.TextVersion);
    }

    private void ResumePendingDraft(string id, MessageDraft draft)
    {
        if (!draft.AwaitingStatus) return;
        draft.AwaitingStatus = false;
        _ = PublishDraft(HostId, id, draft, draft.TextVersion);
    }

    private async Task PublishDraft(string host, string id, MessageDraft draft, int version)
    {
        var owner = paneOwner ?? this;
        var cancelled = owner.Unmounted;
        try { await Task.Delay(200, cancelled).ConfigureAwait(false); }
        catch (OperationCanceledException) when (cancelled.IsCancellationRequested) { return; }
        window.Post(() =>
        {
            if (cancelled.IsCancellationRequested || draft.TextVersion != version || owner.HostId != host ||
                !owner.messageDrafts.TryGetValue((host, id), out var current) || !ReferenceEquals(current, draft)) return;
            if (draft.Editor is { IsMounted: true, IsComposing: true } || draft.FinishSpeech != null)
            {
                _ = PublishDraft(host, id, draft, version);
                return;
            }
            var shared = owner.ThreadMeta(id)?["draft_text"] != null || SessionId == id && Flag(SessionStatus, "draft");
            draft.AwaitingStatus = !shared && (SessionId != id || SessionStatus == null);
            if (shared && !owner.ViewOnly)
                owner.Command("set_draft_text", new() { ["session_id"] = id, ["text"] = draft.Text.Value });
        });
    }

    private bool CanSend(MessageDraft draft)
    {
        _ = Revision;
        _ = draft.Changes.Value;
        if (SessionId.Length == 0 || !ComposerEditable || draft.Busy.Value) return false;
        if (BlockingQuestion is { } request)
            return draft.HasText && !RequestPage(SessionId, Field(request, "request_id")).Sending.Value;
        return draft.CanSubmit(SessionStatus);
    }

    private async Task SubmitMessage(string host, string id, MessageDraft draft, bool steer)
    {
        if (HostId != host || SessionId != id || !CanSend(draft)) return;
        if (draft.FinishSpeech is { } finish) { finish(steer); return; }
        if (BlockingQuestion is { } request) { AnswerFromComposer(request, draft); return; }
        string original = draft.Text.Value;
        if (await TryLocalComposerCommand(id, draft, original.Trim())) return;
        if (id != SessionId || host != HostId || !CanSend(draft) || draft.Text.Value != original) return;
        var files = draft.Files.ToArray();
        var args = MessageDraft.Payload(id, original.Trim(), files);
        var planRequest = Elements(SessionStatus?["pending_approvals"]).FirstOrDefault(x => Field(x["kind"], "kind") == "plan");
        string command;
        QuestionPage? plan = null;
        if (planRequest is not null && !string.IsNullOrWhiteSpace(original))
        {
            string requestId = Field(planRequest, "id");
            plan = RequestPage(id, requestId);
            if (plan.Sending.Value) return;
            files = files.Where(f => !IsImagePath(f.Path)).ToArray();
            command = "respond_approval";
            args = new() { ["session_id"] = id, ["request_id"] = requestId,
                ["decision"] = new JsonObject { ["feedback"] = MessageDraft.Join(original.Trim(),
                    string.Join("\n", files.Select(f => f.Path))) } };
        }
        else if (SessionStatus?["relay_confirmation"] is JsonArray { Count: 2 } relay)
        {
            int version = draft.TextVersion;
            if (await Fuju.Fluent.Dialog.Show(L("composer.relay_title"),
                L("composer.relay_description").Replace("%{from}", relay[0]?.ToString()).Replace("%{to}", relay[1]?.ToString()),
                L("composer.relay_confirm"), close: L("composer.relay_cancel")) != Fuju.Fluent.ContentDialogResult.Primary ||
                SessionId != id || host != HostId || !CanSend(draft) || draft.TextVersion != version ||
                !files.SequenceEqual(draft.Files) || !JsonNode.DeepEquals(relay, SessionStatus?["relay_confirmation"])) return;
            command = "confirm_relay_and_send";
        }
        else if (steer && SessionStatus?["running_turn"] is not null && Flag(SessionStatus, "supports_steering"))
            command = "steer";
        else
            command = "send_turn";

        await DeliverMessage(id, draft, command, args, files, plan);
    }

    private async Task DeliverMessage(string id, MessageDraft draft, string command, JsonObject args,
        MessageFile[] files, QuestionPage? plan = null)
    {
        draft.Busy.Value = true;
        if (plan != null) plan.Sending.Value = true;
        int version = draft.TextVersion;
        var reply = await SendCommand(command, args).ConfigureAwait(false);
        window.Post(() =>
        {
            draft.Busy.Value = false;
            if (reply == null)
            {
                if (plan != null) plan.Sending.Value = false;
                return;
            }
            bool localCommand = command is "schedule_turn" or "compact_context" or "set_goal" or "clear_goal";
            bool clearHostedDraft = localCommand && draft.TextVersion == version;
            draft.Complete(version, files);
            if (clearHostedDraft) UpdateMessageText(id, draft, "");
            if (id == SessionId && !Unmounted.IsCancellationRequested && !localCommand &&
                (bool?)Settings?["scroll_to_latest_on_send"] != false && messageList is { IsMounted: true, Count: > 0 } list)
                list.ScrollToIndex(list.Count - 1, ScrollAlignment.End);
        });
    }

    private Node ActionsAboveComposer()
    {
        var rows = Column().Gap(4).AlignItems(Align.Stretch);
        if (messageDrafts.TryGetValue((HostId, SessionId), out var draft) && draft.Stops.Find() is { } stop)
            rows.Add(Show(() => stop.Due.Value, () => ForceTermination(stop)));
        if (SessionStatus?["goal"] is { } goal) rows.Add(ComposerGoal(goal));
        string id = SessionId;
        if (SessionStatus?["turn_retry"] is { } retry)
            rows.Add(Button(L("chat.capacity_retry.retry"), () => Command("retry_turn",
                new() { ["session_id"] = id, ["turn_id"] = Field(retry, "turn_id") })).Enabled(!ViewOnly));
        var queue = Elements(SessionStatus?["queued_messages"]).ToArray();
        if (queue.Length > 0) rows.Add(QueueStrip(queue));
        foreach (var context in Elements(SessionStatus?["terminal_contexts"]))
        {
            var key = context["id"]?.DeepClone();
            rows.Add(Wrap(Text(Field(context, "terminal_label") + " · " + Field(context, "text")).Wrap(),
                Button(L("composer.remove_context"), () => Command("remove_terminal_context",
                    new() { ["session_id"] = id, ["context_id"] = key?.DeepClone() })).Enabled(!ViewOnly)).Gap(6));
        }
        foreach (var (review, index) in Elements(SessionStatus?["review_comment_drafts"]).Select((value, i) => (value, i)))
        {
            var file = Field(review, "file");
            var line = Field(review, "line_start");
            var end = Field(review, "line_end");
            string range = line == end ? line : line + "–" + end;
            rows.Add(Row(Design.Icon("file-text", 14),
                Text(file + ":" + range + " · " + Field(review, "text")).Wrap().Grow().ToolTip(Field(review, "code_excerpt")),
                Design.IconButton("close", L("composer.remove_context"), () =>
                {
                    var current = Elements(SessionStatus?["review_comment_drafts"]).ElementAtOrDefault(index);
                    if (SessionId == id && !ViewOnly && JsonNode.DeepEquals(current, review))
                        Command("remove_review_comment", new() { ["session_id"] = id, ["index"] = index });
                }, 12, Design.Compact ? 44 : 24).Enabled(!ViewOnly)).Gap(6).AlignItems(Align.Center)
                .TestId("composer-review-" + index));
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
            string id = Field(descriptor, "id"), label = locale.OptionName(Field(descriptor, "label"));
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
                    if (!AllowedProviderChoice(choice)) continue;
                    var value = choice["value"];
                    choices.Add(Button((JsonNode.DeepEquals(value, current) ? "✓ " : "") + locale.OptionName(Field(choice, "label")), () => SetOption(value))
                        .Enabled(choice["unavailable"] is null));
                }
                options.Add(Column(Text(label).FontWeight(600), choices));
            }
        }
        return options.Enabled(!ViewOnly && !Flag(SessionStatus, "conversation_read_only"));
    }
}
