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
        var ownerScope = Fuju.Scope.CurrentScope;
        Node? layer = null;
        Fuju.Scope? lifetime = null;
        CancellationTokenRegistration onClose = default;
        Node? first = null, active = null;
        bool compact = Design.Compact;
        var trigger = Row(Text(label).FontSize(16).LineHeight(24).MaxLines(1).Grow(),
            Design.Icon("chevron-down", 14).Foreground(Design.Muted)).Gap(8).AlignItems(Align.Center)
            .Width(182).Height(32).Padding(10, 0).CornerRadius(8).Border(1, Design.Border)
            .Hover(style => style.Background(Design.Hover)).Role(SemanticRole.Button).Focusable().AccessibleName(title)
            .Semantics(s => s.HasPopup(PopupKind.Menu));
        trigger.Clickable(Open);
        void Close()
        {
            if (layer == null) return;
            layer.WindowHost?.RemoveOverlay(layer);
            layer = null;
            onClose.Dispose();
            lifetime?.Dispose();
            lifetime = null;
            trigger.Border(1, Design.Border);
            trigger.Focus();
        }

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
                first ??= action;
                if (value == selected) active = action;
                rows.Add(action.Clickable(() => { Close(); ProfilePatch(provider, "set_default_permission", value); }));
            }
            return Column(ScrollView(rows).MaxHeight(Math.Min(360, window.Size.Height - 16))).AlignItems(Align.Stretch)
                .MinWidth(320).Padding(4).CornerRadius(12).Background(Design.Popover)
                .Border(1, Design.Border).Elevation(Design.OverlayShadow).Clip().Font(Design.Sans)
                .Role(SemanticRole.Menu).AccessibleName(title);
        }

        void Open()
        {
            if (layer != null || ownerScope is not { IsDisposed: false } || trigger.WindowHost is not { } host) return;
            first = active = null;
            lifetime = new Fuju.Scope(ownerScope, this);
            lifetime.Run(() =>
            {
                var outside = Stack().Background(Color.Transparent).OnPointerPressed(e => { e.Handled = true; Close(); });
                layer = new HarnessMenuPlacement(outside, Menu(), trigger).FocusScope(contain: true).Font(Design.Sans)
                    .OnKeyDown(e =>
                    {
                        if (e.Key == Key.Escape) { e.Handled = true; Close(); }
                        if (e.Key == Key.ArrowDown || e.Key == Key.ArrowUp) { e.Handled = true; host.MoveFocus(e.Key == Key.ArrowUp); }
                    });
                host.ShowOverlay(layer, modal: true);
                onClose = ownerScope.CancellationToken.Register(() => host.AppWindow.Post(Close));
                trigger.Border(1, Design.Blue);
                (active ?? first ?? layer).Focus();
            });
        }
        return trigger;
    }

    // GPUI keeps a select menu's natural line widths and snaps its origin inside
    // the owning window. On a phone the portion past the trailing edge is clipped.
    private sealed class HarnessMenuPlacement : Layout
    {
        private readonly Node anchor;

        internal HarnessMenuPlacement(Node outside, Node menu, Node trigger)
        {
            anchor = trigger;
            AddChild(outside);
            AddChild(menu);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            float width = constraints.MaxWidth, height = constraints.MaxHeight;
            children[0].Measure(Constraints.Tight(new Size(width, height)));
            children[0].Place(0, 0);
            var size = children[1].Measure(new Constraints(320, float.PositiveInfinity, 0, Math.Max(1, height - 16)));
            var trigger = anchor.BoundsInWindow;
            children[1].Place(Math.Clamp(trigger.X, 8, Math.Max(8, width - size.Width - 8)),
                Math.Clamp(trigger.Bottom + 4, 8, Math.Max(8, height - size.Height - 8)));
            return new Size(width, height);
        }
    }
}
