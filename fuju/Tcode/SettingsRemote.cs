using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private async Task ChangeHosting(string action, JsonNode? value = null, string? group = null)
    {
        try
        {
            JsonObject tagged = SettingsTag(action, value);
            if (group != null) tagged = SettingsTag(group, tagged);
            await Query("hosting", new() { ["action"] = tagged });
        }
        catch (Exception ex) { Error = ex.Message; }
    }

    internal bool CanManageHosting => Hosting != null && (!IsLocalHost || (bool?)Settings?["remote_hosting_enabled"] == true);

    internal void OpenHostSearch() => OpenPalette();
    internal Func<Node>? MachinePicker { get; set; }
    internal Action? CloseMachinePicker { get; set; }

    internal void OpenRemoteSettings()
    {
        Page = "settings";
        SetSettingsSection("settings.remote");
    }

    internal Node HostInvitation(Action openSettings) => Dynamic(() =>
    {
        _ = SettingsRevision;
        string? invite = CanManageHosting && (bool?)Hosting?["enabled"] == true ? (string?)Hosting?["invite"] : null;
        if (!string.IsNullOrEmpty(invite))
            return InvitationRow(invite, L("hosts.invite.description"));
        return Row(Text(L(CanManageHosting ? "hosts.invite.pairing_off" : "hosts.invite.disabled")).FontSize(14).Wrap().Grow(),
            Button(L("hosts.invite.open_settings"), openSettings).FontSize(12)).AlignItems(Align.Center).Gap(8).Padding(12);
    });

    private Node RemoteSettings() => OperatingSystem.IsBrowser() ? BrowserRemoteSettings() : SettingGroup("remote.host.section",
        Show(() => IsLocalHost, () => SettingSwitch("remote.host.title", "remote_hosting_enabled", "remote_hosting_enabled")),
        DeviceField("remote.host_name.title", (string?)Settings?["remote_host_name"] ?? (string?)Hosting?["host_name"] ?? "",
                "", v => PatchSetting("remote_host_name", OptionalValue(v)), 240),
        DataSettings(() =>
        {
            var rows = new List<Node>();
            if (!CanManageHosting || Hosting == null) return rows;
            rows.Add(SettingRow("remote.pairing.title", SettingToggle("remote.pairing.title", () => (bool?)Hosting?["enabled"] ?? false,
                value => _ = ChangeHosting("set_enabled", value))));
            if ((bool?)Hosting["enabled"] == true)
            {
                rows.Add(Button(L("remote.invite.new"), async ct => await ChangeHosting("new_invitation")));
                if (Hosting["invite"] is { } link)
                    rows.Add(InvitationRow(link.ToString(), L("hosts.invite.description")));
            }
            rows.Add(Text(L("remote.devices.section")));
            foreach (var device in Entries(Hosting["devices"]))
            {
                string id = device["id"]!.ToString();
                string name = device["name"]?.ToString() ?? id;
                rows.Add(Row(Text(name).Grow(), Button(L("remote.devices.revoke"), async ct =>
                {
                    if (await Dialog.Show(L("remote.devices.revoke_title").Replace("%{name}", name),
                        L("remote.devices.revoke_description"), L("remote.devices.revoke"), close: L("settings.cancel")) ==
                        ContentDialogResult.Primary) await ChangeHosting("revoke_device", id);
                })).Gap(8));
            }
            return rows;
        })
    );

    private JsonArray TraverseSources() => ReadSetting("traverse.sources")?.DeepClone() as JsonArray ??
        new JsonArray(new JsonObject { ["kind"] = "official", ["enabled"] = true });

    private Node TraverseSettings()
    {
        var add = TextField().Placeholder(L("remote.traverse.url_placeholder")).AccessibleName(L("remote.traverse.add_title"));
        void Insert()
        {
            if (!Uri.TryCreate(add.Text.Trim(), UriKind.Absolute, out Uri? uri) || uri.Scheme is not ("https" or "http"))
            { Error = L("remote.traverse.invalid_url"); return; }
            var sources = TraverseSources();
            if (Entries(sources).Any(s => Uri.TryCreate((string?)s["url"], UriKind.Absolute, out var saved) && saved == uri))
            { Error = L("remote.traverse.duplicate"); return; }
            sources.Add((JsonNode)new JsonObject { ["kind"] = "custom", ["url"] = uri.AbsoluteUri, ["enabled"] = true });
            PatchSetting("traverse", new JsonObject { ["sources"] = sources });
        }
        return Column(SettingGroup("remote.traverse.section", DataSettings(() =>
            Entries(TraverseSources()).Select(source =>
            {
                string? url = (string?)source["url"];
                string title = url ?? L("remote.traverse.official");
                void Change(bool? enabled)
                {
                    var sources = TraverseSources();
                    if (Entries(sources).FirstOrDefault(s => (string?)s["url"] == url) is not { } entry) return;
                    if (enabled is bool on) entry["enabled"] = on; else sources.Remove(entry);
                    PatchSetting("traverse", new JsonObject { ["sources"] = sources });
                }
                var row = Row(Text(title).FontSize(14).Grow(), SettingToggle(title,
                    () => (bool?)source["enabled"] == true, on => Change(on))).AlignItems(Align.Center).Gap(8).Padding(12, 10);
                if (url != null) row.Add(Design.IconButton("trash", L("remote.traverse.remove"), () => Change(null)));
                return row;
            })),
            Row(Column(Text(L("remote.traverse.add_title")).FontSize(14),
                    Text(L("remote.traverse.url_description")).FontSize(12).Wrap().Color(Design.Muted)).Grow(),
                add.Width(210), Button(L("remote.traverse.add"), Insert).FontSize(12)).Padding(12).Gap(8).AlignItems(Align.Center)),
            SettingFootnote(L("remote.traverse.description"))).AlignItems(Align.Stretch).Gap(8);
    }

    private Node GroupSettings() => DataSettings(() =>
    {
        var rows = new List<Node>();
        if (!CanManageHosting || Hosting == null) return [SettingGroup("group.section", SettingFootnote(L("remote.hosting_off")).Padding(12))];
        rows.Add(SettingFootnote(L("group.intro")));
        if (Hosting["group"] is not { } group)
        {
            rows.Add(Button(L("group.create.action"), async ct =>
            {
                var name = TextField().Header(L("group.create.placeholder"));
                if (await Form(L("group.create.title"), Column(Text(L("group.risk")).Wrap(), name).Gap(8),
                    "group.create.confirm") && OptionalValue(name.Text) is { } title)
                    await ChangeHosting("create", new JsonObject { ["name"] = title }, "group");
            }));
            rows.Add(Button(L("group.join.action"), async ct =>
            {
                var link = TextField().Header(L("hosts.pair.invitation"));
                var address = TextField().Header(L("group.join.address"));
                if (await Form(L("group.join.title"), Column(Text(L("group.risk")).Wrap(), link, address).Gap(8),
                    "group.join.confirm") && OptionalValue(link.Text) is { } invitation)
                    await ChangeHosting("join", new JsonObject { ["link"] = invitation, ["address"] = OptionalValue(address.Text) }, "group");
            }));
            return rows;
        }
        string name = group["name"]!.ToString();
        rows.Add(Text(name).FontSize(18));
        rows.Add(ToggleSwitch(L("group.accept_threads.title"), () => (bool?)group["accept_threads"] ?? false,
            value => _ = ChangeHosting("set_accept_threads", value, "group")));
        rows.Add(ToggleSwitch(L("group.accept_projects.title"), () => (bool?)group["accept_projects"] ?? false,
            value => _ = ChangeHosting("set_accept_projects", value, "group")));
        rows.Add(ComboBox(() => (string?)group["device_access"], value => _ = ChangeHosting("set_device_access", value, "group"),
            () => new[] { "operate", "view", "none" }, v => v, v => L("machines.access." + v)).AccessibleName(L("hosts.group_section")));
        foreach (var m in Entries(group["machines"]))
        {
            string id = m["id"]!.ToString();
            string title = m["label"]?.ToString() ?? m["name"]?.ToString() ?? id;
            var machine = new List<Node> { Text(title).Wrap().Grow() };
            machine.Add(Button(L("settings.auto_settle.edit"), async ct => await EditValue(L("remote.host_name.title"), title, value =>
                _ = ChangeHosting("set_label", new JsonObject { ["machine"] = id, ["label"] = OptionalValue(value) }, "group"))));
            if ((bool?)m["this_machine"] != true)
                machine.Add(Button(L("group.machines.remove"), async ct =>
                    await ConfirmSetting(L("group.machines.remove_title").Replace("%{name}", title),
                        L("group.machines.remove_description"), "group.machines.remove", () => _ = ChangeHosting("remove_machine", id, "group"))));
            rows.Add(Row(machine.ToArray()).Gap(8));
        }
        foreach (var device in Entries(group["declined"]))
            rows.Add(Row(Text(device["name"]?.ToString() ?? "").Grow(), Button(L("group.declined.admit"),
                () => _ = ChangeHosting("admit", device["id"]?.DeepClone(), "group"))));
        rows.Add(Button(L("group.leave"), async ct => await ConfirmSetting(
            L("group.leave_title").Replace("%{name}", name), L("group.leave_description"), "group.leave",
            () => _ = ChangeHosting("leave", group: "group"))));
        return rows;
    });

    [State] private partial string? ExpandedSpace { get; set; }

    private Node SpaceSettings() => Show(() => { _ = SettingsRevision; return CanManageHosting; }, () => Column(SettingFootnote(L("spaces.intro")),
        Button(L("spaces.new"), async ct =>
        {
            var name = TextField().Header(L("spaces.create.placeholder"));
            if (await Form(L("spaces.create.title"), Column(
                Text(L("spaces.create.disclosure").Replace("%{machine}", Hosting?["host_name"]?.ToString() ?? "")).Wrap(),
                name).Gap(8), "spaces.create.action") && OptionalValue(name.Text) is { } title)
                await ChangeHosting("create", new JsonObject { ["name"] = title }, "spaces");
        }),
        DataSettings(() => Entries(Hosting?["spaces"]).Select(SpaceCard))
    ).AlignItems(Align.Stretch).Gap(12), () => SettingGroup("spaces.section", SettingFootnote(L("remote.hosting_off")).Padding(12)));

    private Node SpaceCard(JsonNode space)
    {
        string id = space["id"]!.ToString();
        string name = space["name"]!.ToString();
        return Column(Button(name, () => ExpandedSpace = ExpandedSpace == id ? null : id), Show(() => ExpandedSpace == id, () =>
        {
            var items = new List<Node>();
            void Act(string action, JsonObject fields)
            {
                fields["id"] = id;
                _ = ChangeHosting(action, fields, "spaces");
            }
            items.Add(Button(L("spaces.rename"), async ct => await EditValue(L("spaces.rename_title"), name,
                v => { if (OptionalValue(v) is { } title) Act("rename", new() { ["name"] = title }); })));
            if (space["link"] is { } link) items.Add(InvitationRow(link.ToString(), L("hosts.pair.invitation")));
            items.Add(ToggleSwitch(L("spaces.link.enabled"), () => (bool?)space["link_enabled"] ?? false,
                value => Act("set_link_enabled", new() { ["enabled"] = value })));
            items.Add(Button(L("spaces.link.regenerate"), () => Act("regenerate_link", new())));
            items.Add(ToggleSwitch(L("spaces.projects.hide_from_threads"), () => (bool?)space["hidden_from_threads"] ?? false,
                value => Act("set_hidden_from_threads", new() { ["hidden"] = value })));
            items.Add(Text(L("spaces.projects.title")).FontSize(18));
            foreach (var project in Projects.Where(p => p["quick_chat"]?.GetValue<bool>() != true))
            {
                string projectId = project["id"]!.ToString();
                items.Add(CheckBox(project["name"]?.ToString() ?? projectId,
                    () => Entries(space["project_ids"]).Any(p => p.ToString() == projectId), value =>
                    {
                        var current = Entries(Hosting?["spaces"]).FirstOrDefault(s => (string?)s["id"] == id);
                        if (current == null) return;
                        var projectIds = Entries(current["project_ids"]).Select(p => p.ToString()).ToHashSet();
                        if (value) projectIds.Add(projectId); else projectIds.Remove(projectId);
                        Act("set_projects", new() { ["project_ids"] = new JsonArray(projectIds.Select(p => (JsonNode?)JsonValue.Create(p)).ToArray()) });
                    }));
            }
            if (space["policy"] is { } policy)
            {
                void SetPolicy(string field, JsonNode value)
                {
                    var current = Entries(Hosting?["spaces"]).FirstOrDefault(s => (string?)s["id"] == id);
                    if (current?["policy"]?.DeepClone() is not JsonObject update) return;
                    update[field] = value;
                    Act("set_policy", new() { ["policy"] = update });
                }
                items.Add(Button(L("space_policy.agents.title"), async ct =>
                    await EditAgentGrants(policy["agents"], grants => SetPolicy("agents", grants))));
                items.Add(Text(L("space_policy.approval.title")));
                items.Add(ComboBox(() => (string?)policy["approval"], v => SetPolicy("approval", JsonValue.Create(v)!),
                    () => new[] { "any", "no_unrestricted", "reviewed_only" }, v => v, v => L("space_policy.approval." + v))
                    .AccessibleName(L("space_policy.approval.title")));
                foreach (var field in new[] { "terminals", "git_remote", "preview", "computer_use", "editor" })
                    items.Add(CheckBox(L("space_policy." + field + ".title"), () => (bool?)policy[field] ?? false,
                        value => SetPolicy(field, JsonValue.Create(value)!)));
            }
            foreach (var member in Entries(space["members"]))
            {
                string device = member["id"]!.ToString();
                string who = member["name"]?.ToString() ?? device;
                items.Add(Row(Text(who).Grow(), Button(L("spaces.members.remove"), async ct =>
                    await ConfirmSetting(L("spaces.members.remove_title").Replace("%{name}", who).Replace("%{space}", name),
                        L("spaces.members.remove_description").Replace("%{machine}", Hosting?["host_name"]?.ToString() ?? ""),
                        "spaces.members.remove", () => _ = ChangeHosting("remove_member", new JsonObject
                            { ["device_id"] = device, ["regenerate_link"] = false }, "spaces")))).Gap(8));
            }
            items.Add(Button(L("spaces.delete"), async ct => await ConfirmSetting(
                L("spaces.delete_title").Replace("%{name}", name), L("spaces.delete_description").Replace("%{machine}",
                    Hosting?["host_name"]?.ToString() ?? ""), "spaces.delete_action", () => Act("delete", new()))));
            return Column(items.ToArray()).Gap(8);
        })).Gap(6);
    }
}
