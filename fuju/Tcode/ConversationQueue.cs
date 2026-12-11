using System.Text.Json.Nodes;
using Fuju;
using Fuju.Input;
using Fuju.Platform;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed record QueuedDrag(string Host, string Session, long Message);
    private static readonly DataFormat QueueItemFormat = DataFormat.Custom("application/x-tcode-queued-message");

    private Node QueueStrip(JsonNode[] queue)
    {
        string session = SessionId, host = HostId;
        var lines = Column().Gap(2).AlignItems(Align.Stretch);
        if (Flag(SessionStatus, "queue_held")) lines.Add(Text(L("rewind.queue_held")).FontSize(12).Color(Design.Muted));
        for (int index = 0; index < queue.Length; index++)
        {
            JsonNode item = queue[index];
            long key = (long?)item["id"] ?? 0;
            string text = Field(item, "text");
            bool enabled = Flag(item, "editable") && !ViewOnly;
            bool scheduled = item["fire_at_unix_secs"] != null;
            bool canSteer = enabled && (scheduled || Flag(SessionStatus, "supports_steering") && SessionStatus?["running_turn"] != null);
            JsonObject Args() => new() { ["session_id"] = session, ["id"] = key };
            void Steer() => Command("steer_queued", Args());
            async void Edit()
            {
                if (await SendCommand("drop_queued", Args()).ConfigureAwait(false) == null) return;
                window.Post(() =>
                {
                    if (SessionId != session || HostId != host) return;
                    var draft = CurrentMessageDraft();
                    UpdateMessageText(session, draft, text);
                    draft.Editor?.Select(0, text.Length);
                    draft.Editor?.Focus();
                });
            }
            var line = Row().Gap(6).AlignItems(Align.Center).MinHeight(Design.Compact ? 44 : 28);
            if (Design.Compact && queue.Length > 1) line.Add(Design.Icon("grip-vertical", 14).Foreground(Design.Muted));
            line.Add(Text(text).FontSize(14).MaxLines(1).Grow().ToolTip(text));
            if (scheduled && item["fire_at_unix_secs"] is JsonValue due && due.TryGetValue<long>(out long at) && at < 253402300800L && at >= 0)
                line.Add(new QueueCountdown(at));
            if (Flag(item, "space_held")) line.Add(Text(L("space_policy.queued_held")).FontSize(12).Color(Design.Muted));
            string steer = L(scheduled ? "composer.send_now" : "composer.steer_queued");
            line.Add(Design.IconButton("arrow-up", steer, Steer, 14, 24).Enabled(canSteer));
            line.Add(Design.IconButton("undo", L("composer.edit_queued"), Edit, 14, 24).Enabled(enabled));
            var actions = new List<MenuEntry> { MenuFlyoutItem(L("chat.copy_text"), () => { if (window.Clipboard != null) _ = window.Clipboard.SetTextAsync(text); }),
                MenuFlyoutItem(steer, Steer, isEnabled: () => canSteer),
                MenuFlyoutItem(L("composer.edit_queued"), Edit, isEnabled: () => enabled),
                MenuFlyoutItem(L("composer.drop_queued"), () => Command("drop_queued", Args()), isEnabled: () => enabled) };
            if (index > 0)
            {
                long? previous = (long?)queue[index - 1]["id"];
                actions.Add(MenuFlyoutItem(L("composer.reorder_queued"), () =>
                    Command("move_queued", new() { ["session_id"] = session, ["id"] = key, ["before"] = previous }), isEnabled: () => enabled));
            }
            if (enabled && queue.Length > 1)
            {
                int next = index + 1;
                line.DragSource(() => new DragContent { AllowedEffects = DragEffects.Move }.Add(QueueItemFormat, () => new QueuedDrag(host, session, key)))
                    .DropTarget(DragEffects.Move, QueueItemFormat).DragOver(s => s.Background(Design.Hover))
                    .OnDrop(e =>
                    {
                        if (e.Data.GetLocal(QueueItemFormat) is not QueuedDrag from || from.Host != HostId || from.Session != SessionId || from.Message == key) return;
                        long? before = e.LocalPosition.Y < line.Bounds.Height / 2 ? key : next < queue.Length ? (long?)queue[next]["id"] : null;
                        Command("move_queued", new() { ["session_id"] = session, ["id"] = from.Message, ["before"] = before });
                    });
            }
            lines.Add(line.ContextMenu(actions.ToArray()));
        }
        return lines.Padding(8, 3, 8, 3);
    }

    private sealed class QueueCountdown(long due) : Component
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
                return left >= 3600 ? $"{left / 3600}:{left % 3600 / 60:00}:{left % 60:00}" : $"{left / 60}:{left % 60:00}";
            }).Font(CodeFont).FontSize(12).Color(Design.Muted);
        }
    }

    private Node CheckoutFooter()
    {
        string session = SessionId, branch = Field(SessionStatus, "git_branch");
        var workspace = SessionStatus?["draft_workspace"];
        var tree = SessionStatus?["worktree"];
        bool creatingTree = Field(workspace, "kind") == "new_worktree";
        string selected = creatingTree ? Field(workspace, "base") : branch;
        bool draft = Flag(SessionStatus, "draft");
        bool enabled = !ViewOnly && !Flag(SessionStatus, "checkout_blocked");
        string title = L(tree != null || creatingTree ? "composer.new_worktree" : "composer.local_checkout");
        void SetMode(bool worktree, string name) => Command("set_draft_workspace", new() { ["session_id"] = session,
            ["mode"] = worktree ? new JsonObject { ["kind"] = "new_worktree", ["base"] = name } : new JsonObject { ["kind"] = "local_checkout" } });
        Node Chip(string icon, string label, bool chevron)
        {
            var line = Row(Design.Icon(icon, 12), Text(label).FontSize(12).MaxLines(1))
                .Gap(6).AlignItems(Align.Center).Foreground(Design.Muted);
            if (chevron) line.Add(Design.Icon("chevron-down", 12));
            return line;
        }
        var location = Chip("folder-closed", title, draft && enabled);
        if (draft && enabled) location.Padding(10, 0).Height(32).Border(1, Design.Border).CornerRadius(10)
            .Hover(style => style.Background(Design.Hover)).Clickable(() => {}).AccessibleName(title)
            .Role(Fuju.Accessibility.SemanticRole.Button).MenuFlyout(MenuFlyoutItem(L("composer.local_checkout"), () => SetMode(false, selected)),
                MenuFlyoutItem(L("composer.new_worktree"), () => SetMode(true, selected)));
        async void ChooseBranch()
        {
            Command("load_branches", new() { ["session_id"] = session });
            await ComposerPanel(L("composer.branch_named").Replace("%{branch}", selected), () =>
            {
                var rows = Column().Gap(2).AlignItems(Align.Stretch);
                foreach (string value in Elements(SessionStatus?["branches"]).Select(b => b.ToString()).DefaultIfEmpty(selected))
                    rows.Add(ChatAction(value == selected ? "check" : "git-branch", value, () =>
                    {
                        if (creatingTree) SetMode(true, value);
                        else Command("checkout_branch", new() { ["session_id"] = session, ["branch"] = value });
                    }));
                return rows;
            });
        }
        var picker = Chip("git-branch", selected, enabled).Height(32).Padding(10, 0)
            .Border(1, Design.Border).CornerRadius(10).Hover(style => style.Background(Design.Hover))
            .Clickable(ChooseBranch).Role(Fuju.Accessibility.SemanticRole.Button).AccessibleName(selected).Enabled(enabled);
        return Row(location, Spacer().Grow(), picker).Gap(8).AlignItems(Align.Center).Padding(8, 2, 8, 0);
    }
}
