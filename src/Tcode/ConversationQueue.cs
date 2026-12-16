using System.Text.Json.Nodes;
using Fuju;
using Fuju.Input;
using Fuju.Platform;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed record QueuedDrag(string Host, string Session, ulong Message);
    private static readonly DataFormat QueueItemFormat = DataFormat.Custom("application/x-tcode-queued-message");

    private void RefillQueuedMessage()
    {
        if (SessionStatus?["queued_messages"] is not JsonArray queue ||
            !messageDrafts.TryGetValue((HostId, SessionId), out var draft) || draft.QueueEdit is not { } pending) return;
        string? restored = pending.Observe(Elements(queue));
        if (!pending.Finished) return;
        draft.QueueEdit = null;
        draft.QueueBusy.Value = false;
        if (restored == null) return;
        string text = draft.Append(restored);
        EditComposerRange(SessionId, draft, text, text.Length - restored.Length, text.Length, focus: true);
    }

    private async Task ChangeQueue(string host, string session, ulong key, string command, bool edit = false, ulong? before = null)
    {
        if (HostId != host || SessionId != session || ViewOnly || Flag(SessionStatus, "conversation_read_only")) return;
        var draft = CurrentMessageDraft();
        if (draft.QueueBusy.Value || key == before) return;
        var item = Elements(SessionStatus?["queued_messages"])
            .FirstOrDefault(row => ulong.TryParse(row["id"]?.ToString(), out var current) && current == key);
        if (!Flag(item, "editable")) return;
        if (command == "steer_queued" && (Flag(item, "space_held") || item?["fire_at_unix_secs"] == null &&
            (!Flag(SessionStatus, "supports_steering") || SessionStatus?["running_turn"] == null))) return;
        var args = new JsonObject { ["session_id"] = session, ["id"] = key };
        if (command == "move_queued") args["before"] = before;
        var pending = edit ? new PendingQueueEdit(key, Field(item, "text")) : null;
        draft.QueueBusy.Value = true;
        draft.QueueEdit = pending;
        var reply = await SendCommand(command, args).ConfigureAwait(false);
        window.Post(() =>
        {
            if (pending != null && !ReferenceEquals(pending, draft.QueueEdit)) return;
            if (reply == null || pending == null)
            {
                draft.QueueEdit = null;
                draft.QueueBusy.Value = false;
                return;
            }
            pending.Accepted = true;
            if (HostId == host && SessionId == session) RefillQueuedMessage();
        });
    }

    private Node QueueStrip(JsonNode[] queue)
    {
        string session = SessionId, host = HostId;
        var draft = CurrentMessageDraft();
        var lines = Column().Gap(2).AlignItems(Align.Stretch);
        if (Flag(SessionStatus, "queue_held")) lines.Add(Text(L("rewind.queue_held")).FontSize(12).Color(Design.Muted));
        for (int index = 0; index < queue.Length; index++)
        {
            JsonNode item = queue[index];
            if (!ulong.TryParse(item["id"]?.ToString(), out ulong key)) continue;
            string text = Field(item, "text");
            bool enabled = Flag(item, "editable") && ComposerEditable;
            bool scheduled = item["fire_at_unix_secs"] != null;
            bool canSteer = enabled && !Flag(item, "space_held") && (scheduled || Flag(SessionStatus, "supports_steering") && SessionStatus?["running_turn"] != null);
            void Steer() => _ = ChangeQueue(host, session, key, "steer_queued");
            void Edit() => _ = ChangeQueue(host, session, key, "drop_queued", edit: true);
            void Drop() => _ = ChangeQueue(host, session, key, "drop_queued");
            var line = Row().Gap(6).AlignItems(Align.Center).MinHeight(Design.Compact ? 44 : 28);
            if (Design.Compact && queue.Length > 1) line.Add(Design.Icon("grip-vertical", 14).Foreground(Design.Muted));
            line.Add(Text(text).FontSize(14).MaxLines(1).Grow().ToolTip(text));
            if (scheduled && item["fire_at_unix_secs"] is JsonValue due && due.TryGetValue<long>(out long at) && at < 253402300800L && at >= 0)
                line.Add(new QueueCountdown(HereSeconds(at)));
            if (Flag(item, "space_held")) line.Add(Text(L("space_policy.queued_held")).FontSize(12).Color(Design.Muted));
            string steer = L(scheduled ? "composer.send_now" : "composer.steer_queued");
            line.Add(Design.IconButton("arrow-up", steer, Steer, 14, 24).Enabled(() => canSteer && !draft.QueueBusy.Value));
            line.Add(Design.IconButton("undo", L("composer.edit_queued"), Edit, 14, 24).Enabled(() => enabled && !draft.QueueBusy.Value));
            var actions = new List<MenuEntry> { MenuFlyoutItem(L("chat.copy_text"), () => { if (window.Clipboard != null) _ = window.Clipboard.SetTextAsync(text); }),
                MenuFlyoutItem(steer, Steer, isEnabled: () => canSteer && !draft.QueueBusy.Value),
                MenuFlyoutItem(L("composer.edit_queued"), Edit, isEnabled: () => enabled && !draft.QueueBusy.Value),
                MenuFlyoutItem(L("composer.drop_queued"), Drop, isEnabled: () => enabled && !draft.QueueBusy.Value) };
            if (index > 0)
            {
                ulong? previous = (ulong?)queue[index - 1]["id"];
                actions.Add(MenuFlyoutItem(L("composer.reorder_queued"), () =>
                    _ = ChangeQueue(host, session, key, "move_queued", before: previous), isEnabled: () => enabled && !draft.QueueBusy.Value));
            }
            if (enabled && queue.Length > 1)
            {
                int next = index + 1;
                line.DragSource(() =>
                    {
                        GestureFeedback.Threshold(line);
                        return new DragContent { AllowedEffects = DragEffects.Move }.Add(QueueItemFormat, () => new QueuedDrag(host, session, key));
                    })
                    .DropTarget(DragEffects.Move, QueueItemFormat).DragOver(s => s.Background(Design.Hover))
                    .OnDragEnter(e =>
                    {
                        if (e.Data.GetLocal(QueueItemFormat) is QueuedDrag from && from.Host == HostId &&
                            from.Session == SessionId && from.Message != key) GestureFeedback.Selection(line);
                    })
                    .OnDrop(e =>
                    {
                        if (e.Data.GetLocal(QueueItemFormat) is not QueuedDrag from || from.Host != HostId || from.Session != SessionId || from.Message == key) return;
                        ulong? before = e.LocalPosition.Y < line.Bounds.Height / 2 ? key : next < queue.Length ? (ulong?)queue[next]["id"] : null;
                        _ = ChangeQueue(host, session, from.Message, "move_queued", before: before);
                    });
            }
            lines.Add(line.ContextMenu(actions.ToArray()).TestId("queued-message-" + key));
        }
        return lines.Padding(8, 3, 8, 3);
    }

    private long HereSeconds(long hostSeconds) => (hostSeconds * 1_000 - Common.HostClockOffsetMs) / 1_000;

    private sealed class QueueCountdown(long due, string? label = null) : Component
    {
        private readonly Signal<long> clock = new(DateTimeOffset.UtcNow.ToUnixTimeSeconds());

        protected override Node Build()
        {
            var window = AppWindow.Current;
            var timer = new PeriodicTimer(TimeSpan.FromSeconds(1));
            Unmounted.Register(timer.Dispose);
            _ = Tick();
            async Task Tick()
            {
                while (await timer.WaitForNextTickAsync().ConfigureAwait(false))
                    window.Post(() => { if (!Unmounted.IsCancellationRequested) clock.Value = DateTimeOffset.UtcNow.ToUnixTimeSeconds(); });
            }
            return Text(() =>
            {
                var left = Math.Max(0, due - clock.Value);
                string countdown = left >= 3600 ? $"{left / 3600}:{left % 3600 / 60:00}:{left % 60:00}" : $"{left / 60}:{left % 60:00}";
                return label?.Replace("%{seconds}", left.ToString()).Replace("%{countdown}", countdown) ?? countdown;
            }).Font(CodeFont).FontSize(12).Color(Design.Muted);
        }
    }

    private Node CheckoutFooter(bool panelsHead = false)
    {
        string branch = Field(SessionStatus, "git_branch");
        var workspace = SessionStatus?["draft_workspace"];
        var tree = SessionStatus?["worktree"];
        bool creatingTree = Field(workspace, "kind") == "new_worktree";
        string selected = creatingTree ? Field(workspace, "base") : branch;
        bool draft = Flag(SessionStatus, "draft");
        bool enabled = ComposerEditable && !Flag(SessionStatus, "checkout_blocked");
        string title = L(tree != null || creatingTree ? "composer.new_worktree" : "composer.local_checkout");
        Node Chip(string icon, string label, bool chevron)
        {
            var line = Row(Design.Icon(icon, 12), Text(label).FontSize(12).MaxLines(1))
                .Gap(6).AlignItems(Align.Center).Foreground(Design.Muted);
            if (chevron) line.Add(Design.Icon("chevron-down", 12));
            return line;
        }
        bool Open(bool branches) => activeCheckoutMenu.Value == (SessionId, branches);
        var location = Chip("folder-closed", title, draft && enabled);
        if (draft && enabled) location.Padding(10, 0).Height(32).Border(1, () => window.Theme.Get(Open(false) ? Design.Blue : Design.Border))
            .Background(() => Open(false) ? window.Theme.Get(Design.Secondary) : Color.Transparent).CornerRadius(10)
            .Hover(style => style.Background(Design.Hover)).Clickable(() => OpenCheckoutMenu(location, false, panelsHead))
            .AccessibleName(title).Role(Fuju.Accessibility.SemanticRole.Button).TestId("checkout-location");
        var picker = Chip("git-branch", selected, enabled);
        if (!ViewOnly)
        {
            string label = L(creatingTree ? "composer.worktree_base_named" : "composer.branch_named").Replace("%{branch}", selected);
            picker.Height(32).Padding(11, 0).Border(1, () => window.Theme.Get(Open(true) ? Design.Blue : Design.Border))
                .Background(() => Open(true) ? window.Theme.Get(Design.Secondary) : Color.Transparent).CornerRadius(10)
                .Hover(style => style.Background(Design.Hover)).Clickable(() => OpenCheckoutMenu(picker, true, panelsHead))
                .Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(label).Enabled(enabled).TestId("checkout-branch");
            if (!enabled) picker.ToolTip(L("composer.wait_turn"));
        }
        return Row(location, Spacer().Grow(), picker).Gap(8).AlignItems(Align.Center).Padding(8, 2, 8, 0);
    }
}
