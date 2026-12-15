using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private enum HostingForm { CreateSpace, CreateGroup, JoinGroup }

    private Node HostingActionButton(string key, Action action, string? icon = null, bool outline = false,
        bool danger = false, bool primary = false)
    {
        string label = L(key);
        var tone = window.Theme.Get(Design.Danger);
        var ink = danger ? tone : primary ? Color.White : window.Theme.Get(Design.Ink);
        var button = Row().AlignItems(Align.Center).Justify(Justify.Center).Gap(8)
            .Padding(10, 0).Height(32).CornerRadius(10).Role(SemanticRole.Button).AccessibleName(label).Focusable();
        if (icon != null) button.Add(Design.Icon(icon, 16).Foreground(ink));
        button.Add(Text(label).FontSize(16).Color(ink));
        if (danger) button.Background(tone.WithAlpha(.2f)).Hover(style => style.Background(tone.WithAlpha(.3f)));
        else if (primary) button.Background(Design.Blue);
        else button.Hover(style => style.Background(Design.Hover));
        if (outline) button.Border(1, Design.Border);
        return button.Clickable(() =>
        {
            if (conversationScope is { IsDisposed: false } owner) owner.Run(action);
        });
    }

    private Node HostingFootnote(string key, string anchor) =>
        Column(SettingsDetailText(L(key)), Row(Design.Icon("external-link", 12).Foreground(Design.Blue),
                Text(L("remote.learn_more")).FontSize(12).LineHeight(16).Color(Design.Blue))
            .AlignItems(Align.Center).Gap(4).Role(SemanticRole.Link).AccessibleName(L("remote.learn_more"))
            .Focusable().Clickable(() => _ = OpenExternal("https://github.com/Tryanks/tcode/blob/main/docs/remote.md#" + anchor)))
        .AlignItems(Align.Start).Gap(4).Padding(12, 4, 12, 0);

    private Node HostingWarning(Node content)
    {
        var tone = window.Theme.Get(Design.WarningFill);
        return Column(content).AlignItems(Align.Stretch).Padding(12, 10).CornerRadius(10)
            .Background(tone.WithAlpha(.12f)).Border(1, tone.WithAlpha(.22f));
    }

    private Node GroupSetupSettings() => Column(
        HostingWarning(Row(Design.Icon("triangle-alert", 16).Foreground(Design.Warning),
            SettingsBodyText(L("group.risk")).Wrap().Grow()).AlignItems(Align.Center).Gap(8)),
        Column(SettingGroup("group.section", Wrap(
                HostingActionButton("group.create.action", () => _ = OpenHostingForm(HostingForm.CreateGroup), "plus", outline: true),
                HostingActionButton("group.join.action", () => _ = OpenHostingForm(HostingForm.JoinGroup), outline: true))
            .Gap(8).Padding(12, 10)), HostingFootnote("group.intro", "machine-groups")).AlignItems(Align.Stretch))
        .AlignItems(Align.Stretch).Gap(24);

    private Node BroughtDevices()
    {
        var labels = Entries(Hosting?["devices"]).Where(device =>
            Field(device["access"], "type") == "full" && Field(device, "id") is { Length: 64 } id && id.All(char.IsAsciiHexDigit))
            .Select(device => Field(device, "platform") is { Length: > 0 } platform
                ? $"{Field(device, "name")} · {platform}" : Field(device, "name")).ToList();
        var list = Column(Text(L(labels.Count == 0 ? "group.brought.none" : "group.brought.title"))
            .FontSize(12).LineHeight(16).Color(Design.Warning).Wrap()).AlignItems(Align.Stretch).Gap(8);
        foreach (string name in labels) list.Add(SettingsBodyText($"• {name}").Wrap());
        return HostingWarning(list);
    }

    private async Task OpenHostingForm(HostingForm form, string? share = null)
    {
        bool space = form == HostingForm.CreateSpace, join = form == HostingForm.JoinGroup;
        string prefix = space ? "spaces.create." : join ? "group.join." : "group.create.";
        string action = L(prefix + (space ? "action" : "confirm"));
        string value = "", address = "";
        bool submitted = await SettingsDialog(L(prefix + (share == null ? "title" : "share_title")), done =>
        {
            void Submit()
            {
                if (value.Trim().Length == 0) return;
                if (join && !PairLinks.CanPair(value, requireGroup: true))
                {
                    _ = ShowWorkspaceNotice(L("group.join.not_a_group_link"));
                    return;
                }
                done(true);
            }
            TextEditorNode FieldEditor(string key, Action<string> change) =>
                CollaborationField(TextField().OnTextChanged(change), 1, 1).Placeholder(L(key)).AccessibleName(L(key))
                    .ClearButton(false).OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; Submit(); } });
            var first = FieldEditor(prefix + "placeholder", text => value = text);
            var body = Column().AlignItems(Align.Stretch).Gap(12);
            if (join) body.Add(SettingsDetailText(L("group.join.description")));
            body.Add(first);
            if (join)
            {
                body.Add(SettingsDetailText(L("group.join.address")));
                body.Add(FieldEditor("group.join.address_placeholder", text => address = text));
            }
            body.Add(space
                ? SettingsDetailText(L("spaces.create.disclosure").Replace("%{machine}",
                    OptionalValue((string?)Hosting?["host_name"] ?? "") ?? L("spaces.machine_unnamed")))
                : BroughtDevices());
            body.Add(Row(AlertButton(L("spaces.cancel"), () => done(false)), AlertButton(action, Submit, primary: true))
                .Justify(Justify.End).Gap(8));
            window.Post(() => first.Focus());
            return body;
        });
        if (!submitted) return;
        var fields = join ? new JsonObject { ["link"] = value.Trim(), ["address"] = OptionalValue(address) }
            : new JsonObject { ["name"] = value.Trim() };
        var command = SettingsTag(space ? "spaces" : "group", SettingsTag(join ? "join" : "create", fields));
        var client = connection;
        if (client == null) return;
        try
        {
            var result = await client.RequestAsync("query", "hosting", new JsonObject { ["action"] = command }, Unmounted).ConfigureAwait(false);
            var state = result?["content"];
            if (share != null && (string?)state?["created_space_id"] is { } created)
            {
                var add = SettingsTag("spaces", SettingsTag("set_projects", new JsonObject
                    { ["id"] = created, ["project_ids"] = new JsonArray(JsonValue.Create(share)) }));
                await client.RequestAsync("query", "hosting", new JsonObject { ["action"] = add }, Unmounted).ConfigureAwait(false);
            }
            window.Post(() =>
            {
                if (!Current(client)) return;
                if (space && (string?)state?["created_space_id"] is { } id)
                {
                    if (share == null) _ = OpenSpaceDetails(id, value.Trim());
                    else _ = OpenSharedLink(id, value.Trim(), share);
                }
                if (join && (string?)state?["group"]?["name"] is { } name)
                    _ = ShowWorkspaceNotice(L("group.join.joined").Replace("%{name}", name), success: true);
            });
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested || client.Closed) { }
        catch (Exception ex)
        {
            window.Post(() => { if (Current(client)) _ = ShowWorkspaceNotice(L(space ? "spaces.failed" : "group.failed").Replace("%{error}", ex.Message)); });
        }
    }
}
