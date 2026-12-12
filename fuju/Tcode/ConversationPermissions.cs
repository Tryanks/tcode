using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private static readonly Lazy<Locale> PermissionSource = new(() => new Locale("en"));

    private string PermissionTranslation(string key, string source)
    {
        if (source.Length == 0) return source;
        if (PermissionSource.Value.Get(key) == source) return L(key);
        for (int variant = 1; ; variant++)
        {
            string candidate = key + "." + variant, english = PermissionSource.Value.Get(candidate);
            if (english == candidate) return source;
            if (english == source) return L(candidate);
        }
    }

    private (string Label, string Description) PermissionText(string id, JsonNode choice)
    {
        if (choice["summary"] is not { } summary)
            return (Field(choice, "label"), PermissionTranslation("permission.values." + id + "." + Field(choice, "value"), Field(choice, "description")));
        string profile = Field(summary, "profile");
        string description = L(profile.Length > 0 ? "permission.current.profile" : "permission.current.summary").Replace("%{profile}", profile);
        foreach (var field in new[] { "sandbox", "approval", "reviewer" })
        {
            string key = "permission.current." + field + "." + Field(summary, field);
            string text = L(key);
            description = description.Replace("%{" + field + "}", text == key ? L("permission.current." + field + ".unspecified") : text);
        }
        return (profile.Length > 0 ? profile : L("permission.current.label"), description);
    }

    private Node PermissionChip(JsonNode descriptor)
    {
        string id = Field(descriptor, "id");
        JsonNode? Selection(string list) => Elements(SessionStatus?[list]).FirstOrDefault(s => Field(s, "id") == id)?["value"];
        var current = Selection("provider_option_selections");
        var pending = Selection("provider_option_requested_selections");
        if (JsonNode.DeepEquals(pending, current)) pending = null;
        string label = PermissionTranslation("permission.controls." + id, Field(descriptor, "label"));
        var selected = Elements(descriptor["options"]).FirstOrDefault(row => JsonNode.DeepEquals(row["value"], pending ?? current));
        Node? chip = null;
        chip = ChatAction("lock", selected == null ? label : PermissionText(id, selected).Label,
            () => OpenConversationPermissions(chip!, descriptor, current, pending, label), chevron: true, secondary: true, chip: true)
            .MaxWidth(148).AccessibleName(label).ToolTip(label).TestId("composer-permissions");
        return chip;
    }

    // Size the menu from its localized rows so wrapped descriptions stay immediately above the chip.
    private sealed class ComposerPopoverPlacement : Layout
    {
        private readonly Rect anchor;

        private readonly float preferredWidth;
        private readonly bool below;
        private readonly bool rightAligned;
        private readonly float offset;

        internal ComposerPopoverPlacement(Node dismiss, Node menu, Rect anchor, float preferredWidth, bool below = false, bool rightAligned = false, float offset = 4)
        {
            this.anchor = anchor;
            this.preferredWidth = preferredWidth;
            this.below = below;
            this.rightAligned = rightAligned;
            this.offset = offset;
            AddChild(dismiss);
            AddChild(menu);
        }

        protected override Size Arrange(LayoutChildren children, Constraints constraints)
        {
            float width = constraints.MaxWidth, height = constraints.MaxHeight;
            children[0].Measure(Constraints.Tight(new Size(width, height)));
            children[0].Place(0, 0);
            float menuWidth = Math.Min(preferredWidth, Math.Max(1, width - 16));
            var size = children[1].Measure(new Constraints(menuWidth, menuWidth, 0, Math.Max(1, height - 16)));
            float left = Math.Clamp(rightAligned ? anchor.Right - menuWidth : anchor.X, 8, Math.Max(8, width - menuWidth - 8));
            float top = below && anchor.Bottom + offset + size.Height <= height - 8 ? anchor.Bottom + offset : anchor.Y - size.Height - offset;
            children[1].Place(left, Math.Clamp(top, 8, Math.Max(8, height - size.Height - 8)));
            return new Size(width, height);
        }
    }

    private void OpenConversationPermissions(Node anchor, JsonNode descriptor, JsonNode? current, JsonNode? pending, string label)
    {
        if (WindowHost is not { } host || ViewOnly || Flag(SessionStatus, "conversation_read_only") || conversationScope is not { IsDisposed: false }) return;
        var lifetime = new Fuju.Scope(conversationScope, this);
        lifetime.Run(() => BuildPermissionMenu(host, lifetime, anchor, descriptor, current, pending, label));
    }

    private void BuildPermissionMenu(WindowHost host, Fuju.Scope lifetime, Node anchor, JsonNode descriptor, JsonNode? current, JsonNode? pending, string label)
    {
        string session = SessionId, id = Field(descriptor, "id");
        Node? layer = null;
        CancellationTokenRegistration cancelled = default;
        void Close()
        {
            if (layer == null) return;
            host.RemoveOverlay(layer);
            layer = null;
            cancelled.Dispose();
            lifetime.Dispose();
        }
        var options = Elements(descriptor["options"]).ToArray();
        var list = Column().AlignItems(Align.Stretch).Padding(4).Gap(2);
        var rows = new List<Node>();
        Node? active = null;
        foreach (var choice in options)
        {
            var value = choice["value"];
            var (name, description) = PermissionText(id, choice);
            string reason = PermissionTranslation("permission.unavailable", Field(choice, "unavailable"));
            if (reason.Length == 0 && !AllowedProviderChoice(choice)) reason = L("space_policy.permission_unavailable");
            bool effective = JsonNode.DeepEquals(current, value);
            var title = Wrap(Text(name).FontSize(14).Color(Design.Ink)).AlignItems(Align.Center).Gap(6);
            if (JsonNode.DeepEquals(value, descriptor["recommended"])) title.Add(Text(L("permission.recommended")).FontSize(12).Color(Design.Muted));
            if (effective) title.Add(Design.Icon("check", 14).Foreground(Design.Blue));
            if (JsonNode.DeepEquals(value, pending)) title.Add(Text(L("permission.pending")).FontSize(12).Color(Design.Muted));
            var row = Column(title).AlignItems(Align.Stretch).Gap(2).Padding(8, 5, 8, 5).CornerRadius(6)
                .AccessibleName(string.Join(" ", new[]{ name, description, reason }.Where(s => s.Length != 0)))
                .Role(SemanticRole.MenuItem).Semantics(s => s.Selected(effective));
            if (description.Length > 0) row.Add(Text(description).FontSize(12).Color(Design.Muted).Wrap());
            if (reason.Length > 0) row.Add(Text(reason).FontSize(12).Color(Design.Muted).Wrap());
            if (effective) row.Background(Design.Active);
            if (reason.Length != 0) row.Enabled(false).Opacity(.55f);
            else
            {
                void Choose()
                {
                    Close();
                    if (session == SessionId && !ViewOnly && !Flag(SessionStatus, "conversation_read_only") && AllowedProviderChoice(choice))
                        SetProviderOption(id, value);
                }
                row.Focusable().Hover(s => s.Background(Design.Hover)).Clickable(Choose);
                rows.Add(row);
                if (effective) active = row;
            }
            list.Add(row);
        }
        var body = Column(list).AlignItems(Align.Stretch);
        void Note(string message)
        {
            body.Add(Stack().Height(1).Background(Design.Border));
            body.Add(Text(message).FontSize(12).Color(Design.Muted).Wrap().Padding(12, 6, 12, 6));
        }
        string Timing(JsonNode? value) => Field(options.FirstOrDefault(o => JsonNode.DeepEquals(o["value"], value)), "apply") is { Length: > 0 } timing
            ? timing : Field(descriptor, "apply");
        string apply = pending != null && Timing(current) == "restart" ? "restart" : Timing(pending ?? current);
        if (Elements(SessionStatus?["provider_option_unconfirmed"]).Any(s => s.ToString() == id))
            Note(L(current == null ? "composer.option_unknown" : "composer.option_sent").Replace("%{harness}", Field(SessionStatus, "provider")));
        if (apply is "restart" or "next_turn") Note(L("permission." + apply));
        float max = Math.Max(1, window.Size.Height - 16);
        var menu = Column(ScrollView(body).MaxHeight(max)).AlignItems(Align.Stretch).Background(Design.Popover).Border(1, Design.Border)
            .CornerRadius(12).Elevation(ThemeElevation.Popup).Clip().Role(SemanticRole.Menu).AccessibleName(label).TestId("permission-options");
        var dismiss = Stack().Background(Fuju.Color.Transparent).OnPointerPressed(e => { e.Handled = true; Close(); });
        layer = new ComposerPopoverPlacement(dismiss, menu, anchor.BoundsInWindow, 290).FocusScope(contain: true).Font(Design.Sans)
            .OnKeyDown(e =>
            {
                if (e.Key == Key.Escape) { e.Handled = true; Close(); }
                if ((e.Key == Key.ArrowDown || e.Key == Key.ArrowUp) && rows.Count > 0) { e.Handled = true; host.MoveFocus(e.Key == Key.ArrowUp); }
            });
        host.ShowOverlay(layer, modal: true);
        cancelled = Unmounted.Register(() => host.AppWindow.Post(Close));
        (active ?? rows.FirstOrDefault() ?? layer).Focus();
    }
}
