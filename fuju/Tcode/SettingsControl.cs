using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial JsonNode? ControlActivity { get; set; }

    private Node ControlSettings() => Column(
        SettingsCard(Column(SettingSwitch("control.settings.enabled", "control.enabled", "control_enabled", true),
            SettingSwitch("control.settings.machines", "control.machines", "control_machines", true),
            SettingSwitch("control.settings.visualize_enabled", "visualize.enabled", "visualize_enabled", true)).AlignItems(Align.Stretch)),
        Column(SettingsCaption(L("control.agents.section")), SettingsCard(DataSettings(() =>
        {
            var grant = ReadSetting("control.agents");
            return Entries(Providers?["harnesses"]).Where(h => (string?)h["provider"] != "acp").Select(h =>
            {
                string kind = (string)h["provider"]!;
                var item = Entries(grant?["content"]).FirstOrDefault(g => (string?)g["provider"] == kind);
                string allowed = (string?)grant?["type"] is null or "every" || (bool?)item?["all"] == true
                    ? L("control.agents.every_model") : string.Join(", ", Entries(item?["models"]).Select(m => m.ToString()));
                return Row(Design.Icon(HarnessMark(kind)), Column(Text(ProviderTitle(kind)).FontSize(16),
                    Text(allowed).FontSize(12).Color(Design.Muted).Wrap()).Grow(), Design.Icon("chevron-right", 14))
                    .Padding(12, 10).AlignItems(Align.Center).Gap(8).MinHeight(44).Clickable(async () =>
                        await EditAgentGrants(ReadSetting("control.agents"), value => PatchSetting("control_agents", value)));
            });
        })), SettingFootnote(L("control.agents.footnote"))).AlignItems(Align.Stretch),
        SettingGroup("control.subagents.section",
            SettingChoice("control.subagents.child_approval.title", "orchestrate.child_approval", "orchestrate_child_approval", "auto",
                ("auto", "control.subagents.child_approval.auto"), ("orchestrator", "control.subagents.child_approval.orchestrator"),
                ("manual", "control.subagents.child_approval.manual"), ("always_allow", "control.subagents.child_approval.always_allow")),
            SettingSwitch("control.subagents.child_worktrees.title", "orchestrate.child_worktrees", "orchestrate_child_worktrees")),
        SettingGroup("control.settings.activity", Row(Text(L("control.settings.activity_footnote")).Wrap().Grow().Color(Design.Muted),
            Button(L("control.settings.activity_refresh"), async ct =>
            {
                var result = await Query("control_activity", new() { ["limit"] = 100, ["filter"] = new JsonObject() });
                ControlActivity = result?["content"];
            })).Gap(8).Padding(12),
            Dynamic(() => Column(Entries(ControlActivity?["entries"]).Select(entry =>
                Row(Text(entry["action"]?["action"]?.ToString() ?? "").Wrap().Grow(),
                    Button(entry["target_thread_id"]?.ToString() ?? "", () =>
                        { if (entry["target_thread_id"]?.ToString() is { } id) SelectSession(id); }))).ToArray()).AlignItems(Align.Stretch)))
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
        foreach (var group in AvailableModels().GroupBy(m => m.Profile))
        {
            string profile = group.Key;
            var grant = grants.GetValueOrDefault(profile);
            var hadAll = (string?)grant?["models"]?["type"] == "every";
            var allowAll = new Signal<bool>(hadAll);
            var selected = Entries(grant?["models"]?["content"]).Select(n => n.ToString()).ToHashSet();
            var acp = Entries(grant?["acp_agents"]).Select(n => n.ToString()).ToHashSet();
            void Update()
            {
                if (!allowAll.Value && selected.Count == 0) { grants.Remove(profile); return; }
                grants[profile] = new JsonObject
                {
                    ["profile_id"] = profile,
                    ["models"] = allowAll.Value ? SettingsTag("every") : SettingsTag("only", ToStringArray(selected)),
                    ["acp_agents"] = ToStringArray(acp)
                };
            }
            rows.Add(Show(() => !every.Value, () =>
            {
                var choices = new List<Node> { Text(profile), CheckBox(L("control.agents.every_model"),
                    () => allowAll.Value, v => { allowAll.Value = v; Update(); }) };
                foreach (var agent in group.Where(m => m.Acp != null).Select(m => m.Acp!).Distinct())
                {
                    var checkedAgent = new Signal<bool>(acp.Contains(agent));
                    choices.Add(CheckBox(agent, () => checkedAgent.Value, v =>
                    {
                        checkedAgent.Value = v;
                        if (v) acp.Add(agent); else acp.Remove(agent);
                        Update();
                    }));
                }
                foreach (var model in group.DistinctBy(m => m.Id))
                {
                    var pick = new Signal<bool>(selected.Contains(model.Id));
                    choices.Add(Show(() => !allowAll.Value, () => CheckBox(model.Name, () => pick.Value, v =>
                    {
                        pick.Value = v;
                        if (v) selected.Add(model.Id); else selected.Remove(model.Id);
                        Update();
                    })));
                }
                return Column(choices.ToArray()).Gap(4);
            }));
        }
        if (await Form(L("space_policy.agents.title"), ScrollView(Column(rows.ToArray()).Gap(8)).Height(320)))
            save(every.Value ? SettingsTag("every") : SettingsTag("only", new JsonArray(grants.Values.ToArray())));
    }

    private static JsonArray ToStringArray(IEnumerable<string> values) =>
        new(values.Select(v => (JsonNode?)JsonValue.Create(v)).ToArray());

    [State] private partial JsonNode? RoleTemplates { get; set; }

    private async Task LoadRoleTemplates(bool refresh = false)
    {
        if (refresh) await SendCommand("refresh_collaboration_templates");
        var value = await Query("collaboration_templates").ConfigureAwait(false);
        window.Post(() =>
        {
            if (!Unmounted.IsCancellationRequested && HasHostSettings && value?["content"] is JsonObject templates)
                RoleTemplates = templates;
        });
    }

    private Node CollaborationSettings() => Column(
        Row(SettingsCaption(L("collaborations.section")).Grow(),
            Button(L("collaborations.new"), async ct => await EditCollaboration(null)).FontSize(12)).AlignItems(Align.Center),
        SettingsCard(DataSettings(() =>
        {
            var collabs = Entries(Settings?["collaborations"]).ToList();
            if (collabs.Count == 0) return [SettingFootnote(L("collaborations.empty")).Padding(12)];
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
        })), SettingFootnote(L("collaborations.footnote")),
        SettingGroup("collaborations.guide.section", DataSettings(CollaborationGuideRows)),
        SettingFootnote(L("collaborations.guide.footnote")),
        SettingGroup("collaborations.templates.section", Row(Column(Text(() => RoleTemplates == null ? L("collaborations.templates.loading") :
                    L("collaborations.templates.count").Replace("%{count}", Entries(RoleTemplates["roles"]).Count().ToString()))
                    .FontSize(14), Text(() => RoleTemplates?["updatedAt"] is {} date
                    ? L("collaborations.templates.updated").Replace("%{date}", date.ToString()) : "").FontSize(12).Color(Design.Muted))
                .Grow(), Button(L("collaborations.templates.refresh"), async () => await LoadRoleTemplates(true)).FontSize(12))
            .Padding(12).AlignItems(Align.Center)),
        SettingFootnote(L("collaborations.templates.footnote"))
    ).AlignItems(Align.Stretch).Gap(8);

}
