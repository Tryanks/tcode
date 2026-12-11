using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node HarnessPermissionPicker(string provider, JsonNode? profile, JsonNode permission, JsonArray options)
    {
        string title = L("providers.harness.default_permission");
        string? selected = (string?)(profile?["default_permission"] ?? permission["recommended"]);
        string descriptor = Field(permission, "id");
        var choices = Entries(options).ToArray();
        var selectedChoice = choices.FirstOrDefault(option => Field(option, "value") == selected);
        string label = selectedChoice == null ? "" : PermissionText(descriptor, selectedChoice).Label;
        var open = new Signal<bool>(false);
        bool compact = Design.Compact;
        var trigger = Row(Text(label).FontSize(16).LineHeight(24).MaxLines(1).Grow(),
            Design.Icon("chevron-down", 14).Foreground(Design.Muted)).Gap(8).AlignItems(Align.Center)
            .Width(182).Height(32).Padding(10, 0).CornerRadius(8).Border(1, Design.Border)
            .Hover(style => style.Background(Design.Hover)).Role(SemanticRole.Button).Focusable().AccessibleName(title)
            .Semantics(s => s.HasPopup(PopupKind.Menu)).Clickable(() => open.Value = !open.Value);

        Node Menu()
        {
            var rows = Column().Gap(2).Padding(4).AlignItems(Align.Stretch);
            foreach (var option in choices)
            {
                var (name, description) = PermissionText(descriptor, option);
                string value = Field(option, "value");
                var labels = Column(Text(name).FontSize(compact ? 16 : 14).LineHeight(compact ? 24 : 20))
                    .AlignItems(Align.Stretch).MinWidth(0).Gap(2).Grow();
                if (description.Length > 0)
                    labels.Add(Text(description).MaxLines(1).FontSize(compact ? 14 : 12).LineHeight(compact ? 20 : 16).Color(Design.Muted));
                var action = Row(labels).Gap(8).AlignItems(description.Length > 0 ? Align.Start : Align.Center)
                    .Padding(8, 4).MinHeight(compact ? 44 : 0).CornerRadius(8).Role(SemanticRole.MenuItem).AccessibleName(name)
                    .Semantics(s => s.Selected(value == selected)).Focusable().Hover(style => style.Background(Design.Hover));
                if (value == selected) action.Add(Design.Icon("check", 16));
                rows.Add(action.Clickable(() => { open.Value = false; ProfilePatch(provider, "set_default_permission", value); }));
            }
            return Column(ScrollView(rows).MaxHeight(Math.Min(360, window.Size.Height - 16))).AlignItems(Align.Stretch)
                .MinWidth(320).CornerRadius(12).Background(Design.Popover)
                .Border(1, Design.Border).Elevation(Design.OverlayShadow).Clip().Font(Design.Sans)
                .Role(SemanticRole.Menu).AccessibleName(title).OnKeyDown(e =>
                {
                    if (e.Key == Key.ArrowUp || e.Key == Key.ArrowDown)
                    {
                        e.Handled = true;
                        rows.WindowHost?.MoveFocus(e.Key == Key.ArrowUp);
                    }
                });
        }
        var popup = ShowPopup(() => open.Value, Menu, new PopupOptions
        {
            AnchorNode = () => trigger, Gap = 4, Margin = 8, Adjustments = Fuju.Platform.PopupAdjustments.Slide,
            Dismissed = () => open.Value = false
        });
        return Column(trigger, popup).AlignSelf(Align.Start);
    }
}
