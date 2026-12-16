using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node AutoSettleDaysRow()
    {
        const string key = "settings.auto_settle.days";
        var box = FluentUI.NumberBox(() => (double?)ReadSetting("auto_settle_after_days") ?? 3,
            days =>
            {
                if (double.IsFinite(days)) PatchSetting("auto_settle_after_days", days);
            }, minimum: 1, maximum: 90);
        box.Field.AccessibleName(L(key)).TestId("settle-days");
        return SettingRow(key, box.Width(144));
    }

    private Node ProjectThreadRules()
    {
        var projects = new Signal<IReadOnlyList<JsonNode>>([]);
        var overrides = new Signal<JsonNode?>(null);
        var same = EqualityComparer<JsonNode>.Create(JsonNode.DeepEquals);
        Effect.Start(() =>
        {
            _ = ProjectSectionsRevision;
            var current = Projects;
            if (!projects.Peek().SequenceEqual(current, same)) projects.Value = current;
            var rules = ReadSetting("project_settlement_overrides");
            if (!JsonNode.DeepEquals(overrides.Peek(), rules)) overrides.Value = rules;
        });
        return Dynamic(() => ProjectRulesList(projects.Value, overrides.Value));
    }

    private Node ProjectRulesList(IReadOnlyList<JsonNode> available, JsonNode? rules)
    {
        var projects = available.OrderBy(p => (string?)p["name"], StringComparer.CurrentCultureIgnoreCase).ToArray();
        var choices = projects.Where(p => rules?[p["id"]!.ToString()] == null).Select(p =>
            MenuFlyoutItem((string)p["name"]!, () => _ = EditProjectThreadRules(p))).ToArray();
        var rows = new List<Node> { SettingRow("settings.auto_settle.overrides", Design.Compact ? Spacer() :
            DropDownButton(L("settings.auto_settle.add_override"), choices).Enabled(() => choices.Length > 0)) };
        foreach (var p in projects)
        {
            string id = (string)p["id"]!;
            var setting = rules?[id] as JsonObject;
            if (!Design.Compact && setting == null) continue;
            var row = Row(Design.Icon("folder", 14), Text((string)p["name"]!).FontSize(14).Grow())
                .AlignItems(Align.Center).Gap(8).Padding(12, 8);
            if (setting != null)
            {
                var summary = new List<string>();
                if (setting.ContainsKey("auto_settle_after_days")) summary.Add(DaysLabel((double?)setting["auto_settle_after_days"]));
                if ((bool?)setting["auto_settle_on_merge"] is {} merge) summary.Add(L("settings.auto_settle.summary_merge").Replace("%{value}", OnOff(merge)));
                row.Add(Text(string.Join(" · ", summary)).FontSize(12).Color(Design.Muted));
            }
            if (Design.Compact) row.Add(Design.Icon("chevron-right", 16));
            else row.Add(SubtleButton(L("settings.auto_settle.edit"), async () => await EditProjectThreadRules(p)));
            if (!Design.Compact && setting != null) row.Add(Design.IconButton("close", L("settings.auto_settle.remove_override"),
                () => ProjectRulesPatch(id, null), 12, 24));
            if (Design.Compact) row.Clickable(async () => await EditProjectThreadRules(p));
            rows.Add(row);
        }
        return Column(rows.ToArray()).AlignItems(Align.Stretch);
    }

    private string OnOff(bool on) => L("settings.auto_settle." + (on ? "on" : "off"));
    private string DaysLabel(double? value) => value switch
    {
        null => L("settings.auto_settle.never"), 1 => L("settings.auto_settle.days_value_one"),
        _ => L("settings.auto_settle.days_value").Replace("%{count}", value.Value.ToString("G"))
    };

    private void ProjectRulesPatch(string projectId, JsonObject? rules) => PatchSetting("project_settlement",
        new JsonObject { ["project_id"] = projectId, ["value"] = rules });

    internal async Task EditProjectThreadRules(JsonNode project)
    {
        if (ViewOnly || (string?)Scope?["type"] != "full") return;
        string id = (string)project["id"]!;
        var saved = ReadSetting("project_settlement_overrides")?[id] as JsonObject;
        var daysMode = new Signal<int>(saved?.ContainsKey("auto_settle_after_days") != true ? 0 : saved["auto_settle_after_days"] == null ? 1 : 2);
        var days = new Signal<double>((double?)saved?["auto_settle_after_days"] ?? (double?)ReadSetting("auto_settle_after_days") ?? 3);
        var mergeMode = new Signal<int>((bool?)saved?["auto_settle_on_merge"] switch { null => 0, true => 1, _ => 2 });
        string Default(string text) => L("settings.auto_settle.use_default").Replace("%{value}", text);
        Node Choice(Signal<int> value, params string[] labels)
        {
            if (Design.Compact)
            {
                var rows = Column().AlignItems(Align.Stretch);
                foreach (var (label, index) in labels.Select((label, index) => (label, index)))
                {
                    if (index > 0) rows.Add(SettingsDivider());
                    rows.Add(Row(Text(label).FontSize(16).LineHeight(24).Grow(),
                            Show(() => value.Value == index, () => Design.Icon("check", 16).Foreground(Design.Blue)))
                        .Gap(12).AlignItems(Align.Center).Padding(12, 0).Height(44).AccessibleName(label)
                        .Focusable().Clickable(() => value.Value = index));
                }
                return SettingsCard(rows);
            }
            var choices = labels.Select((label, index) => RadioMenuFlyoutItem(label,
                () => value.Value == index, () => value.Value = index)).ToArray();
            return Row(Text(() => labels[value.Value]).FontSize(16).Grow(),
                    Design.Icon("chevron-down", 14).Foreground(Design.Muted))
                .AlignItems(Align.Center).AlignSelf(Align.Stretch).Padding(10, 0).Height(32)
                .CornerRadius(9).Border(1, Design.Border).Hover(s => s.Background(Design.Hover))
                .Focusable().Clickable(() => { }).MenuFlyout(choices);
        }
        Node Body() => Column(Text(L("settings.auto_settle.title")).FontSize(Design.Compact ? 16 : 14).LineHeight(Design.Compact ? 24 : 20),
            Choice(daysMode, Default(DaysLabel((double?)ReadSetting("auto_settle_after_days"))),
                L("settings.auto_settle.never"), L("settings.auto_settle.after_days")),
            Show(() => daysMode.Value == 2, () => Column(Text(L("settings.auto_settle.days")).FontSize(12),
                NumberBox(() => days.Value, value => { if (double.IsFinite(value)) days.Value = value; }, minimum: 1, maximum: 90))),
            Text(L("settings.auto_settle.on_merge")).FontSize(Design.Compact ? 16 : 14).LineHeight(Design.Compact ? 24 : 20).Padding(0, 12, 0, 0),
            Choice(mergeMode, Default(OnOff((bool?)ReadSetting("auto_settle_on_merge") == true)), OnOff(true), OnOff(false)))
            .AlignItems(Align.Stretch).Gap(12);
        void Save()
        {
            var rules = (JsonObject?)saved?.DeepClone() ?? new JsonObject();
            if (daysMode.Value == 0) rules.Remove("auto_settle_after_days");
            else rules["auto_settle_after_days"] = daysMode.Value == 1 ? null : days.Value;
            if (mergeMode.Value == 0) rules.Remove("auto_settle_on_merge");
            else rules["auto_settle_on_merge"] = mergeMode.Value == 1;
            if (!ViewOnly && (string?)Scope?["type"] == "full") ProjectRulesPatch(id, rules.Count == 0 ? null : rules);
        }
        string title = L("settings.auto_settle.dialog_title").Replace("%{project}", (string)project["name"]!);
        if (Design.Compact)
        {
            Page = "settings";
            SetSettingsSection("settings.threads");
            SettingsNestedTitle = (string)project["name"]!;
            SettingsNested = () => Column(Body(), Button(L("settings.auto_settle.save"), () => { Save(); SettingsNested = null; })
                .FontSize(16).Height(32).Background(Design.Secondary).AlignSelf(Align.Stretch)).AlignItems(Align.Stretch).Gap(12);
        }
        else await SettingsDialog(title, done => Column(Body().Padding(0, 11, 0, 8),
            Row(Button(L("settings.cancel"), () => done(false)).FontSize(16).Background(Design.Secondary), AccentButton(L("settings.auto_settle.save"), () => { Save(); done(true); }).FontSize(16))
                .Justify(Justify.End).Gap(8)).AlignItems(Align.Stretch).Gap(8),
            titleContent: () => Text(title).FontSize(18).FontWeight(400).Color(Design.Ink));
    }
}
