using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed record ControlProfile(string Id, string Kind, string Title, (string Id, string Label)[] Items)
    {
        internal bool Acp => Kind == "acp";
        internal JsonObject Grant(IEnumerable<string> selected, bool every = false) => new()
        {
            ["profile_id"] = Id,
            ["models"] = Acp || every ? SettingsTag("every") : SettingsTag("only", ToStringArray(selected)),
            ["acp_agents"] = ToStringArray(Acp ? selected : [])
        };
        internal JsonObject Whole() => Grant(Items.Select(i => i.Id), every: true);
    }

    private ControlProfile[] ControlProfiles() => ConversationModels().Where(m => m.Collaboration == null)
        .GroupBy(m => m.Provider == "acp" ? BuiltinProfile("acp") : m.Profile ?? BuiltinProfile(m.Provider))
        .Select(group =>
        {
            var sample = group.First();
            bool acp = sample.Provider == "acp";
            string product = ProviderTitle(sample.Provider);
            var config = sample.Profile == null ? Settings?["providers"]?[ProviderKey(sample.Provider)] : Settings?["profiles"]?[sample.Profile];
            string? qualifier = OptionalValue(config?["display_name"]?.ToString() ?? "") ?? sample.Profile;
            string title = acp ? L("space_policy.acp_agents") : qualifier == null ? product : $"{product} ({qualifier})";
            var choices = acp ? group.Where(m => m.Acp != null).Select(m => (m.Acp!, m.Source))
                : group.Where(m => m.Model != null).Select(m => (m.Model!, m.Label));
            return new ControlProfile(group.Key, sample.Provider, title, choices.DistinctBy(i => i.Item1).ToArray());
        }).ToArray();

    private void SetControlGrant(ControlProfile profile, JsonObject? next)
    {
        var profiles = ControlProfiles();
        var scope = ReadSetting("control.agents");
        var grants = (scope == null || (string?)scope["type"] == "every"
                ? profiles.Select(p => (JsonNode)p.Whole()) : Entries(scope["content"]))
            .ToDictionary(g => (string)g["profile_id"]!, StringComparer.Ordinal);
        if (next == null) grants.Remove(profile.Id);
        else grants[profile.Id] = next;
        bool every = profiles.All(p => grants.TryGetValue(p.Id, out var grant) &&
            (p.Acp ? p.Items.All(item => Entries(grant["acp_agents"]).Any(id => id.ToString() == item.Id))
                : (string?)grant["models"]?["type"] == "every"));
        PatchSetting("control_agents", every ? SettingsTag("every") :
            SettingsTag("only", new JsonArray(grants.Values.Select(grant => grant.DeepClone()).ToArray())));
    }

    private Node ControlAgentModels()
    {
        var picker = new Signal<(ControlProfile Profile, Rect Bounds)?>(null);
        var rows = Dynamic(() => ControlAgentRows((profile, trigger) => picker.Value = (profile, trigger.BoundsInWindow)));
        var popup = ShowPopup(() => picker.Value != null,
            () => ControlAgentPicker(picker.Value!.Value.Profile, () => picker.Value = null),
            new PopupOptions {
                AnchorRect = () => picker.Value?.Bounds ?? default,
                Align = PopupAlign.End, Gap = 4, Margin = 8, Dismissed = () => picker.Value = null
            });
        return Column(rows, popup).AlignItems(Align.Stretch);
    }

    private Node ControlAgentRows(Action<ControlProfile, Node> openPicker)
    {
        var scope = ReadSetting("control.agents");
        bool all = scope == null || (string?)scope["type"] == "every";
        var heading = Row(SettingsCaption(L("control.agents.section"))).AlignItems(Align.Center);
        if (!all)
            heading.Add(Design.IconButton("undo", L("settings.reset_item"), () => PatchSetting("control_agents", SettingsTag("every")), 12, 20));
        var rows = Column().AlignItems(Align.Stretch);
        foreach (var profile in ControlProfiles())
        {
            if (!rows.Children.IsEmpty) rows.Add(SettingsDivider());
            var grant = all ? profile.Whole() : Entries(scope?["content"]).FirstOrDefault(g => (string?)g["profile_id"] == profile.Id);
            bool whole = !profile.Acp && (string?)grant?["models"]?["type"] == "every";
            string[] selected = Entries(profile.Acp ? grant?["acp_agents"] : grant?["models"]?["content"]).Select(i => i.ToString()).ToArray();
            var glyph = Design.Icon(HarnessMark(profile.Kind), 16);
            uint color = AccountColor(profile.Kind, profile.Id, Settings?["profiles"]?[profile.Id], profile.Id == BuiltinProfile(profile.Kind));
            if (color != 0) glyph.Foreground(Color.Hex(color));
            var plus = Row(Design.Icon("plus", 12)).Width(20).Height(20).CornerRadius(10).Border(1, Design.Border)
                .AlignItems(Align.Center).Justify(Justify.Center).Role(SemanticRole.Button).Focusable()
                .AccessibleName(L("control.agents.add").Replace("%{name}", profile.Title)).Clickable(() => { });
            if (whole) plus.Enabled(false).Opacity(.5f).ToolTip(L("control.agents.every_model_held"));
            else plus.Semantics(s => s.HasPopup(PopupKind.Menu)).Clickable(() => openPicker(profile, plus));
            var row = Column(Row(glyph, SettingsBodyText(profile.Title).Grow(), plus).AlignItems(Align.Center).Gap(8))
                .AlignItems(Align.Stretch).Padding(12, 10);
            if (!whole && selected.Length == 0) row.Add(SettingsDetailText(L("control.agents.none")).Padding(0, 4, 0, 0));
            else
            {
                var pills = Wrap().Gap(8).Padding(0, 8, 0, 0);
                if (whole) pills.Add(ControlAgentPill(L("control.agents.every_model"), true,
                    () => SetControlGrant(profile, null)));
                else foreach (string id in selected)
                {
                    string label = profile.Items.FirstOrDefault(item => item.Id == id).Label ?? id;
                    pills.Add(ControlAgentPill(label, false, () =>
                    {
                        var rest = selected.Where(item => item != id).ToArray();
                        SetControlGrant(profile, rest.Length == 0 ? null : profile.Grant(rest));
                    }));
                }
                row.Add(pills);
            }
            rows.Add(row);
        }
        return Column(heading, SettingsCard(rows), SectionFootnote(L("control.agents.footnote"))).AlignItems(Align.Stretch);
    }

    private Node ControlAgentPicker(ControlProfile profile, Action close)
    {
        var query = new Signal<string>("");
        var panel = Column().AlignItems(Align.Stretch).Width(Math.Min(280, window.Size.Width - 16));
        if (profile.Items.Length >= 9)
        {
            string search = L("control.agents.search");
            panel.Add(Column(TextField(() => query.Value, value => query.Value = value).Placeholder(search)
                .ClearButton(false).AccessibleName(search)).AlignItems(Align.Stretch).Padding(12, 8, 12, 4));
        }
        Node Choice(string name, string? detail, bool every, Action select)
        {
            var labels = Column(Text(name).FontSize(14).LineHeight(20).Color(every ? Design.Blue : Design.Ink));
            if (detail != null) labels.Add(Text(detail).Font(Design.Mono).FontSize(12).LineHeight(16).Color(Design.Muted));
            var row = Row(labels.Grow()).AlignItems(Align.Center).MinHeight(28).Padding(8, 4).CornerRadius(6)
                .Hover(style => style.Background(Design.Hover)).Role(SemanticRole.MenuItem).Focusable().Clickable(select)
                .AccessibleName(name);
            if (!every) row.Add(Design.Icon("plus", 14).Foreground(Design.Muted));
            return row;
        }
        panel.Add(Dynamic(() =>
        {
            var scope = ReadSetting("control.agents");
            var grant = scope == null || (string?)scope["type"] == "every" ? profile.Whole()
                : Entries(scope["content"]).FirstOrDefault(g => (string?)g["profile_id"] == profile.Id);
            string[] selected = Entries(profile.Acp ? grant?["acp_agents"] : grant?["models"]?["content"])
                .Select(id => id.ToString()).ToArray();
            var left = profile.Items.Where(item => !selected.Contains(item.Id)).ToArray();
            var actions = Column().AlignItems(Align.Stretch).Padding(4).Gap(2);
            if (!profile.Acp) actions.Add(Choice(L("control.agents.use_every_model"),
                L("control.agents.use_every_model_description"), true, () => { close(); SetControlGrant(profile, profile.Whole()); }));
            if (left.Length > 0) actions.Add(Choice(L("control.agents.add_all").Replace("%{count}", left.Length.ToString()),
                null, false, () => SetControlGrant(profile, profile.Grant(selected.Concat(left.Select(item => item.Id))))));
            var options = Column().AlignItems(Align.Stretch).Padding(4).Gap(2);
            foreach (var item in left.Where(item => item.Label.Contains(query.Value, StringComparison.CurrentCultureIgnoreCase)))
                options.Add(Choice(item.Label, profile.Acp ? null : item.Id, false,
                    () => SetControlGrant(profile, profile.Grant(selected.Append(item.Id)))));
            if (options.Children.IsEmpty)
                options.Add(SettingsEmptyRow(L(left.Length == 0 ? "control.agents.all_added" : "control.agents.no_match")));
            return Column(actions, FadedHairline(), ScrollView(options).MaxHeight(Math.Min(260, window.Size.Height - 64)))
                .AlignItems(Align.Stretch);
        }));
        return SettingsCard(panel).Role(SemanticRole.Menu);
    }

    private Node ControlAgentPill(string label, bool every, Action remove)
    {
        float size = Design.Compact ? 18 : 15;
        var cross = Row(Design.Icon("x", 12).Foreground(Design.Canvas))
            .Width(size).Height(size).CornerRadius(size / 2).AlignItems(Align.Center).Justify(Justify.Center)
            .Background(Design.Muted).Focusable().Role(SemanticRole.Button)
            .AccessibleName(L("control.agents.remove").Replace("%{name}", label)).Clickable(remove);
        var text = Text(label).FontSize(Design.Compact ? 14 : 12).LineHeight(Design.Compact ? 20 : 16)
            .FontWeight(every ? 500 : 400).Color(Design.Muted);
        var pill = Row(text).Height(24).CornerRadius(12).Padding(10, 0).AlignItems(Align.Center);
        if (every) pill.Background(() => window.Theme.Get(Design.Blue).WithAlpha(.12f));
        else pill.Background(Design.Secondary);
        if (Design.Compact)
        {
            pill.Add(cross);
            return pill.Padding(10, 0, 3, 0).Gap(6);
        }
        var badge = Stack(pill);
        cross.AlignSelf(Align.End, Align.Start).Translate(5, -5).Opacity(0).Hover(s => s.Opacity(1))
            .FocusVisible(s => s.Opacity(1)).InteractionStateFrom(badge);
        badge.Add(cross);
        return badge;
    }
}
