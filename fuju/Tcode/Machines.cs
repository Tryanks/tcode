using System.Text.Json.Nodes;
using Fuju;
using Fuju.Theming;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Machines : Component
{
    private Locale locale = new((string?)DevicePreferences.Read("language"));
    private string? machineLanguage = (string?)DevicePreferences.Read("language");
    [State] private partial bool GroupByProject { get; set; }
    [State] private partial int MachineLanguageRevision { get; set; }
    [State] private partial string GroupSearch { get; set; } = "";
    private readonly Dictionary<string, Workspace> workspaces = [];
    private readonly StateList<string> open = new();
    private readonly StateList<JsonNode> paired = new();
    private readonly StateList<string> members = new();
    private readonly HashSet<string> hiddenMembers = new();
    private readonly List<string> order = [];
    private readonly HashSet<string> collapsed = [];
    private AppWindow window = null!;
    private bool userSwitched;
    [State] private partial string Group { get; set; } = "";
    [State] public partial string Selected { get; set; } = "";
    [State] public partial bool Choosing { get; set; }
    [State] public partial string Invitation { get; set; } = "";
    [State] private partial string Address { get; set; } = "";
    [State] public partial string Failure { get; set; } = "";

    private static bool Mobile => OperatingSystem.IsAndroid() || OperatingSystem.IsIOS();

    private readonly string? initialInvitation;

    public Machines()
    {
        foreach (var host in Replica.Items(DevicePreferences.Read("workspace", "hosts")))
            if ((string?)host["host_id"] is { } key)
            {
                string id = key == "local" ? "" : key;
                if (!order.Contains(id)) order.Add(id);
                if ((bool?)host["collapsed"] == true) collapsed.Add(id);
            }
        foreach (var id in Replica.Items(DevicePreferences.Read("workspace", "left")))
            hiddenMembers.Add(id.ToString());
        var args = Environment.GetCommandLineArgs();
        string? Argument(string name) => Array.IndexOf(args, name) is var index && index >= 0 && index + 1 < args.Length
            ? args[index + 1] : null;
        Selected = Argument("--connect") ?? "";
        initialInvitation = Argument("--pair");
        Invitation = initialInvitation ?? args.Skip(1).FirstOrDefault(PairLinks.IsInvitation) ?? "";
        Choosing = Invitation.Length > 0;
        if (!Mobile && !Choosing) open.Add("");
        if (Selected.Length > 0) open.Add(Selected);
    }

    protected override Node Build()
    {
        window = AppWindow.Current;
        void UpdatePreferences()
        {
            GroupByProject = (string?)DevicePreferences.Read("sidebar_layout") == "grouped";
            string? current = (string?)DevicePreferences.Read("language");
            if (current == machineLanguage) return;
            locale = new Locale(current);
            machineLanguage = current;
            MachineLanguageRevision++;
        }
        UpdatePreferences();
        void PreferencesChanged() => window.Post(() =>
        {
            if (!Unmounted.IsCancellationRequested) UpdatePreferences();
        });
        DevicePreferences.Changed += PreferencesChanged;
        Unmounted.Register(() => DevicePreferences.Changed -= PreferencesChanged);
        if (!OperatingSystem.IsBrowser())
        {
            PairLinks.Listen(link => window.Post(() =>
            {
                if (Unmounted.IsCancellationRequested) return;
                Invitation = link;
                Address = Failure = "";
                ShowMachines();
            }), Unmounted);
        }
        if (initialInvitation != null && !OperatingSystem.IsBrowser()) _ = Pair();
        else if (!OperatingSystem.IsBrowser() && Reactive.Untracked(() => !Choosing && Selected.Length == 0) &&
            (Mobile || DevicePreferences.Read("workspace") != null || DevicePreferences.LastHost != null))
            _ = RestoreWorkspace();
        var surface = AppWindow.Current;
        var clients = For(() => open, id => id, id => WorkspaceFor(id)
            .Visible(() => !Choosing && Selected == id).Grow());
        return Column(
            Show(() => Choosing, () => Dynamic(() => { _ = MachineLanguageRevision; return Picker(); })),
            Show(() => !Choosing && Group.Length > 0 && surface.Size.Width < 900, () =>
                Wrap(For(() => members, id => id, id => SubtleButton(HostName(id), () => SelectGroupHost(id)))).Gap(4)),
            Row(Show(() => !Choosing && Group.Length > 0 && surface.Size.Width >= 900, GroupSidebar),
                Column(clients).AlignItems(Align.Stretch).Grow()).AlignItems(Align.Stretch).Grow()
        ).Font(FontFamily.FromResource(typeof(Machines).Assembly, "Tcode.Fonts.DMSans")).AlignItems(Align.Stretch).Grow();
    }

    internal async Task<bool> ConfirmQuit()
    {
        if (workspaces.TryGetValue("", out var local) && !await local.ConfirmQuit()) return false;
        if (!OperatingSystem.IsBrowser() && !Mobile)
        {
            DevicePreferences.Save(JsonValue.Create(window.State == WindowState.Maximized), "window_maximized");
            if (window.State == WindowState.Normal && window.Size.Width > 0 && window.Size.Height > 0)
                DevicePreferences.Save(new JsonArray((int)window.Size.Width, (int)window.Size.Height), "window_size");
        }
        await Task.WhenAll(workspaces.Values.Select(w => w.ShutDownForQuit()));
        return local?.RelaunchAfterShutdown() ?? true;
    }

    private async Task RestoreWorkspace()
    {
        await ReadMachines();
        if (Choosing || Invitation.Length > 0 || userSwitched) return;
        var scope = DevicePreferences.Read("workspace", "scope");
        if ((string?)scope?["group_id"] is { } group)
        {
            ShowGroup(group, DevicePreferences.LastHost);
            if (Group == group) return;
        }
        if ((string?)scope?["kind"] == "local" && !Mobile) return;
        string? last = (string?)scope?["host_id"] ?? DevicePreferences.LastHost;
        if (last != null && LookupHost(last) != null) ShowHost(last);
        else if (Mobile && paired.Count > 0 && (string?)paired[0]["host_id"] is { } id) ShowHost(id);
        else if (Mobile) Choosing = true;
    }

    private void SaveWorkspace()
    {
        if (OperatingSystem.IsBrowser()) return;
        var list = new JsonArray();
        foreach (var id in order)
            list.Add((JsonNode)new JsonObject { ["host_id"] = id.Length == 0 ? "local" : id, ["collapsed"] = collapsed.Contains(id) });
        var left = new JsonArray();
        foreach (var id in hiddenMembers) left.Add((JsonNode?)JsonValue.Create(id));
        var scope = Group.Length > 0 ? new JsonObject { ["kind"] = "group", ["group_id"] = Group }
            : Selected.Length == 0 ? new JsonObject { ["kind"] = Mobile ? "empty" : "local" }
            : new JsonObject { ["kind"] = "host", ["host_id"] = Selected };
        DevicePreferences.Save(new JsonObject { ["scope"] = scope, ["hosts"] = list, ["left"] = left }, "workspace");
        DevicePreferences.LastHost = Selected.Length > 0 ? Selected : null;
    }

    private void SelectGroupHost(string id)
    {
        userSwitched = true;
        Selected = id;
        SaveWorkspace();
    }

    private void ShowMachines()
    {
        Choosing = true;
        if (!OperatingSystem.IsBrowser()) _ = ReadMachines();
    }

    private async Task ReadMachines()
    {
        try
        {
            var hosts = await Connection.ListHostsAsync();
            paired.Clear();
            foreach (var host in hosts.OfType<JsonNode>()) paired.Add(host);
        }
        catch (Exception ex) { Failure = ex.Message; }
    }

    private void ShowHost(string id)
    {
        userSwitched = true;
        Group = "";
        if (!order.Contains(id)) order.Add(id);
        if (!open.Contains(id)) open.Add(id);
        Selected = id;
        Failure = "";
        Choosing = false;
        SaveWorkspace();
    }

    private Workspace WorkspaceFor(string id)
    {
        if (workspaces.TryGetValue(id, out var existing)) return existing;
        var workspace = new Workspace(id, ShowMachines, () => !Choosing && Selected == id,
            () => Group.Length > 0 && window.Size.Width >= 900)
        {
            ActivateRemoteThread = (machine, thread, position) => _ = OpenRemoteThread(machine, thread, position),
            ActivateForNotification = () =>
            {
                if (Group.Length > 0 && members.Contains(id)) { SelectGroupHost(id); Choosing = false; }
                else ShowHost(id);
            }
        };
        workspaces[id] = workspace;
        return workspace;
    }

    private async Task OpenRemoteThread(string machine, string thread, long? position)
    {
        if (string.IsNullOrWhiteSpace(machine) || string.IsNullOrWhiteSpace(thread) || OperatingSystem.IsBrowser()) return;
        var local = workspaces.GetValueOrDefault("");
        bool thisMachine = local != null && local.IsMachine(machine);
        if (!thisMachine && LookupHost(machine) == null) await ReadMachines();
        if (Unmounted.IsCancellationRequested) return;
        if (!thisMachine && LookupHost(machine) == null)
        {
            ShowMachines();
            return;
        }
        string id = thisMachine ? "" : machine;
        if (Group.Length > 0 && members.Contains(id)) SelectGroupHost(id);
        else ShowHost(id);
        WorkspaceFor(id).RequestThread(thread, position);
    }

    private JsonNode? LookupHost(string id) => paired.FirstOrDefault(host => (string?)host["host_id"] == id);
    private string HostName(string id)
    {
        var host = LookupHost(id);
        return id.Length == 0 ? locale.Get("hosts.this_computer") :
            (string?)host?["label"] ?? (string?)host?["space_name"] ?? (string?)host?["name"] ?? id;
    }

    private JsonNode? LocalGroup => workspaces.GetValueOrDefault("")?.MachineGroup;
    private IEnumerable<string> GroupMembers(string group)
    {
        if ((string?)LocalGroup?["id"] == group) yield return "";
        foreach (var host in paired.Where(h => h["space_id"] == null && (string?)h["group_id"] == group))
            yield return host["host_id"]!.ToString();
    }

    private void ShowGroup(string group, string? preferred = null)
    {
        var available = GroupMembers(group).Where(id => !hiddenMembers.Contains(id)).ToList();
        if (!Mobile && LocalGroup == null && (string?)DevicePreferences.Read("workspace", "scope", "group_id") == group
            && order.Contains("") && !available.Contains("")) available.Add("");
        if (available.Count == 0) return;
        userSwitched = true;
        foreach (var id in available)
            if (!order.Contains(id)) order.Add(id);
        available.Sort((a, b) => order.IndexOf(a).CompareTo(order.IndexOf(b)));
        members.Clear();
        foreach (var id in available)
        {
            members.Add(id);
            if (!open.Contains(id)) open.Add(id);
        }
        Selected = preferred != null && members.Contains(preferred) ? preferred : members[0];
        Group = group;
        Choosing = false;
        Failure = "";
        SaveWorkspace();
    }

    private sealed record MachineThread(string Host, JsonNode Thread);
    private IEnumerable<MachineThread> GroupThreads() => members
        .SelectMany(id => WorkspaceFor(id).GroupThreads(GroupSearch).Select(thread => new MachineThread(id, thread)))
        .OrderByDescending(row => row.Thread["pinned_at"] != null)
        .ThenByDescending(row => (long?)row.Thread["updated_at"] ?? 0)
        .ThenBy(row => row.Host, StringComparer.Ordinal)
        .ThenBy(row => (string?)row.Thread["id"], StringComparer.Ordinal).ToArray();

    private Node GroupSidebar()
    {
        var newThread = Dynamic(() => SubtleButton("+").AccessibleName(locale.Get("sidebar.create_thread")).MenuFlyout(members.Where(id => WorkspaceFor(id).CanCreateGroupThread)
            .Select(id => MenuFlyoutItem(HostName(id), () => { SelectGroupHost(id); WorkspaceFor(id).StartGroupThread(); })).ToArray()));
        return Column(
            Row(Text(locale.Get("palette.threads")).FontSize(22).Grow(), newThread,
                SubtleButton(locale.Get("hosts.title"), ShowMachines)),
            TextField(() => GroupSearch, value => GroupSearch = value).Placeholder(locale.Get("sidebar.search")),
            Dynamic(() => SubtleButton(locale.Get(GroupByProject ? "sidebar.layout_flat" : "sidebar.layout_grouped"),
                () => DevicePreferences.Save(JsonValue.Create(GroupByProject ? "flat" : "grouped"), "sidebar_layout"))),
            Show(() => GroupByProject && GroupSearch.Trim().Length == 0, () =>
                ScrollView(Column(For(() => members, id => id, id =>
                    WorkspaceFor(id).GroupSection(HostName(id), () => SelectGroupHost(id), !collapsed.Contains(id), expand =>
                    {
                        if (expand) collapsed.Remove(id); else collapsed.Add(id);
                        SaveWorkspace();
                    })))).Grow(), () => List(GroupThreads, row => row.Host + "/" + row.Thread["id"], row =>
                        WorkspaceFor(row.Host).GroupThreadRow(row.Thread, () => SelectGroupHost(row.Host))).Grow()).Grow()
        ).Width(265).Padding(10).Gap(8).AlignItems(Align.Stretch);
    }

    private Node MachineRows()
    {
        var rows = Column().Gap(6).AlignItems(Align.Stretch);
        var groups = new Dictionary<string, string>();
        if (LocalGroup is { } local && (string?)local["id"] is { } localId)
            groups[localId] = (string?)local["name"] ?? localId;
        foreach (var h in paired)
            if (h["space_id"] == null && (string?)h["group_id"] is { } group)
                groups[group] = (string?)h["group_name"] ?? group;
        foreach (var (group, name) in groups)
        {
            rows.Add(Button(name, () => ShowGroup(group)));
            foreach (var id in GroupMembers(group)) rows.Add(MachineRow(id, group));
        }
        foreach (var h in paired.Where(h => h["space_id"] != null || h["group_id"] == null))
            rows.Add(MachineRow(h["host_id"]!.ToString(), null));
        return rows;
    }

    private Node MachineRow(string id, string? group)
    {
        var row = Button(HostName(id), () => ShowHost(id));
        if (id.Length == 0) return row;
        var entries = new List<MenuEntry>();
        bool hidden = hiddenMembers.Contains(id);
        if (group != null)
            entries.Add(MenuFlyoutItem(locale.Get(hidden ? "hosts.include_in_group" : "hosts.disconnect"), () =>
            {
                if (hidden) hiddenMembers.Remove(id); else hiddenMembers.Add(id);
                if (!hidden) CloseHost(id);
                SaveWorkspace();
                _ = ReadMachines();
            }));
        if (group != null && members.Contains(id))
        {
            void Move(int offset)
            {
                int from = members.IndexOf(id), to = from + offset;
                if (from < 0 || to < 0 || to >= members.Count) return;
                string other = members[to];
                int first = order.IndexOf(id), second = order.IndexOf(other);
                (order[first], order[second]) = (order[second], order[first]);
                members.Move(from, to);
                SaveWorkspace();
            }
            entries.Add(MenuFlyoutItem(locale.Get("hosts.move_up"), () => Move(-1), isEnabled: () => members.IndexOf(id) > 0));
            entries.Add(MenuFlyoutItem(locale.Get("hosts.move_down"), () => Move(1), isEnabled: () => members.IndexOf(id) + 1 < members.Count));
        }
        if (group == null && open.Contains(id))
            entries.Add(MenuFlyoutItem(locale.Get("hosts.disconnect"), () => CloseHost(id)));
        entries.Add(MenuFlyoutItem(locale.Get("hosts.forget"), () => _ = ForgetHost(id)));
        return row.ContextMenu(entries.ToArray());
    }

    private void CloseHost(string id)
    {
        if (id.Length == 0) return;
        if (open.Contains(id)) open.Remove(id);
        workspaces.Remove(id);
        if (members.Contains(id)) members.Remove(id);
        if (Selected == id)
        {
            if (members.Count > 0 && Group.Length > 0) Selected = members[0];
            else if (!Mobile) ShowHost("");
            else { Selected = Group = ""; Choosing = true; }
        }
        SaveWorkspace();
    }

    private async Task ForgetHost(string id)
    {
        var title = locale.Get("hosts.forget_title").Replace("%{name}", HostName(id));
        if (await Dialog.Show(title, locale.Get("hosts.forget_description"), locale.Get("hosts.forget"),
            close: locale.Get("settings.cancel")) != ContentDialogResult.Primary) return;
        try
        {
            await Connection.ForgetAsync(id);
            CloseHost(id);
            order.Remove(id);
            collapsed.Remove(id);
            hiddenMembers.Remove(id);
            SaveWorkspace();
            await ReadMachines();
        }
        catch (Exception error) { Failure = error.Message; }
    }

    private async Task Pair()
    {
        try
        {
            var id = await Connection.PairAsync(Invitation.Trim(), string.IsNullOrWhiteSpace(Address) ? null : Address.Trim());
            Invitation = Address = "";
            await ReadMachines();
            if (LookupHost(id) is { } host && host["space_id"] == null && (string?)host["group_id"] is { } group)
                ShowGroup(group, id);
            else ShowHost(id);
        }
        catch (Exception ex)
        {
            Failure = ex.Message == "local_network_denied" ? locale.Get("device.failure.local_network_denied") : ex.Message;
            Choosing = true;
        }
    }

#if IOS || ANDROID
    private async Task ScanInvitation()
    {
        try
        {
            if (await PairingCamera.Scan(locale.Get("mobile.cancel"), locale.Get("device.scan_hint")) is { } link)
            {
                Invitation = link;
                await Pair();
            }
        }
        catch (Exception error)
        {
            Failure = error.Message is "no_camera" or "camera_denied" or "cannot_open" or "busy"
                ? locale.Get("device.failure." + error.Message) : error.Message;
        }
    }
#endif

    private Node Picker()
    {
        var content = Column(Row(Text(locale.Get("hosts.title")).FontSize(26).Grow(),
            Show(() => open.Contains(Selected), () => SubtleButton(locale.Get("hosts.close"), () => Choosing = false)))
            .AlignItems(Align.Center)).Gap(10).Padding(20);
        if (!Mobile) content.Add(Button(locale.Get("hosts.this_computer"), () => ShowHost("")));
        if (!OperatingSystem.IsBrowser())
        {
            content.Add(Dynamic(MachineRows));
            content.Add(TextField(() => Invitation, v => Invitation = v).Header(locale.Get("hosts.pair.invitation"))
                .Placeholder(locale.Get("hosts.pair.invitation_placeholder")));
            content.Add(TextField(() => Address, v => Address = v).Header(locale.Get("hosts.pair.address"))
                .Placeholder(locale.Get("hosts.pair.address_placeholder")));
#if IOS || ANDROID
            content.Add(Button(locale.Get("hosts.pair.scan"), ScanInvitation));
#endif
            content.Add(AccentButton(locale.Get("hosts.pair.action"), Pair).Enabled(() => Invitation.Length > 0));
        }
        content.Add(Text(() => Failure));
        return ScrollView(content).Grow();
    }
}
