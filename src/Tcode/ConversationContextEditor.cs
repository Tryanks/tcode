using System.Globalization;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    internal static ulong? ParseContextTokens(JsonNode? value)
    {
        if (value is not JsonValue scalar) return null;
        if (!scalar.TryGetValue<string>(out var text))
            return ulong.TryParse(scalar.ToJsonString(), NumberStyles.None, CultureInfo.InvariantCulture, out var number) ? number : null;
        text = text.Trim().ToLowerInvariant();
        char suffix = text.Length > 0 ? text[^1] : '\0';
        bool unit = suffix is 'k' or 'm';
        if (!ulong.TryParse(unit ? text[..^1] : text, NumberStyles.AllowLeadingSign, CultureInfo.InvariantCulture, out ulong whole)) return null;
        ulong scale = suffix == 'm' ? 1_000_000UL : suffix == 'k' || whole < 1000 ? 1000UL : 1UL;
        return whole <= ulong.MaxValue / scale ? whole * scale : null;
    }

    private static string ContextPreset(ulong value) => value >= 1_000_000 && value % 1_000_000 == 0
        ? (value / 1_000_000).ToString(CultureInfo.InvariantCulture) + "M"
        : (value / 1_000).ToString(CultureInfo.InvariantCulture) + "k";

    private Task<bool> EditContextWindow(string session, JsonNode descriptor)
    {
        string title = L("composer.context_window_title"), id = Field(descriptor, "id");
        var choices = Elements(descriptor["options"]).ToArray();
        ulong? min = (ulong?)descriptor["minimum"], max = choices.Select(option => ParseContextTokens(option["value"])).Max();
        string Range(bool invalid)
        {
            string key = invalid ? "composer.context_window_invalid" : "composer.context_window_custom_placeholder";
            if (!min.HasValue || !max.HasValue) key += min.HasValue ? "_open" : max.HasValue ? "_up_to" : "_any";
            return L(key).Replace("%{min}", min.HasValue ? ContextPreset(min.Value) : "")
                .Replace("%{max}", max.HasValue ? ContextPreset(max.Value) : "");
        }
        var custom = new Signal<string>("");
        var invalid = new Signal<bool>(false);
        return SettingsDialog(title, done =>
        {
            void Set(JsonNode? value)
            {
                if (session == SessionId && !ViewOnly && !Flag(SessionStatus, "conversation_read_only") && Field(WindowDescriptor, "id") == id)
                    SetProviderOption(id, value);
                done(true);
            }
            void Apply()
            {
                if (ParseContextTokens(JsonValue.Create(custom.Value)) is ulong tokens && !(tokens < min || tokens > max))
                    Set(JsonValue.Create(tokens));
                else invalid.Value = true;
            }
            var field = CollaborationField(TextField(() => custom.Value, v => { custom.Value = v; invalid.Value = false; }), 1, 1)
                .ClearButton(false).Placeholder(Range(false)).AccessibleName(L("composer.context_window_custom"))
                .TestId("context-custom-input").OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; Apply(); } });
            var list = Dynamic(() =>
            {
                _ = ConversationControlsRevision;
                JsonNode? Selection(string key) => Elements(SessionStatus?[key]).FirstOrDefault(option => Field(option, "id") == id)?["value"];
                var running = Selection("provider_option_selections");
                var pending = Selection("provider_option_requested_selections");
                if (JsonNode.DeepEquals(running, pending)) pending = null;
                string pendingLabel = L("permission.pending");
                bool Matches(JsonNode? value, JsonNode? option) => value != null && (JsonNode.DeepEquals(value, option) ||
                    ParseContextTokens(option) is ulong tokens && ParseContextTokens(value) == tokens);
                bool Custom(JsonNode? value) => ParseContextTokens(value) is ulong && !choices.Any(choice => Matches(value, choice["value"]));
                Node RowOption(string label, bool selected, Action choose)
                {
                    var row = Row(Text(label).FontSize(Design.Compact ? 16 : 14).Grow()).Padding(8, 4).MinHeight(Design.Compact ? 44 : 28)
                        .AlignItems(Align.Center).CornerRadius(8).Hover(s => s.Background(Design.Hover)).Focusable()
                        .Role(SemanticRole.ListBoxOption).AccessibleName(label).Semantics(s => s.Selected(selected)).Clickable(choose);
                    if (selected) row.Add(Design.Icon("check", 16).Foreground(Design.Blue));
                    return row;
                }
                var rows = Column().AlignItems(Align.Stretch).Gap(2).Role(SemanticRole.ListBox).AccessibleName(title);
                if (Elements(SessionStatus?["provider_option_unconfirmed"]).Any(s => s.ToString() == id))
                    rows.Add(Text(L(running == null ? "composer.option_unknown" : "composer.option_sent")
                        .Replace("%{harness}", ProviderTitle(Field(SessionStatus, "provider")))).FontSize(12).Color(Design.Muted).Wrap().Padding(8, 0, 8, 4));
                foreach (var choice in choices)
                {
                    var value = choice["value"];
                    string text = Field(choice, "label");
                    if (JsonNode.DeepEquals(value, descriptor["default_value"])) text += L("composer.option_default");
                    if (Matches(pending, value)) text += " · " + pendingLabel;
                    rows.Add(RowOption(text, Matches(running, value), () => Set(value)));
                }
                string customLabel = L("composer.context_window_custom");
                if (Custom(running)) customLabel += " (" + ContextPreset(ParseContextTokens(running)!.Value) + ")";
                if (Custom(pending)) customLabel += " · " + ContextPreset(ParseContextTokens(pending)!.Value) + " " + pendingLabel;
                rows.Add(RowOption(customLabel, Custom(running), () => field.Focus()));
                return rows;
            });
            var error = Show(() => invalid.Value, () => Text(Range(true)).FontSize(Design.Compact ? 14 : 12).Color(Design.Danger).Wrap());
            var buttons = Row(SubtleButton(L("composer.cancel"), () => done(false)), AccentButton(L("composer.context_window_apply"), Apply))
                .Justify(Justify.End).Gap(8);
            return Column(ScrollView(Column(list, Column(field, error).Gap(4).Padding(8, 4, 8, 0).AlignItems(Align.Stretch))
                    .AlignItems(Align.Stretch).Gap(2)).MaxHeight(Math.Max(48, window.Size.Height - 190)), buttons)
                .AlignItems(Align.Stretch).Gap(16);
        }, compactSheet: true);
    }
}
