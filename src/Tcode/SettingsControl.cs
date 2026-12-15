using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node ControlSettings() => Column(
        SettingsCard(Column(SettingSwitch("control.settings.enabled", "control.enabled", "control_enabled", true),
            SettingSwitch("control.settings.machines", "control.machines", "control_machines", true),
            SettingSwitch("control.settings.visualize_enabled", "visualize.enabled", "visualize_enabled", true)).AlignItems(Align.Stretch)),
        ControlAgentModels(),
        SettingGroup("control.subagents.section",
            SettingChoice("control.subagents.child_approval.title", "orchestrate.child_approval", "orchestrate_child_approval", "auto",
                ("auto", "control.subagents.child_approval.auto"), ("orchestrator", "control.subagents.child_approval.orchestrator"),
                ("manual", "control.subagents.child_approval.manual"), ("always_allow", "control.subagents.child_approval.always_allow")),
            SettingSwitch("control.subagents.child_worktrees.title", "orchestrate.child_worktrees", "orchestrate_child_worktrees")),
        ActivityList()
    ).AlignItems(Align.Stretch).Gap(24);

    private sealed record SettingsModel(string Profile, string Provider, string Id, string Name, string? Acp)
    {
        internal JsonObject ModelRef() => new()
        {
            ["provider"] = Provider, ["profile_id"] = Profile == BuiltinProfile(Provider) ? null : Profile, ["model"] = Id
        };
    }

    private IEnumerable<SettingsModel> AvailableModels() => ConversationModels()
        .Where(m => m.Collaboration == null && m.Model != null)
        .Select(m => new SettingsModel(m.Profile ?? BuiltinProfile(m.Provider), m.Provider, m.Model!, m.Label, m.Acp));

    private async Task EditAgentGrants(JsonNode? original, Action<JsonObject> save)
    {
        var every = new Signal<bool>(original == null || (string?)original["type"] == "every");
        var grants = Entries(original?["content"]).Select(x => x.DeepClone()).ToDictionary(x => x["profile_id"]!.ToString());
        var rows = new List<Node> { ToggleSwitch(L("space_policy.agents.every"), () => every.Value, v => every.Value = v) };
        foreach (var profile in ControlProfiles())
        {
            var grant = grants.GetValueOrDefault(profile.Id);
            var allowAll = new Signal<bool>(!profile.Acp && Field(grant?["models"], "type") == "every");
            var selected = Entries(profile.Acp ? grant?["acp_agents"] : grant?["models"]?["content"])
                .Select(n => n.ToString()).ToHashSet(StringComparer.Ordinal);
            void Update()
            {
                if (!allowAll.Value && selected.Count == 0) grants.Remove(profile.Id);
                else grants[profile.Id] = profile.Grant(selected, allowAll.Value);
            }
            rows.Add(Show(() => !every.Value, () =>
            {
                var choices = Column(Text(profile.Title).FontWeight(500)).AlignItems(Align.Stretch).Gap(4);
                if (!profile.Acp)
                    choices.Add(CheckBox(L("control.agents.every_model"), () => allowAll.Value,
                        value => { allowAll.Value = value; Update(); }));
                foreach (var (id, label) in profile.Items)
                {
                    var pick = new Signal<bool>(selected.Contains(id));
                    choices.Add(Show(() => !allowAll.Value, () => CheckBox(label, () => pick.Value, value =>
                    {
                        pick.Value = value;
                        if (value) selected.Add(id); else selected.Remove(id);
                        Update();
                    })));
                }
                return choices;
            }));
        }
        if (await Form(L("space_policy.agents.title"), ScrollView(Column(rows.ToArray()).Gap(8)).Height(320)))
            save(every.Value ? SettingsTag("every") : SettingsTag("only",
                new JsonArray(grants.Values.Select(grant => grant.DeepClone()).ToArray())));
    }

    private static JsonArray ToStringArray(IEnumerable<string> values) =>
        new(values.Select(v => (JsonNode?)JsonValue.Create(v)).ToArray());

    [State] private partial JsonNode? RoleTemplates { get; set; }

    [State] private partial string? RoleUpdate { get; set; }
    private int roleRequest;

    private async Task LoadRoleTemplates(bool refresh = false)
    {
        if (!HasHostSettings || RoleUpdate == "refreshing") return;
        int request = ++roleRequest;
        string? previous = (string?)RoleTemplates?["updatedAt"];
        RoleUpdate = refresh ? "refreshing" : null;
        if (refresh)
        {
            var result = await SendCommand("refresh_collaboration_templates").ConfigureAwait(false);
            if (Unmounted.IsCancellationRequested) return;
            window.Post(() =>
            {
                if (request != roleRequest || !HasHostSettings || Unmounted.IsCancellationRequested) return;
                if (result == null) RoleUpdate = "failed";
                else _ = ReadRoleTemplates(request, previous, true);
            });
        }
        else await ReadRoleTemplates(request, previous, false);
    }

    private async Task ReadRoleTemplates(int request, string? previous, bool refresh)
    {
        var value = await Query("collaboration_templates").ConfigureAwait(false);
        if (Unmounted.IsCancellationRequested) return;
        window.Post(() =>
        {
            if (Unmounted.IsCancellationRequested || !HasHostSettings || request != roleRequest) return;
            var templates = value?["content"] as JsonObject;
            if (templates != null) RoleTemplates = templates;
            RoleUpdate = templates == null ? "failed" : !refresh ? null :
                previous == (string?)templates["updatedAt"] ? "current" : "refreshed";
        });
    }

    private static Node SettingsEmptyRow(string label) =>
        Design.WrappedLabel(label).Color(Design.Muted).FontSize(12).LineHeight(16).Padding(12, 16);

    private static Node SectionFootnote(string label) => Design.WrappedLabel(label).Color(Design.Muted)
        .FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16).Padding(12, 8, 0, 0);

    private Node CollaborationSettings()
    {
        var plans = DataSettings(() =>
        {
            var collabs = Entries(Settings?["collaborations"]).ToList();
            if (collabs.Count == 0) return [SettingsEmptyRow(L("collaborations.empty"))];
            return collabs.Select(collab =>
            {
                string title = (string?)collab["name"] ?? L("collaborations.unnamed");
                Node Badge(JsonNode model)
                {
                    string provider = (string?)model["provider"] ?? "";
                    string name = AvailableModels().FirstOrDefault(m => SameCollaborationModel(m.ModelRef(), model))?.Name
                        ?? (string?)model["model"] ?? "";
                    return Row(Design.Icon(HarnessMark(provider), 12), Text(name).FontSize(12)).AlignItems(Align.Center)
                        .Padding(6, 2).CornerRadius(6).Gap(4).Background(Design.Secondary);
                }
                var flow = Wrap().Gap(6);
                if (collab["lead"] is {} lead) flow.Add(Badge(lead));
                var members = Entries(collab["members"]).ToArray();
                flow.Add(members.Length == 0 ? Text(L("collaborations.members.none_short")).FontSize(12).Color(Design.Muted)
                    : Design.Icon("arrow-right", 12).Foreground(Design.Muted));
                foreach (var member in members) flow.Add(Badge(member));
                return Column(Text(title).FontSize(14).FontWeight(500), flow).Gap(6).Padding(12).AlignItems(Align.Start)
                    .Hover(style => style.Background(Design.Hover)).Clickable(() => _ = EditCollaboration(collab)).AccessibleName(title);

            });
        });
        var add = Row(Design.Icon("plus", 12), Text(L("collaborations.new")).FontSize(16).LineHeight(24))
            .Height(24).Padding(10, 0).AlignItems(Align.Center).Gap(4).Border(1, Design.Border).CornerRadius(10)
            .Hover(style => style.Background(Design.Hover)).Clickable(() => _ = EditCollaboration(null))
            .Focusable().AccessibleName(L("collaborations.new"));
        var plansSection = Column(Row(SettingsCaption(L("collaborations.section")).Grow(), Column(add).Padding(0, 0, 0, 4))
                .AlignItems(Align.End), SettingsCard(plans), SectionFootnote(L("collaborations.footnote"))).AlignItems(Align.Stretch);
        var guideSection = Column(SettingGroup("collaborations.guide.section", CollaborationGuides()),
            SectionFootnote(L("collaborations.guide.footnote"))).AlignItems(Align.Stretch);
        var labels = Column(Text(() => RoleTemplates == null ? L("collaborations.templates.loading")
                : L("collaborations.templates.count").Replace("%{count}", Entries(RoleTemplates["roles"]).Count().ToString()))
                .FontSize(Design.Compact ? 16 : 14).LineHeight(Design.Compact ? 24 : 20).Wrap(),
            Show(() => RoleTemplates?["updatedAt"] != null, () => Text(() => L("collaborations.templates.updated")
                .Replace("%{date}", RoleTemplates?["updatedAt"]?.ToString() ?? ""))
                .FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16).Color(Design.Muted)),
            Dynamic(() => RoleUpdate is { } status ? SettingsDetailText(L("collaborations.templates." + status)) : null))
            .AlignItems(Align.Stretch).Gap(2);
        var refresh = Button(L("collaborations.templates.refresh"), () => _ = LoadRoleTemplates(true))
            .Enabled(() => RoleUpdate != "refreshing").TestId("refresh-collaboration-templates");
        Node templates = Design.Compact
            ? Column(labels, refresh).AlignItems(Align.Start).Gap(8)
            : Row(labels.Grow(), refresh).AlignItems(Align.Center).Gap(12);
        var templateSection = Column(SettingGroup("collaborations.templates.section", templates.Padding(12, 10)),
            SectionFootnote(L("collaborations.templates.footnote"))).AlignItems(Align.Stretch);
        var sections = Column().AlignItems(Align.Stretch).Gap(24);
        sections.Add(Show(() => ReadSetting("control.enabled")?.GetValue<bool>() == false,
            () => Text(L("collaborations.needs_control")).Color(Design.Warning).Wrap().Padding(12)));
        sections.Add(plansSection);
        sections.Add(guideSection);
        sections.Add(templateSection);
        return sections;
    }

}
