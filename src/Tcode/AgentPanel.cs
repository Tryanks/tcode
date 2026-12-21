using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    internal Action<string, string, long?>? ActivateRemoteThread { get; set; }

    private bool CanOpenAgent(AgentMember member) => member.ThreadId.Length > 0 &&
        (member.Remote == null || !OperatingSystem.IsBrowser() && (paneOwner ?? this).ActivateRemoteThread != null &&
            Entries(Hosting?["group"]?["machines"]).Any(m => Field(m, "id") == member.Machine));

    private void OpenAgent(AgentMember member, bool showPanel = false)
    {
        if (CanOpenAgent(member))
            RunInConversation(() => OpenThreadAnchor(new(member.ThreadId, member.Remote == null ? null : member.Machine, null), beside: true));
        else if (showPanel && !IsToolOpen("agents")) OpenTool("agents");
    }

    private bool AgentActionAllowed(AgentMember member, string action) => !ViewOnly && member.Allows(action) &&
        (member.Remote == null || Field(Scope, "type") == "full");

    private async Task ControlAgent(string lead, AgentMember member, string action)
    {
        var owner = paneOwner ?? this;
        int access = owner.threadAccessRevision;
        bool Current() => !Unmounted.IsCancellationRequested && owner.threadAccessRevision == access &&
            SessionId == lead && AgentRoster().Any(row => row.Key == member.Key && row.Machine == member.Machine &&
                row.ThreadId == member.ThreadId && AgentActionAllowed(row, action));
        if (!Current()) return;
        if (action == "cancel" && (!await Form(L("agents.cancel_title"), Text(L("agents.cancel_description")).Wrap(),
            "agents.cancel", confirmation: true) || !Current())) return;
        if (member.Remote == null)
            await SendCommand(action switch { "settle" => "settle_session", "cancel" => "cancel_agent", _ => "interrupt" },
                SessionFields(member.ThreadId));
        else
            await SendCommand("control_remote_child", new()
            {
                ["session_id"] = lead, ["machine"] = member.Machine, ["thread_id"] = member.ThreadId, ["op"] = action
            });
        if (owner.threadAccessRevision == access && SessionId == lead) await LoadFamilyRows();
    }

    private async Task SettleFamily(string lead)
    {
        if (lead != SessionId || !AgentRoster().Any(member => AgentActionAllowed(member, "settle"))) return;
        await SendCommand("settle_children", SessionFields(lead));
        if (SessionId == lead) await LoadFamilyRows();
    }

    private Node AgentRow(AgentMember member, string? preview)
    {
        string lead = SessionId;
        string title = AgentTitle(member);
        var tone = member.Execution switch
        {
            "working" or "background" => Design.Blue,
            "waiting" => Design.WarningFill, "finished" => Design.SuccessFill,
            "failed" => Design.DangerFill, _ => Design.Muted,
        };
        bool compact = Design.Compact;
        var row = Column().AlignItems(Align.Stretch).Justify(Justify.Center).Gap(3)
            .Padding(compact ? 16 : 12, 8).MinHeight(compact ? 56 : 52).CornerRadius(compact ? 0 : 10)
            .AccessibleName(title).TestId("agent-row-" + member.Key);
        if (CanOpenAgent(member))
            row.Hover(style => style.Background(Design.Hover)).Focusable().Clickable(() => OpenAgent(member));
        var heading = Row(Stack().Width(8).Height(8).CornerRadius(4).Background(tone),
            Text(title).FontSize(compact ? 16 : 14).LineHeight(compact ? 24 : 20).MaxLines(1).MinWidth(0).Grow())
            .AlignItems(Align.Center).Gap(8);
        var menu = new List<MenuEntry>();
        var tools = Row().AlignItems(Align.Center).Gap(2);
        var focused = new Signal<bool>(false);
        void Action(string operation, string icon, string key)
        {
            if (!AgentActionAllowed(member, operation)) return;
            string label = L(key);
            void Run() => RunInConversation(() => ControlAgent(lead, member, operation));
            menu.Add(MenuFlyoutItem(label, Run));
            if (!compact) tools.Add(Design.IconButton(icon, label, Run, 12, 22)
                .TestId("agent-" + operation + "-" + member.Key).OnFocusChanged(value => focused.Value = value));
        }
        Action("interrupt", "square", "agents.stop");
        Action("settle", "circle-check", "agents.settle");
        Action("cancel", "circle-x", "agents.cancel");
        if (menu.Count > 0)
        {
            if (compact)
                heading.Add(Design.IconButton("ellipsis", L("mobile.more_actions"), () => { }, 16, 44)
                    .MenuFlyout(menu.ToArray()).TestId("agent-actions-" + member.Key));
            else heading.Add(tools.InteractionStateFrom(row).Opacity(() => focused.Value ? 1 : 0)
                .Hover(style => style.Opacity(1)).FocusVisible(style => style.Opacity(1)));
        }
        if (member.Native != null && member.Running && Elements(SessionStatus?["background_tasks"])
            .FirstOrDefault(status => Stoppable(status) && Field(status["task"], "item_id") == member.Key) is { } task)
            heading.Add(BackgroundAction(task, true));
        row.Add(heading);

        var labels = Wrap().AlignItems(Align.Center).Gap(5);
        void Badge(string key, Fuju.Theming.ColorToken color, bool strong = false)
        {
            var badge = Row(Text(L(key)).FontSize(12).LineHeight(16).FontWeight(500).Color(color))
                .AlignItems(Align.Center).Padding(6, 1).CornerRadius(6);
            if (strong) badge.Background(window.Theme.Get(color).WithAlpha(.12f));
            labels.Add(badge);
        }
        if (member.Approval || member.Question) Badge(member.StateLabel, Design.WarningFill, true);
        if (member.Awaiting) Badge("agents.delivery_awaiting", Design.WarningFill, true);
        if (member.Delivery == "not_delivered") Badge("agents.delivery_not_delivered", Design.Muted);
        if (member.Report == "reported") Badge("agents.report_reported", Design.Muted);
        if (member.Report == "unreported") Badge("agents.report_unreported", Design.WarningFill, true);
        if (member.Report == "failed") Badge("agents.report_failed", Design.DangerFill, true);
        if (member.Archived) Badge("agents.archived", Design.Muted);
        if (!labels.Children.IsEmpty) row.Add(labels);

        var account = member.Native == null ? member.Thread : SessionMeta;
        string kind = Field(account, "provider");
        var details = Row().AlignItems(Align.Center).Gap(4).MinWidth(0);
        if (kind.Length > 0)
        {
            var mark = Design.Icon(HarnessMark(kind), 12);
            string profile = (string?)account?["profile_id"] ?? BuiltinProfile(kind);
            uint color = AccountColor(kind, profile, Settings?["profiles"]?[profile], profile == BuiltinProfile(kind));
            if (color != 0) mark.Foreground(Color.Hex(color));
            details.Add(mark);
        }
        string branch = Field(member.Thread?["worktree"], "branch");
        string leadBranch = (string?)SessionStatus?["git_branch"] ?? Field(SessionMeta?["worktree"], "branch");
        string origin = member.Remote != null ? GroupMachineTitle(member.Machine) :
            member.Native != null ? Field(member.Native, "agent_type") : ProviderTitle(kind);
        string text = string.Join(" · ", new[] { origin, member.Model, Field(member.Native, "effort"),
            branch == leadBranch ? "" : branch }.Where(value => !string.IsNullOrWhiteSpace(value)));
        if (text.Length > 0) details.Add(Text(text).FontSize(compact ? 14 : 12).LineHeight(compact ? 20 : 16)
            .MaxLines(1).Color(Design.Muted).Grow().MinWidth(0));
        if (member.Execution.Length > 0)
            details.Add(Text(L(Field(member.Remote, "state") == "machine_left" ?
                "machines.dispatch.machine_left" : "agents.state_" + member.Execution)).FontSize(compact ? 14 : 12).Color(tone));
        row.Add(details);
        if (Field(member.Remote, "pending") is "settle" or "interrupt" or "cancel")
            row.Add(Text(L("machines.dispatch.pending_" + Field(member.Remote, "pending")).Replace("%{machine}", origin))
                .Wrap().Color(Design.Muted).FontSize(12));
        string detail = AgentDetail(member);
        if (detail.Length == 0 && !member.Running && preview != null) detail = preview;
        if (detail.Length > 0) row.Add(Text(detail).MaxLines(2).Wrap().FontSize(compact ? 14 : 12)
            .Color(member.Execution == "failed" ? Design.DangerFill : Design.Muted).TestId("agent-detail-" + member.Key));
        if (member.Thread != null) menu.AddRange(ThreadManagementActions(member.ThreadId));
        return menu.Count == 0 ? row : row.ContextMenu(menu.ToArray());
    }

    private Node OriginalAgentsPanel()
    {
        Effect.Start(() =>
        {
            var id = SessionId;
            Reactive.Untracked(() =>
            {
                ResetThreadBrowser();
                familyId = id;
                if (id.Length > 0) RunInConversation(LoadFamilyRows);
                return true;
            });
        });
        return Dynamic(RenderFamilyPanel);
    }

    private Node RenderFamilyPanel()
    {
        var roster = AgentRoster();
        if (roster.Count == 0) return ToolEmpty("users", "agents.empty_title");
        string lead = SessionId;
        var previews = new Dictionary<string, string>();
        foreach (var entry in Transcript())
            if (entry.Origin != "human" && entry.Kind is "user_message" or "steer_requested" or "steer_accepted" &&
                ChildNotice.Parse(entry.Text) is { } notes)
                foreach (var note in notes)
                    if (note.Actor.Machine == null && note.Request == null && note.Body.Length > 0)
                        previews[note.Actor.Thread] = AgentText(note.Body);

        bool compact = Design.Compact;
        int inset = compact ? 16 : 12;
        var content = Column().AlignItems(Align.Stretch).Gap(compact ? 2 : 0)
            .Padding(compact ? 0 : 8, 0, compact ? 0 : 8, compact ? 14 : 12);
        var active = roster.Where(row => !row.Settled).ToArray();
        int settled = roster.Count - active.Length;
        string label = L("agents.settle_all");
        content.Add(Column(SubtleButton(label, () => RunInConversation(() => SettleFamily(lead)))
            .Enabled(active.Any(member => AgentActionAllowed(member, "settle"))).Height(compact ? 44 : 28)
            .TestId("agents-settle-all")).AlignItems(Align.Stretch).Padding(inset, 8));
        var summaries = new List<string>();
        void Summary(string key, int count)
        {
            if (count > 0) summaries.Add(L("agents.summary_" + key + (count == 1 ? "_one" : ""))
                .Replace("%{count}", count.ToString()));
        }
        Summary("approval", active.Count(row => row.Approval));
        Summary("answer", active.Count(row => row.Question));
        Summary("running", active.Count(row => row.Running));
        Summary("unsettled", active.Count(row => row.Awaiting));
        if (summaries.Count > 0) content.Add(Text(string.Join(" · ", summaries)).FontSize(compact ? 14 : 12)
            .LineHeight(compact ? 20 : 16).Color(Design.Muted).Padding(inset, 8).Wrap());
        foreach (var member in active.Where(row => row.Native == null))
            content.Add(AgentRow(member, previews.GetValueOrDefault(member.ThreadId)));
        var native = active.Where(row => row.Native != null).ToArray();
        if (native.Length > 0)
        {
            string provider = ProviderTitle(Field(SessionMeta, "provider"));
            content.Add(Text(L("agents.provider_subagents").Replace("%{provider}", provider))
                .Color(Design.Muted).FontSize(12).Padding(inset, 8));
            foreach (var member in native) content.Add(AgentRow(member, null));
            if (native.Any(row => row.Thread == null))
                content.Add(Text(L("agents.readonly")).Color(Design.Muted).FontSize(12).Padding(inset, 4));
        }
        if (settled > 0)
        {
            string reveal = L("agents.settled_count").Replace("%{count}", settled.ToString());
            content.Add(Row(Design.Icon(RevealSettledAgents ? "chevron-down" : "chevron-right", 12),
                Text(reveal).FontSize(compact ? 14 : 12)).Height(compact ? 44 : 28).Padding(inset, 0)
                .AlignItems(Align.Center).Gap(6).Foreground(Design.Muted).Focusable().AccessibleName(reveal)
                .Clickable(() => RevealSettledAgents = !RevealSettledAgents).TestId("agents-settled"));
            if (RevealSettledAgents)
                foreach (var member in roster.Where(row => row.Settled))
                    content.Add(AgentRow(member, previews.GetValueOrDefault(member.ThreadId)));
        }
        return ScrollView(content).Grow().TestId("agents-panel");
    }
}
