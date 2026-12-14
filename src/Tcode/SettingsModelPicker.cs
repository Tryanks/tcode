using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node SettingsModelPicker(string placeholder, Func<JsonNode?> selected, Action<SettingsModel> choose,
        Func<SettingsModel, bool>? taken = null)
    {
        bool adding = taken != null;
        var current = new Signal<string>(CollaborationProfile(selected()) ?? "");
        Node? trigger = null;

        bool Allowed(string profile, string model)
        {
            if (!adding || ReadSetting("control.agents") is not { } scope || Field(scope, "type") == "every") return true;
            var grant = Entries(scope["content"]).FirstOrDefault(item => Field(item, "profile_id") == profile);
            var models = grant?["models"];
            return Field(models, "type") == "every" || Entries(models?["content"]).Any(id => id.ToString() == model);
        }

        Node Glyph(string kind, string profile)
        {
            var icon = Design.Icon(HarnessMark(kind), 16);
            uint color = AccountColor(kind, profile, Settings?["profiles"]?[profile], profile == BuiltinProfile(kind));
            if (color != 0) icon.Foreground(Color.Hex(color));
            return icon;
        }

        Node Catalogue(Action<bool> close)
        {
            _ = SettingsRevision;
            _ = Revision;
            var profiles = ControlProfiles().Where(profile => !profile.Acp &&
                (!adding || profile.Items.Any(item => Allowed(profile.Id, item.Id)))).ToArray();
            if (profiles.Length == 0)
                return Text(L(adding ? "model_picker.none_startable" : "model_picker.no_models")).Wrap().Padding(12);
            var active = profiles.FirstOrDefault(profile => profile.Id == current.Value) ?? profiles[0];
            var tabs = Row().Gap(2).Padding(2).CornerRadius(8).Background(Design.Secondary);
            foreach (var profile in profiles)
            {
                var tab = Row(Glyph(profile.Kind, profile.Id), Text(profile.Title).MaxLines(1).FontSize(14).MinWidth(0))
                    .Gap(6).Padding(12, 0).Height(28).AlignItems(Align.Center).Justify(Justify.Center).CornerRadius(6)
                    .AccessibleName(profile.Title).Focusable().Clickable(() => current.Value = profile.Id);
                if (profile == active) tab.Background(Design.Popover);
                tabs.Add(tab);
            }
            var content = Column(ScrollView(tabs, ScrollAxes.Horizontal).Height(32)).AlignItems(Align.Stretch);
            var auth = Providers?["provider_snapshots"]?[active.Id]?["auth"];
            if (Field(auth, "status").Equals("Authenticated", StringComparison.OrdinalIgnoreCase) && Field(auth, "email").Trim() is { Length: > 0 } email)
            {
                string label = Field(auth, "label").Trim();
                content.Add(Text(MaskAccountEmail(email) + (label.Length == 0 ? "" : " · " + label))
                    .FontSize(12).Color(Design.Muted).Padding(8, 4));
            }
            var rows = Column().AlignItems(Align.Stretch).Gap(2).Padding(4);
            foreach (var item in active.Items)
            {
                var model = new SettingsModel(active.Id, active.Kind, item.Id, item.Label, null);
                if (!Allowed(active.Id, item.Id) || taken?.Invoke(model) == true) continue;
                var row = Row(Glyph(active.Kind, active.Id), Column(Text(item.Label).FontSize(14).MaxLines(1),
                    Text(item.Id).Font(Design.Mono).FontSize(12).Color(Design.Muted).MaxLines(1)).Grow().MinWidth(0))
                    .AlignItems(Align.Center).Padding(8, 2).Gap(8).CornerRadius(8).Hover(s => s.Background(Design.Hover))
                    .Role(SemanticRole.MenuItem).AccessibleName(item.Label).Focusable().Clickable(() =>
                    {
                        if (taken?.Invoke(model) == true || !Allowed(model.Profile, model.Id)) return;
                        choose(model);
                        if (!adding) close(true);
                    });
                if (adding) row.Add(Design.Icon("plus", 14).Foreground(Design.Muted));
                else if (SameCollaborationModel(selected(), model.ModelRef())) row.Add(Design.Icon("check", 16));
                rows.Add(row);
            }
            if (rows.Children.IsEmpty)
            {
                string error = active.Id == BuiltinProfile(active.Kind) ? Field(Providers?["model_errors"], active.Kind) : "";
                string message = error.Length > 0 ? L("model_picker.models_unlisted").Replace("%{error}", error)
                    : L(adding ? "model_picker.all_added" : "model_picker.no_models");
                rows.Add(Text(message).FontSize(14).Wrap().Padding(12).Color(Design.Muted));
            }
            content.Add(SettingsDivider());
            content.Add(ScrollView(rows).Height(Math.Clamp(window.Size.Height - 150, 40, 300)));
            if (adding) content.Add(Text(L("model_picker.startable_only")).FontSize(12).Wrap().Padding(8, 6).Color(Design.Muted));
            return content;
        }

        void Open() => _ = SettingsDialog(placeholder, close => Dynamic(() => Catalogue(close)),
            closeButton: false, anchor: trigger!.BoundsInWindow, popoverWidth: 400,
            popoverHeading: false, alignPopoverRight: adding);
        if (adding)
            trigger = Design.IconButton("plus", placeholder, Open, 12, 20).Border(1, Design.Border).CornerRadius(10);
        else
            trigger = Row(Dynamic(() =>
            {
                var value = selected();
                var model = AvailableModels().FirstOrDefault(m => SameCollaborationModel(m.ModelRef(), value));
                var row = Row().Gap(8).AlignItems(Align.Center).Width(230);
                if (model != null) row.Add(Glyph(model.Provider, model.Profile));
                row.Add(Text(model?.Name ?? (string?)value?["model"] ?? placeholder).FontSize(14).Grow().MaxLines(1));
                row.Add(Design.Icon("chevron-down", 14).Foreground(Design.Muted));
                return row;
            }).Grow()).Width(252).Height(32).Padding(10, 0).AlignItems(Align.Center).AlignSelf(Align.Start)
                .Border(1, Design.Border).CornerRadius(8).Hover(s => s.Background(Design.Hover))
                .Focused(s => s.Border(1, Design.Blue).Background(Design.Hover))
                .Role(SemanticRole.Button).AccessibleName(placeholder).Focusable().Clickable(Open);
        return trigger;
    }
}
