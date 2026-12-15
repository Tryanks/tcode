using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private (string Label, string Description) PermissionText(string id, JsonNode choice)
    {
        if (choice["summary"] is not { } summary)
            return (locale.OptionName(Field(choice, "label")), locale.FromEnglish("permission.values." + id + "." + Field(choice, "value"), Field(choice, "description")));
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
        var state = ActiveOption(id);
        string Label() => locale.FromEnglish("permission.controls." + id, Field(descriptor, "label"));
        string label = Label();
        var selected = Elements(descriptor["options"]).FirstOrDefault(row => JsonNode.DeepEquals(row["value"], state.Shown));
        Node? chip = null;
        chip = ChatAction("lock", selected == null ? label : PermissionText(id, selected).Label,
            () => OpenConversationPermissions(chip!, id, Label), chevron: true, secondary: true, chip: true)
            .MaxWidth(148).AccessibleName(label).ToolTip(label).TestId("composer-permissions");
        return chip;
    }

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

    private void OpenConversationPermissions(Node anchor, string id, Func<string> label)
    {
        if (!ComposerEditable) return;
        string session = SessionId;
        OpenConversationPopover(anchor, label, "permission-options", close => Dynamic(() =>
        {
            var state = ActiveOption(id);
            var descriptor = Elements(SessionStatus?["provider_option_descriptors"])
                .FirstOrDefault(option => Field(option, "id") == id && Field(option, "role") == "permission");
            if (descriptor == null || !ComposerEditable)
            {
                window.Post(close);
                return Spacer();
            }
            return PermissionRows(descriptor, state.Running, state.Pending, session, close);
        }), 290);
    }

    private Node PermissionRows(JsonNode descriptor, JsonNode? current, JsonNode? pending, string session, Action close)
    {
        string id = Field(descriptor, "id");
        bool compact = Design.Compact;
        var options = Elements(descriptor["options"]).ToArray();
        var list = Column().AlignItems(Align.Stretch).Padding(4).Gap(2);
        var rows = new List<Node>();
        Node? active = null;
        foreach (var choice in options)
        {
            var value = choice["value"];
            var (name, description) = PermissionText(id, choice);
            string reason = locale.FromEnglish("permission.unavailable", Field(choice, "unavailable"));
            if (reason.Length == 0 && !AllowedPermission(Scope, choice)) reason = L("space_policy.permission_unavailable");
            bool effective = JsonNode.DeepEquals(current, value);
            var title = Wrap(Text(name).FontSize(compact ? 16 : 14).Color(Design.Ink)).AlignItems(Align.Center).Gap(6);
            if (JsonNode.DeepEquals(value, descriptor["recommended"])) title.Add(Text(L("permission.recommended")).FontSize(12).Color(Design.Muted));
            if (effective) title.Add(Design.Icon("check", 14).Foreground(Design.Blue));
            if (JsonNode.DeepEquals(value, pending)) title.Add(Text(L("permission.pending")).FontSize(12).Color(Design.Muted));
            var row = Column(title).AlignItems(Align.Stretch).MinHeight(compact ? 44 : 30).Gap(2).Padding(8, 5, 8, 5).CornerRadius(6)
                .AccessibleName(string.Join(" ", new[]{ name, description, reason }.Where(s => s.Length != 0)))
                .Role(SemanticRole.MenuItem).Semantics(s => s.Selected(effective));
            if (description.Length > 0) row.Add(Text(description).FontSize(compact ? 14 : 12).Color(Design.Muted).Wrap());
            if (reason.Length > 0) row.Add(Text(reason).FontSize(compact ? 14 : 12).Color(Design.Muted).Wrap());
            if (effective) row.Background(Design.Active);
            if (reason.Length != 0) row.Enabled(false).Opacity(.55f);
            else
            {
                void Choose()
                {
                    close();
                    if (session == SessionId)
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
            Note(L(current == null ? "composer.option_unknown" : "composer.option_sent").Replace("%{harness}", HarnessName(SessionStatus)));
        if (apply is "restart" or "next_turn") Note(L("permission." + apply));
        if (!compact && (active ?? rows.FirstOrDefault()) is { } selected)
            window.Post(() => { if (selected.IsMounted) selected.Focus(); });
        return body.Role(SemanticRole.Menu).OnKeyDown(e =>
        {
            if (e.Key != Key.ArrowDown && e.Key != Key.ArrowUp || rows.Count == 0) return;
            int index = rows.FindIndex(row => row == window.FocusedNode);
            int next = (index + (e.Key == Key.ArrowDown ? 1 : -1) + rows.Count) % rows.Count;
            rows[next].Focus();
            e.Handled = true;
        });
    }
}
