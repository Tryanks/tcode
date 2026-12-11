using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private Node GroupSettings() => DataSettings(() =>
    {
        if (!CanManageHosting || Hosting == null)
            return [SettingGroup("group.section", SettingFootnote(L("remote.hosting_off")).Padding(12))];
        if (Hosting["group"] is not { } group) return [GroupSetupSettings()];
        string name = Field(group, "name");
        var machines = Entries(group["machines"]).ToList();
        int count = machines.Count;
        string summary = L(count == 1 ? "group.summary.machine_one" : "group.summary.machines").Replace("%{count}", count.ToString());
        string access = Field(group, "device_access");
        string[] choices = ["none", "view", "operate"];
        async Task SetAccess(string next)
        {
            if (next == access) return;
            if (Array.IndexOf(choices, next) < Array.IndexOf(choices, access))
            {
                string key = "machines.access.confirm_" + next;
                if (!await SettingsAlert(L(key + "_title"), L(key), "machines.access." + next, danger: true)) return;
            }
            await ChangeHosting("set_device_access", next, "group");
        }
        Node Accept(string key)
        {
            bool operate = access == "operate";
            var labels = Column(SettingsBodyText(L("group." + key + ".title")).Wrap(),
                SettingsDetailText(L(operate ? "group." + key + ".description" : "machines.access.follows"))).AlignItems(Align.Stretch).Gap(2).Grow();
            return Row(labels, SettingToggle("group." + key + ".title", () => (bool?)group[key] == true,
                    value => _ = ChangeHosting("set_" + key, value, "group")).Enabled(() => operate))
                .AlignItems(Align.Center).Gap(12).Padding(12, 10);
        }
        var entries = choices.Reverse().Select(value => RadioMenuFlyoutItem(L("machines.access." + value),
            () => access == value, () => _ = SetAccess(value))).ToArray();
        var accessRow = Row(Column(SettingsBodyText(L("machines.access.title")).Wrap(),
                    SettingsDetailText(L("machines.access." + access + "_description"))).AlignItems(Align.Stretch).Gap(2).Grow(),
                DropDownButton(L("machines.access." + access), entries).AccessibleName(L("machines.access.title")))
            .AlignItems(Align.Center).Gap(12).Padding(12, 10);
        var header = SettingGroup("group.section", Row(SettingsBodyText(name).Grow(), SettingsDetailText(summary)).AlignItems(Align.Center).Gap(8).Padding(12, 10),
            SettingsDivider(), Accept("accept_threads"), SettingsDivider(), Accept("accept_projects"), SettingsDivider(), accessRow);
        var body = Column(Column(header, HostingFootnote("group.detail_note", "machine-groups")).AlignItems(Align.Stretch)).AlignItems(Align.Stretch).Gap(24);
        var machineRows = new List<Node>();
        foreach (var machine in machines)
        {
            if (machineRows.Count > 0) machineRows.Add(SettingsDivider());
            string id = Field(machine, "id"), machineName = Field(machine, "name");
            string? label = (string?)machine["label"];
            string title = label ?? machineName;
            bool local = (bool?)machine["this_machine"] == true;
            var titles = Column(SettingsBodyText(title).Wrap()).AlignItems(Align.Stretch).Gap(2).Grow();
            if (label != null) titles.Add(SettingsDetailText(L("machines.label.machine_name").Replace("%{name}", machineName)));
            if (!local)
            {
                string accepts = ((bool?)machine["accepts_threads"], (bool?)machine["accepts_projects"]) switch
                {
                    (true, true) => "both", (true, false) => "threads",
                    (false, true) => "projects", (false, false) => "neither", _ => "unknown"
                };
                titles.Add(SettingsDetailText(L("group.machines.accepts." + accepts)));
            }
            var row = Row(titles).AlignItems(Align.Center).Gap(8).Padding(12, 10);
            if (local) row.Add(SettingsDetailText(L("group.machines.this")));
            row.Add(HostingActionButton("machines.label.rename", () => _ = RenameGroupMachine(id, machineName, label)));
            if (!local) row.Add(BrowserAccessButton(L("group.machines.remove"), async () =>
            {
                if (await SettingsAlert(L("group.machines.remove_title").Replace("%{name}", title),
                    L("group.machines.remove_description"), "group.machines.remove", danger: true))
                    await ChangeHosting("remove_machine", id, "group");
            }, danger: true));
            machineRows.Add(row);
        }
        body.Add(SettingGroup("group.machines.section", machineRows.ToArray()));
        var declined = new List<Node>();
        foreach (var device in Entries(group["declined"]))
        {
            if (declined.Count > 0) declined.Add(SettingsDivider());
            string title = Field(device, "name"), platform = Field(device, "platform");
            declined.Add(Row(SettingsBodyText(platform.Length == 0 ? title : $"{title} · {platform}").Wrap().Grow(),
                HostingActionButton("group.declined.admit", () => _ = ChangeHosting("admit", Field(device, "id"), "group"), outline: true))
                .AlignItems(Align.Center).Gap(8).Padding(12, 10));
        }
        if (declined.Count > 0) body.Add(Column(SettingGroup("group.declined.section", declined.ToArray()),
            SettingFootnote(L("group.declined.description"))).AlignItems(Align.Stretch));
        var leave = Row(SettingsBodyText(L("group.leave")).Color(Design.Danger)).Padding(12, 10).Focusable()
            .Role(SemanticRole.Button).AccessibleName(L("group.leave")).Hover(style => style.Background(Design.Hover)).Clickable(async () =>
            {
                if (await SettingsAlert(L("group.leave_title").Replace("%{name}", name), L("group.leave_description"), "group.leave", danger: true))
                    await ChangeHosting("leave", group: "group");
            });
        body.Add(SettingsCard(leave));
        return [body];
    });

    private async Task RenameGroupMachine(string id, string machineName, string? current)
    {
        string label = current ?? "";
        string title = L("machines.label.title").Replace("%{name}", current ?? machineName);
        if (!await SettingsDialog(title, done =>
        {
            var input = CollaborationField(TextField(label).OnTextChanged(value => label = value), 1, 1)
                .Placeholder(machineName).AccessibleName(title).OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; done(true); } });
            window.Post(() => input.Focus());
            return Column(input, SettingsDetailText(L("machines.label.note")),
                Row(AlertButton(L("settings.cancel"), () => done(false)), AlertButton(L("machines.label.save"), () => done(true), primary: true))
                    .Justify(Justify.End).Gap(8)).AlignItems(Align.Stretch).Gap(12);
        })) return;
        await ChangeHosting("set_label", new JsonObject { ["machine"] = id, ["label"] = OptionalValue(label.Trim()) }, "group");
    }
}
