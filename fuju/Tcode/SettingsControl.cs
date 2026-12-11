using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial JsonNode? ControlActivity { get; set; }

    private Node ControlSettings() => Column(
        SettingSwitch("control.settings.enabled", "control.enabled", "control_enabled", true),
        SettingSwitch("control.settings.machines", "control.machines", "control_machines", true),
        SettingSwitch("control.settings.visualize_enabled", "visualize.enabled", "visualize_enabled", true),
        SettingChoice("control.subagents.child_approval.title", "orchestrate.child_approval", "orchestrate_child_approval", "auto",
            ("auto", "control.subagents.child_approval.auto"), ("orchestrator", "control.subagents.child_approval.orchestrator"),
            ("manual", "control.subagents.child_approval.manual"), ("always_allow", "control.subagents.child_approval.always_allow")),
        SettingSwitch("control.subagents.child_worktrees.title", "orchestrate.child_worktrees", "orchestrate_child_worktrees"),
        SettingChoice("control.settings.automation", "settlement_automation", "settlement_automation", "explicit_signals",
            ("off", "control.settings.automation_off"), ("suggest", "control.settings.automation_suggest"),
            ("explicit_signals", "control.settings.automation_explicit")),
        Button(L("control.agents.section"), async ct => await EditAgentGrants(
            ReadSetting("control.agents"), value => PatchSetting("control_agents", value))),
        Button(L("control.settings.activity"), async ct =>
        {
            var result = await Query("control_activity", new() { ["limit"] = 100, ["filter"] = new JsonObject() });
            ControlActivity = result?["content"];
        }),
        Dynamic(() => Column(Entries(ControlActivity?["entries"]).Select(entry =>
            Row(Text(entry["action"]?["action"]?.ToString() ?? "").Wrap().Grow(),
                Button(entry["target_thread_id"]?.ToString() ?? "", () =>
                    { if (entry["target_thread_id"]?.ToString() is { } id) SelectSession(id); }))).ToArray()).Gap(4))
    ).Gap(12);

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

    private Node CollaborationSettings() => Column(
        Button(L("collaboration.new"), async ct => await EditCollaboration(null)),
        DataSettings(() => Entries(Settings?["collaborations"]).Select(collab =>
        {
            string title = (string?)collab["name"] ?? "";
            return Column(Row(Text(title).Grow(), Button(L("collaboration.dialog.edit"),
                async ct => await EditCollaboration(collab)), Button(L("collaboration.remove"), async ct =>
                await ConfirmSetting(L("collaboration.remove"), title, "collaboration.remove", () =>
                    PatchSetting("remove_collaboration", new JsonObject { ["id"] = collab["id"]?.DeepClone() })))).Gap(8),
                Text((string?)collab["lead"]?["model"] ?? "").Wrap()).Gap(4);
        }))).Gap(10);

    private async Task EditCollaboration(JsonNode? existing)
    {
        var models = AvailableModels().Where(m => m.Acp == null).ToList();
        string? ExistingKey(JsonNode? m) => m == null ? null : (string?)m["profile_id"] ??
            BuiltinProfile((string?)m["provider"] ?? "");
        var lead = new Signal<SettingsModel?>(models.FirstOrDefault(m => m.Profile == ExistingKey(existing?["lead"]) &&
            m.Id == (string?)existing?["lead"]?["model"]) ?? (existing == null ? models.FirstOrDefault() : null));
        var name = TextField((string?)existing?["name"] ?? "").Header(L("collaboration.dialog.name"));
        var mandate = TextArea((string?)existing?["lead_mandate"] ?? "").Header(L("collaboration.lead.title"));
        var rows = new List<Node>
        {
            name, ComboBox(() => lead.Value, v => lead.Value = v, () => models,
                m => (m.Profile, m.Id), m => m.Profile + " · " + m.Name,
                (string?)existing?["lead"]?["model"] ?? L("collaboration.lead.pick")).AccessibleName(L("collaboration.lead.title")), mandate,
            Text(L("collaboration.members.title"))
        };
        var members = Entries(existing?["members"]).Select(m => m.DeepClone()).ToList();
        foreach (var model in models)
        {
            JsonNode? member = members.FirstOrDefault(m => model.Profile == ExistingKey(m) && model.Id == (string?)m["model"]);
            var selected = new Signal<bool>(member != null);
            var instructions = new Signal<string>((string?)member?["mandate"] ?? "");
            rows.Add(CheckBox(model.Profile + " · " + model.Name, () => selected.Value, v =>
            {
                selected.Value = v;
                if (v)
                {
                    member ??= model.ModelRef();
                    member["id"] ??= Guid.NewGuid().ToString("N");
                    members.Add(member);
                }
                else if (member != null) members.Remove(member);
            }));
            rows.Add(Show(() => selected.Value, () => TextArea(() => instructions.Value, v =>
            {
                instructions.Value = v;
                if (member != null) member["mandate"] = v;
            }).Header(L("collaboration.members.mandate_placeholder"))));
        }
        if (await Form(L(existing == null ? "collaboration.dialog.new" : "collaboration.dialog.edit"),
            ScrollView(Column(rows.ToArray()).Gap(6)).Height(340)) && OptionalValue(name.Text) is { } title)
        {
            JsonObject collab = existing?.DeepClone().AsObject() ?? new JsonObject { ["id"] = Guid.NewGuid().ToString("N") };
            if (lead.Value is { } decision) collab["lead"] = decision.ModelRef();
            if (collab["lead"] == null) { Error = L("collaboration.lead.pick"); return; }
            collab["name"] = title;
            collab["lead_mandate"] = mandate.Text;
            collab["members"] = new JsonArray(members.ToArray());
            PatchSetting("save_collaboration", collab);
        }
    }
}
