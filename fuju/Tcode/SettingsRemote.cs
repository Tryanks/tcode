using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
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
        if (Hosting["group"] is not { } group) return [GroupSetupSettings()];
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

    private Node SpaceSettings() => DataSettings(() =>
    {
        if (!CanManageHosting || Hosting == null)
            return [SettingGroup("spaces.section", SettingFootnote(L("remote.hosting_off")).Padding(12))];
        var rows = Entries(Hosting["spaces"]).Select(SpaceCard).ToList();
        rows.Add(Row(HostingActionButton("spaces.new", () => _ = OpenHostingForm(HostingForm.CreateSpace), "plus"))
            .Padding(12, 10));
        return [SettingGroup("spaces.section", rows.ToArray()), HostingFootnote("spaces.intro", "shared-spaces")];
    });

    private Node SpaceCard(JsonNode space)
    {
        string id = Field(space, "id"), name = Field(space, "name");
        int projects = Entries(space["project_ids"]).Count(), members = Entries(space["members"]).Count();
        var counts = new List<string> {
            L(projects == 1 ? "spaces.summary.project_one" : "spaces.summary.projects").Replace("%{count}", projects.ToString()),
            L(members == 1 ? "spaces.summary.member_one" : "spaces.summary.members").Replace("%{count}", members.ToString())
        };
        int online = Entries(space["members"]).Count(member => member["path"] != null);
        if (online > 0) counts.Add(L("spaces.summary.online").Replace("%{count}", online.ToString()));
        var row = Row(Column(SettingsBodyText(name), SettingsDetailText(string.Join(" · ", counts))).Gap(2).Grow())
            .AlignItems(Align.Center).Padding(12, 10).Gap(8);
        if ((bool?)space["link_dead"] == true) row.Add(SettingsDetailText(L("spaces.status.dead")).Color(Design.Danger));
        else if ((bool?)space["link_enabled"] == false) row.Add(SettingsDetailText(L("spaces.status.paused")));
        row.Add(Design.Icon("chevron-right", 14).Foreground(Design.Muted));
        return row.Role(SemanticRole.Button).AccessibleName(name).Focusable()
            .Hover(style => style.Background(Design.Hover)).Clickable(() => _ = OpenSpaceDetails(id, name));
    }

    private JsonNode? HostedSpace(string id)
    {
        _ = SettingsRevision;
        return Entries(Hosting?["spaces"]).FirstOrDefault(s => Field(s, "id") == id);
    }

    private async Task OpenSpaceDetails(string id, string initialName)
    {
        string Name() => (string?)HostedSpace(id)?["name"] ?? initialName;
        async Task Rename()
        {
            await EditValue(L("spaces.rename_title"), Name(), typed =>
            {
                if (OptionalValue(typed) is { } name) _ = ChangeHosting("rename", new JsonObject { ["id"] = id, ["name"] = name }, "spaces");
            });
        }
        await SettingsDialog(initialName, done =>
        {
            async Task Delete()
            {
                var current = HostedSpace(id);
                if (current == null) return;
                bool paired = Entries(current["members"]).Any();
                string description = L(paired ? "spaces.delete_description" : "spaces.delete_description_empty")
                    .Replace("%{machine}", (string?)Hosting?["host_name"] ?? L("spaces.machine_unnamed"));
                if (await SettingsAlert(L("spaces.delete_title").Replace("%{name}", Name()), description, "spaces.delete_action", danger: true))
                {
                    var action = SettingsTag("spaces", SettingsTag("delete", new JsonObject { ["id"] = id }));
                    var response = await Query("hosting", new() { ["action"] = action });
                    if (response?["content"]?["spaces"] is JsonArray spaces && !Entries(spaces).Any(item => Field(item, "id") == id))
                        window.Post(() => done(true));
                }
            }
            var content = Dynamic(() => HostedSpace(id) is { } space ? SpaceControls(space) : SettingsDetailText(L("spaces.missing")));
            var footer = Row(
                Show(() => HostedSpace(id) != null, () => Row(
                    AlertButton(L("spaces.delete"), () => _ = Delete(), danger: true, outline: true),
                    AlertButton(L("spaces.rename"), () => _ = Rename(), outline: true)).Gap(8)),
                Spacer().Grow(), AlertButton(L("spaces.done"), () => done(true), primary: true)).AlignItems(Align.Center);
            return Column(ScrollView(content).MaxHeight(Math.Max(80, window.Size.Height - 196)), footer)
                .AlignItems(Align.Stretch).Gap(12);
        }, wide: true, titleContent: () => Text(Name).FontSize(18).LineHeight(28).FontWeight(600));
    }

    private Node SpaceControls(JsonNode space)
    {
        string id = Field(space, "id"), name = Field(space, "name");
        var items = new List<Node>();
        void Act(string action, JsonObject fields)
        {
            fields["id"] = id;
            _ = ChangeHosting(action, fields, "spaces");
        }
        string machine = OptionalValue((string?)Hosting?["host_name"] ?? "") ?? L("spaces.machine_unnamed");
        var link = Column().AlignItems(Align.Stretch).Gap(8);
        if (space["link"]?.ToString() is { } invitation)
        {
            var controls = Column(SettingsDetailText(L("spaces.link.description").Replace("%{name}", name)),
                Wrap(HostingActionButton("spaces.link.copy", () =>
                    {
                        if (window.Clipboard != null) _ = window.Clipboard.SetTextAsync(invitation);
                        _ = ShowWorkspaceNotice(L("spaces.link.copied"), success: true);
                    }, outline: true), HostingActionButton("spaces.link.regenerate", () => Act("regenerate_link", new()), outline: true)).Gap(8))
                .AlignItems(Align.Stretch).Gap(12);
            link.Add(new BrowserInvitationLayout(controls, new InvitationCode(invitation)));
        }
        else
        {
            bool dead = (bool?)space["link_dead"] == true, paused = (bool?)space["link_enabled"] == false;
            string reason = dead ? "dead" : paused ? "paused" : (bool?)Hosting?["enabled"] == false ? "pairing_off" : "unavailable";
            var row = Row(SettingsDetailText(L("spaces.link." + reason).Replace("%{machine}", machine))
                .Color(dead ? Design.Danger : Design.Muted).Grow()).AlignItems(Align.Center).Gap(12);
            if (dead) row.Add(AlertButton(L("spaces.link.regenerate"), () => Act("regenerate_link", new()), primary: true));
            link.Add(row);
        }
        link.Add(SettingsCard(SettingToggle("spaces.link.enabled", () => (bool?)space["link_enabled"] == true,
            value => Act("set_link_enabled", new() { ["enabled"] = value }), includeLabel: true)));
        items.Add(link);
        var displayed = Entries(space["project_ids"]).Select(p => p.ToString()).ToList();
        void ToggleProject(string projectId)
        {
            var current = HostedSpace(id);
            if (current == null) return;
            var selected = Entries(current["project_ids"]).Select(p => p.ToString()).ToList();
            if (!selected.Remove(projectId)) selected.Add(projectId);
            Act("set_projects", new() { ["project_ids"] = new JsonArray(selected.Select(p => (JsonNode?)JsonValue.Create(p)).ToArray()) });
        }
        var projects = Column(SettingsCaption(L("spaces.projects.title"))).AlignItems(Align.Stretch).Gap(8);
        if (displayed.Count == 0) projects.Add(SettingsDetailText(L("spaces.projects.empty")));
        else
        {
            var chips = Wrap().Gap(8);
            foreach (string projectId in displayed)
            {
                var project = Projects.FirstOrDefault(p => Field(p, "id") == projectId);
                string label = project == null ? L("spaces.projects.removed") : Field(project, "name");
                chips.Add(Row(SettingsBodyText(label), Design.IconButton("x", L("spaces.projects.remove").Replace("%{name}", label),
                        () => ToggleProject(projectId), 12, 18)).Gap(4).Padding(6, 2).AlignItems(Align.Center)
                    .CornerRadius(6).Background(Design.Secondary));
            }
            projects.Add(chips);
        }
        var choices = Projects.Where(p => p["quick_chat"]?.GetValue<bool>() != true)
            .Select(project =>
            {
                string projectId = Field(project, "id");
                return ToggleMenuFlyoutItem(Field(project, "name"), () => displayed.Contains(projectId), _ => ToggleProject(projectId));
            }).ToArray();
        projects.Add(Row(DropDownButton(L("spaces.projects.add"), choices).Enabled(() => choices.Length != 0)));
        projects.Add(SettingsCard(SettingToggle("spaces.projects.hide_from_threads", () => (bool?)space["hidden_from_threads"] == true,
            value => Act("set_hidden_from_threads", new() { ["hidden"] = value }), includeLabel: true)));
        items.Add(projects);
        var members = new List<Node>();
        foreach (var member in Entries(space["members"]))
        {
            string device = Field(member, "id"), who = Field(member, "name");
            string caption = Field(member, "platform") is { Length: > 0 } platform ? $"{who} · {platform}" : who;
            var row = Row(SettingsBodyText(caption).Wrap().Grow()).AlignItems(Align.Center).Gap(8).Padding(12, 8);
            var others = Entries(Hosting?["spaces"]).Where(other => Field(other, "id") != id).Select(other =>
                MenuFlyoutItem(Field(other, "name"), () => _ = ChangeHosting("move_member", new JsonObject
                    { ["device_id"] = device, ["space_id"] = Field(other, "id") }, "spaces"))).ToArray();
            var path = member["path"];
            string kind = path == null ? "offline" : (bool?)path["direct"] == true ? ((bool?)path["lan"] == true ? "lan" : "tunnel") : "relay";
            row.Add(SettingsDetailText(L("remote.path." + kind)));
            if (others.Length > 0) row.Add(DropDownButton(L("spaces.members.move"), others));
            row.Add(BrowserAccessButton(L("spaces.members.remove"), async () =>
            {
                var regenerate = new Signal<bool>(true);
                string title = L("spaces.members.remove_title").Replace("%{name}", who).Replace("%{space}", name);
                if (await SettingsDialog(title, done => Column(
                    SettingsDetailText(L("spaces.members.remove_description").Replace("%{machine}", machine)),
                    CheckBox(L("spaces.members.regenerate"), () => regenerate.Value, v => regenerate.Value = v),
                    Row(AlertButton(L("spaces.cancel"), () => done(false)),
                        AlertButton(L("spaces.members.remove"), () => done(true), danger: true)).Justify(Justify.End).Gap(8))
                    .AlignItems(Align.Stretch).Gap(12)))
                    await ChangeHosting("remove_member", new JsonObject { ["device_id"] = device, ["regenerate_link"] = regenerate.Value }, "spaces");
            }, danger: true));
            if (members.Count > 0) members.Add(SettingsDivider());
            members.Add(row);
        }
        if (members.Count == 0) members.Add(SettingsDetailText(L("spaces.members.empty")).Padding(12));
        items.Add(SettingGroup("spaces.members.title", members.ToArray()));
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
        return Column(items.ToArray()).AlignItems(Align.Stretch).Gap(16);
    }
}
