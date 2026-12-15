using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private OptionState ActiveOption(string id)
    {
        _ = ConversationControlsRevision;
        return OptionState.From(SessionStatus, id);
    }

    private Node TraitsChip(JsonNode[] traits, bool collapsed)
    {
        Node? chip = null;
        string title = L("composer.more_controls");
        string label = collapsed ? "" : TraitLabel(traits);
        void Open() => OpenConversationPopover(chip!, () => L("composer.more_controls"), "composer-traits-panel", close =>
        {
            var descriptors = new Signal<string>("");
            Effect.Start(() =>
            {
                _ = ConversationControlsRevision;
                descriptors.Value = SessionStatus?["provider_option_descriptors"]?.ToJsonString() ?? "";
            });
            return Dynamic(() =>
            {
                _ = descriptors.Value;
                var options = Elements(SessionStatus?["provider_option_descriptors"])
                    .Where(o => Field(o, "role") != "context_window" && (collapsed || Field(o, "role") != "permission"));
                return TraitsPanel(options.ToArray(), close);
            });
        }, 308);
        chip = (collapsed ? Design.IconButton("ellipsis", title, Open, 15, 26)
            : ChatAction("", label, Open, chevron: true, height: Design.Compact ? 44 : 26, chip: true)
                .MaxWidth(Design.Compact ? 90 : 110))
            .Focusable().AccessibleName(label.Length == 0 ? title : title + " · " + label).ToolTip(title).TestId("composer-traits");
        return chip;
    }

    private string TraitLabel(JsonNode[] traits)
    {
        var descriptor = traits.FirstOrDefault(option => Field(option, "role") == "effort") ?? traits[0];
        var shown = ActiveOption(Field(descriptor, "id")).Shown ?? descriptor["default_value"];
        if (Field(descriptor, "kind") == "boolean")
        {
            bool enabled = (bool?)shown == true;
            return Field(descriptor, "role") == "speed" ? L(enabled ? "composer.trait_fast" : "composer.trait_normal") :
                locale.OptionName(Field(descriptor, "label")) + " " + L(enabled ? "composer.on" : "composer.off");
        }
        var choice = Elements(descriptor["options"]).FirstOrDefault(o => JsonNode.DeepEquals(o["value"], shown));
        return Field(choice, "label") is { Length: > 0 } label ? locale.OptionName(label) :
            shown?.ToString() ?? locale.OptionName(Field(descriptor, "label"));
    }

    private Node TraitsPanel(JsonNode[] descriptors, Action close)
    {
        var panel = Column().AlignItems(Align.Stretch).Gap(8);
        var fast = descriptors.Select(FastMode.From).FirstOrDefault(speed => speed != null);
        var speed = descriptors.FirstOrDefault(d => Field(d, "id") == fast?.Id);
        Node Caption(string message) => Text(message).FontSize(12).Color(Design.Muted).Wrap();
        Node FastButton()
        {
            var state = fast == null ? default : ActiveOption(fast.Id);
            var level = fast?.Level(state.Shown) ?? 0;
            var title = L(fast != null ? "composer.fast_mode" : "composer.fast_mode_unsupported");
            var next = fast?.Next(state.Shown);
            var button = Design.IconButton(level switch { 1 => "zap-filled", 2 => "zaps-filled", _ => "zap" },
                title, () => { if (fast != null) SetProviderOption(fast.Id, next); }, 16, Design.Compact ? 44 : 30)
                .Enabled(() => speed != null && ComposerEditable && CanSelectOption(Scope, speed, next))
                .TestId("traits-fast-mode").ToolTip(title);
            if (level != 0) button.Foreground(Design.Blue);
            var row = Row(Text(L("composer.fast_mode")).FontSize(14).Grow()).AlignItems(Align.Center).Gap(4);
            if (fast != null)
            {
                var choice = Elements(speed?["options"]).FirstOrDefault(c => JsonNode.DeepEquals(c["value"], state.Shown ?? fast.Default));
                var name = Field(choice, "label");
                row.Add(Caption(name.Length > 0 ? locale.OptionName(name) : L(level == 0 ? "composer.off" : "composer.on")));
                if (state.Pending != null) row.Add(Caption(L("permission.pending")));
            }
            row.Add(button);
            return row;
        }
        panel.Add(Dynamic(FastButton));
        foreach (var descriptor in descriptors)
        {
            string id = Field(descriptor, "id"), role = Field(descriptor, "role");
            var offered = Elements(descriptor["options"]).ToArray();
            bool speedOption = fast?.Id == id;
            if (speedOption) offered = offered.Where(choice => choice["speed"] == null).ToArray();
            panel.Add(Show(() => ActiveOption(id).Unconfirmed, () => Dynamic(() =>
                Caption(L(ActiveOption(id).Running == null ? "composer.option_unknown" : "composer.option_sent")
                    .Replace("%{harness}", HarnessName(SessionStatus))))));
            if (speedOption && offered.Length < 2) continue;
            var label = role == "effort" ? L("composer.effort") : locale.OptionName(Field(descriptor, "label"));
            if (Field(descriptor, "kind") == "boolean")
            {
                panel.Add(ToggleSwitch(label, () => (bool?)(ActiveOption(id).Shown ?? descriptor["default_value"]) == true,
                    enabled => SetProviderOption(id, JsonValue.Create(enabled))).Enabled(() => ComposerEditable));
                panel.Add(Show(() => ActiveOption(id).Pending != null, () => Caption(L("permission.pending"))));
                continue;
            }
            if (role == "effort" && offered.Length > 1 && offered.All(choice => choice["unavailable"] == null))
            {
                int Index() => Array.FindIndex(offered, choice => JsonNode.DeepEquals(choice["value"], ActiveOption(id).Shown));
                panel.Add(Show(() => Index() >= 0, () =>
                {
                    var detail = Text(() =>
                    {
                        var index = Index();
                        string value = index < 0 ? "" : locale.OptionName(Field(offered[index], "label"));
                        return value + (ActiveOption(id).Pending == null ? "" : " · " + L("permission.pending"));
                    }).FontSize(14).Color(Design.Muted);
                    var slider = Slider(() => Math.Max(0, Index()), number =>
                    {
                        int selected = Math.Clamp((int)Math.Round(number), 0, offered.Length - 1);
                        if (selected != Index()) SetProviderOption(id, offered[selected]["value"]);
                    }, maximum: offered.Length - 1, tickFrequency: 1)
                        .Enabled(() => ComposerEditable).TestId("traits-effort").AccessibleName(label);
                    return Column(Row(Text(label).FontSize(14).Grow(), detail).AlignItems(Align.Center), slider)
                        .AlignItems(Align.Stretch);
                }, () => TraitChoices(descriptor, offered, label)));
            }
            else panel.Add(TraitChoices(descriptor, offered, label));
        }
        panel.Add(Show(() => { _ = ConversationControlsRevision; return Flag(SessionStatus, "options_pending_restart"); },
            () => Caption(L("composer.restart_note"))));
        if (SessionStatus?["injected_tools"] != null)
            panel.Add(SubtleButton(L("pull_requests.agent_sees"), () => { close(); _ = OpenAgentTools(); }));
        return panel;
    }

    private Node TraitChoices(JsonNode descriptor, JsonNode[] choices, string label)
    {
        string id = Field(descriptor, "id");
        bool permission = Field(descriptor, "role") == "permission";
        var list = Column(Text(label).FontSize(12).Color(Design.Muted)).AlignItems(Align.Stretch).Gap(2);
        foreach (var choice in choices)
        {
            var value = choice["value"];
            bool Running() => JsonNode.DeepEquals(value, ActiveOption(id).Running);
            bool Pending() => JsonNode.DeepEquals(value, ActiveOption(id).Pending);
            var title = permission ? PermissionText(id, choice).Label : locale.OptionName(Field(choice, "label"));
            if (JsonNode.DeepEquals(value, descriptor["default_value"])) title += L("composer.option_default");
            string reason = Field(choice, "unavailable");
            if (reason.Length == 0 && permission && !AllowedPermission(Scope, choice)) reason = L("space_policy.permission_unavailable");
            var row = Row(Text(title).FontSize(Design.Compact ? 16 : 14).Wrap().Grow(),
                    Show(Running, () => Design.Icon("check", 14).Foreground(Design.Blue)),
                    Show(Pending, () => Text(L("permission.pending")).FontSize(12).Color(Design.Muted)))
                .Gap(6).MinHeight(Design.Compact ? 44 : 28).Padding(8, 4).AlignItems(Align.Center)
                .CornerRadius(6).Hover(s => s.Background(Design.Hover)).Focusable().Role(SemanticRole.Button)
                .AccessibleName(title).Clickable(() => SetProviderOption(id, value))
                .Enabled(() => ComposerEditable && CanSelectOption(Scope, descriptor, value));
            list.Add(row);
            if (reason.Length > 0) list.Add(Text(locale.FromEnglish("permission.unavailable", reason)).Wrap().FontSize(12).Color(Design.Muted));
        }
        return list;
    }
}
