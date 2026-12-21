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
    private readonly Connection.Pairing pendingPair = new();
    private readonly StateList<string> open = new();
    private readonly StateList<JsonNode> paired = new();
    private readonly StateList<string> members = new();
    private readonly HashSet<string> hiddenMembers = new();
    private readonly List<string> order = [];
    private readonly HashSet<string> collapsed = [];
    private AppWindow window = null!;
    private Size normalSize;
    private bool maximized;
    private Fuju.Scope? machineScope;
    private bool userSwitched;
    [State] private partial string Group { get; set; } = "";
    [State] public partial string Selected { get; set; } = "";
    [State] public partial bool Choosing { get; set; }
    [State] public partial string Invitation { get; set; } = "";
    [State] private partial string Address { get; set; } = "";
    [State] public partial string Failure { get; set; } = "";

    private static bool Mobile => OperatingSystem.IsAndroid() || OperatingSystem.IsIOS();

    private readonly string? initialInvitation;

    private static string[] LaunchArguments()
    {
#if IOS
        return Foundation.NSProcessInfo.ProcessInfo.Arguments;
#elif ANDROID && DEBUG
        return MobileDiagnostics.LaunchArguments();
#else
        return Environment.GetCommandLineArgs();
#endif
    }

    public Machines() : this(LaunchArguments()) { }

    internal Machines(string[] args)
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
        string? Argument(string name) => Array.IndexOf(args, name) is var index && index >= 0 && index + 1 < args.Length
            ? args[index + 1] : null;
        Selected = Argument("--connect") ?? "";
        initialInvitation = Argument("--pair");
        if (initialInvitation != null) Address = Argument("--address") ?? "";
        Invitation = initialInvitation ?? args.Skip(1).FirstOrDefault(PairLinks.IsInvitation) ?? "";
        Choosing = PairPage = Invitation.Length > 0;
        if (!Mobile && !Choosing) open.Add("");
        if (Selected.Length > 0) open.Add(Selected);
    }

    protected override Node Build()
    {
        window = AppWindow.Current;
        if (DesignWindow.Desktop) TrackWindowSize();
#if ANDROID || IOS
        MobilePower.Watch(Unmounted);
#endif
#if ANDROID
        MainActivity.BindWindow(window, Back,
            () => !Choosing && workspaces.TryGetValue(Selected, out var active) ? active.VisibleTranscript() : null, Unmounted);
#endif
        if (Mobile) window.Post(() => MobileDiagnostics.Record("mounted"));
        machineScope = Fuju.Scope.CurrentScope;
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
#if TCODE_DESKTOP
        StartTray();
#endif
        void PreferencesChanged() => window.Post(() =>
        {
            if (!Unmounted.IsCancellationRequested) UpdatePreferences();
        });
        DevicePreferences.Changed += PreferencesChanged;
        Unmounted.Register(() => DevicePreferences.Changed -= PreferencesChanged);
        if (!OperatingSystem.IsBrowser())
        {
            Unmounted.Register(StopPairing);
            Unmounted.Register(() => _ = pendingPair.DisposeAsync());
#if IOS
            string scene = IosPairLinks.Scene(window);
#else
            string scene = "";
#endif
            PairLinks.Listen(link => window.Post(() =>
            {
                if (Unmounted.IsCancellationRequested) return;
                OpenPair();
                Invitation = link;
                ShowMachines();
                MobileDiagnostics.Record("link-open");
            }), Unmounted, scene);
        }
        if (!OperatingSystem.IsBrowser())
        {
            if (initialInvitation != null) _ = Pair();
            else if (Reactive.Untracked(() => Selected.Length > 0)) _ = ReadMachines();
            else if (Reactive.Untracked(() => !Choosing) &&
                (Mobile || DevicePreferences.Read("workspace") != null || DevicePreferences.LastHost != null))
                _ = RestoreWorkspace();
        }
        return Column(
            Show(() => Choosing, () => Column(Dynamic(() => { _ = MachineLanguageRevision; return Workspace.CompactBackGesture(Picker(), window, Back); }).Grow()).AlignItems(Align.Stretch).Grow()).Grow(),
            Row(Show(() => GroupRail && !Design.Compact, GroupSidebar),
                ClientSurface()).Visible(() => !Choosing).AlignItems(Align.Stretch).Grow()
        ).Font(Design.Sans).FontSize(14).Foreground(Design.Ink).Background(DesignWindow.Canvas).AlignItems(Align.Stretch).Grow();
    }

    private void TrackWindowSize()
    {
        normalSize = DevicePreferences.WindowSize;
        bool shown = false;
        Effect.Start(() =>
        {
            var state = window.State;
            if (state is WindowState.Normal or WindowState.Maximized) maximized = state == WindowState.Maximized;
            if (state == WindowState.Normal && window.Size is { Width: > 0, Height: > 0 } size)
                window.Post(() =>
                {
                    if (!Unmounted.IsCancellationRequested && window.State == WindowState.Normal && window.Size == size)
                        normalSize = size;
                });
            if (shown && !window.IsVisible) DevicePreferences.SaveWindow(normalSize, maximized);
            shown = window.IsVisible;
        });
    }

    internal async Task<bool> ConfirmQuit()
    {
        if (workspaces.TryGetValue("", out var local) && !await local.ConfirmQuit()) return false;
        if (DesignWindow.Desktop) DevicePreferences.SaveWindow(normalSize, maximized);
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

    private string? previousMachinePage;

    private void ShowMachines()
    {
        if (workspaces.TryGetValue(Selected, out var active))
        {
            if (active.Page != "hosts") previousMachinePage = active.Page;
            active.Page = "hosts";
            Choosing = false;
        }
        else Choosing = true;
        if (!OperatingSystem.IsBrowser()) _ = ReadMachines();
    }

    private void ClosePicker()
    {
        if (PairPage) ClosePair();
        if (workspaces.TryGetValue(Selected, out var active) && active.Page == "hosts")
            active.Page = previousMachinePage ?? "chat";
        previousMachinePage = null;
        Choosing = false;
    }

    private int machineReadVersion;

    private async Task ReadMachines()
    {
        int version = Interlocked.Increment(ref machineReadVersion);
        var lifetime = Unmounted;
        Action apply;
        try
        {
            var hosts = await Connection.ListHostsAsync().ConfigureAwait(false);
            apply = () =>
            {
                var saved = hosts.OfType<JsonNode>().ToArray();
                if (!paired.SequenceEqual(saved, EqualityComparer<JsonNode>.Create(JsonNode.DeepEquals))) paired.ReplaceAll(saved);
            };
        }
        catch (InvalidDataException) { apply = () => Failure = locale.Get("hosts.read_failed"); }
        catch (Exception ex) { apply = () => Failure = ex.Message; }

        await ApplyOnWindow(lifetime, () =>
        {
            if (version == machineReadVersion) apply();
        }).ConfigureAwait(false);
    }

    private async Task ApplyOnWindow(CancellationToken lifetime, Action apply)
    {
        if (lifetime.IsCancellationRequested) return;
        var finished = new TaskCompletionSource(TaskCreationOptions.RunContinuationsAsynchronously);
        try
        {
            window.Post(() =>
            {
                try
                {
                    if (!lifetime.IsCancellationRequested) apply();
                }
                finally { finished.TrySetResult(); }
            });
            await finished.Task.WaitAsync(lifetime).ConfigureAwait(false);
        }
        catch (OperationCanceledException) when (lifetime.IsCancellationRequested) { }
        catch (InvalidOperationException) when (lifetime.IsCancellationRequested) { }
    }

    private void ShowHost(string id)
    {
        ClosePicker();
        userSwitched = true;
        Group = "";
        Arrangement = null;
        EnlargeMachine = false;
        if (!order.Contains(id)) order.Add(id);
        if (!open.Contains(id)) open.Add(id);
        Selected = id;
        Failure = "";
        Choosing = false;
        SaveWorkspace();
    }

    internal Workspace? SelectedWorkspace => Choosing ? null : workspaces.GetValueOrDefault(Selected);

    private Workspace WorkspaceFor(string id)
    {
        if (workspaces.TryGetValue(id, out var existing)) return existing;
        var workspace = machineScope!.Run(() => new Workspace(id, ShowMachines, () => IsClientVisible(id),
            () => Group.Length > 0)
        {
            HostLabel = () => HostName(id),
            GroupWindow = this,
            PendingPair = pendingPair,
            ReloadMachines = () => _ = ReadMachines(),
            DeviceHost = () => workspaces.GetValueOrDefault(""),
            ProjectPickerHosts = () => (Group.Length > 0 ? members : open).Where(workspaces.ContainsKey)
                .Select(key => workspaces[key]).ToArray(),
            CompactGroupSidebar = GroupSidebar,
            GroupNavigation = GroupNavigation,
            MachinePicker = Picker,
            CloseMachinePicker = () => { if (PairPage) ClosePair(); else ClosePicker(); },
            ActivateRemoteThread = (machine, thread, position) =>
            {
                if (machineScope is { IsDisposed: false } scope)
                    scope.Run(() => { _ = OpenRemoteThread(machine, thread, position); });
            },
            ActivateForNotification = () =>
            {
                if (Group.Length > 0 && members.Contains(id)) { SelectGroupHost(id); Choosing = false; }
                else ShowHost(id);
            }
        });
        workspaces[id] = workspace;
        return workspace;
    }

    private async Task OpenRemoteThread(string machine, string thread, long? position)
    {
        if (string.IsNullOrWhiteSpace(machine) || OperatingSystem.IsBrowser()) return;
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
        if (thread.Length > 0) WorkspaceFor(id).RequestThread(thread, position);
    }

    private JsonNode? LookupHost(string id) => paired.FirstOrDefault(host => (string?)host["host_id"] == id);
    private string HostName(string id)
    {
#if TCODE_BROWSER
        if (id.Length == 0 && Connection.ServingHostName is { Length: > 0 } name) return name;
#endif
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
        if (Group != group) { Arrangement = null; EnlargeMachine = false; }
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

    private IEnumerable<(string Host, string Id)> GroupThreads() =>
        Workspace.OrderedGroupThreads(members.Select(WorkspaceFor), GroupSearch);

    private IEnumerable<(Workspace Host, string Id)> GroupNavigation()
    {
        if (!GroupByProject || GroupSearch.Trim().Length != 0)
            return GroupThreads().Select(row => (WorkspaceFor(row.Host), row.Id));
        return members.Where(id => !collapsed.Contains(id)).Select(WorkspaceFor).SelectMany(host => host.VisibleThreads(true));
    }

    private Node GroupSidebar()
    {
        bool compact = Design.Compact;
        Node Choose(string icon, string label, Action<Workspace> run, int target = 24) => Dynamic(() =>
        {
            var available = members.Where(id => WorkspaceFor(id).CanCreateGroupThread).ToArray();
            return Design.IconButton(icon, locale.Get(label), () => { }, compact ? 16 : 14, target)
                .MenuFlyout(available.Select(id => MenuFlyoutItem(HostName(id), () =>
                {
                    SelectGroupHost(id);
                    run(WorkspaceFor(id));
                })).ToArray()).Visible(() => available.Length > 0);
        });
        var toolbar = Dynamic(() =>
        {
            var layout = Design.IconButton("layout-dashboard", locale.Get(GroupByProject ? "sidebar.layout_flat" : "sidebar.layout_grouped"),
                () => DevicePreferences.Save(JsonValue.Create(GroupByProject ? "flat" : "grouped"), "sidebar_layout"),
                compact ? 16 : 14, compact ? 44 : 24);
            string label = locale.Get(GroupByProject ? "sidebar.by_project" : "sidebar.recent");
            return compact ? SidebarChrome.Section(label, layout) : SidebarChrome.Section(label, layout,
                Choose("plus", "sidebar.create_thread", workspace => workspace.StartGroupThread()),
                Choose("folder-plus", "sidebar.add_project", workspace => workspace.AddGroupProject()));
        });
        Node Threads() => Show(() => GroupByProject && GroupSearch.Trim().Length == 0, () =>
            ScrollView(Column(For(() => members, id => id, id =>
                WorkspaceFor(id).GroupSection(HostName(id), () => SelectGroupHost(id), !collapsed.Contains(id), expand =>
                {
                    if (expand) collapsed.Remove(id); else collapsed.Add(id);
                    SaveWorkspace();
                })))).Grow(),
            () => List(GroupThreads, row => row.Host + "/" + row.Id, row =>
                WorkspaceFor(row.Host).GroupThreadRow(row.Id, HostName(row.Host), () => SelectGroupHost(row.Host))).Grow());
        void Settings() => WorkspaceFor(Selected).Page = "settings";
        var content = Column().AlignItems(Align.Stretch);
        if (compact)
            content.Add(SidebarChrome.PhoneTitle((string?)paired.FirstOrDefault(host => (string?)host["group_id"] == Group)?["group_name"]
                ?? (string?)LocalGroup?["name"] ?? locale.Get("mobile.threads"),
                Design.IconButton("monitor", locale.Get("hosts.title"), ShowMachines, 16, 44),
                Choose("plus", "mobile.new_thread", workspace => workspace.StartGroupThread(), 44),
                Design.IconButton("settings", locale.Get("settings.title"), Settings, 16, 44)));
        else content.Add(SidebarChrome.TitleBar(locale.Get("app.name")));
        content.Add(SidebarChrome.Search(locale.Get(compact ? "mobile.search_threads" : "sidebar.search"),
            () => GroupSearch, value => GroupSearch = value, null, locale.Get("palette.threads")));
        if (!compact) content.Add(SidebarChrome.Machine(locale.Get("hosts.title"), locale.Get("hosts.title"), ShowMachines, null));
        content.Add(toolbar);
        content.Add(Show(() => !compact && members.Any(id => WorkspaceFor(id).WaitingForGroupIndex), SidebarChrome.Loading,
            () => Column(Threads().Grow()).Padding(compact ? 0 : 8, 0).AlignItems(Align.Stretch).Grow()).Grow());
        if (compact) return content.Background(DesignWindow.CompactPageSurface).Grow();
        content.Add(SidebarChrome.Footer(locale.Get("settings.title"), Settings));
        return content.Width(Design.SidebarWidth);
    }

    private Node MachineRows()
    {
        var rows = Column().AlignItems(Align.Stretch).Gap(24);
        var groups = new Dictionary<string, string>();
        if (LocalGroup is { } local && (string?)local["id"] is { } localId)
            groups[localId] = (string?)local["name"] ?? localId;
        foreach (var h in paired)
            if (h["space_id"] == null && (string?)h["group_id"] is { } group)
                groups[group] = (string?)h["group_name"] ?? group;
        foreach (var (group, name) in groups)
        {
            var devices = GroupMembers(group).ToArray();
            var members = Column(Design.Compact ? CompactMachineGroup(group, name, devices) : MachineButton("users", name, () => ShowGroup(group))).AlignItems(Align.Stretch);
            foreach (var id in devices) members.Add(MachineRow(id, group));
            rows.Add(MachineSection("hosts.group_section", members));
        }
        var saved = paired.Where(h => h["space_id"] != null || h["group_id"] == null).ToArray();
        if (saved.Length > 0 || groups.Count == 0)
        {
            var list = Column().AlignItems(Align.Stretch);
            if (saved.Length == 0) list.Add(Text(locale.Get("hosts.empty")).FontSize(Design.Compact ? 14 : 12)
                .LineHeight(Design.Compact ? 20 : 16).Color(Design.Muted).Wrap().Padding(12, Design.Compact ? 16 : 12));
            foreach (var h in saved) list.Add(MachineRow(h["host_id"]!.ToString(), null));
            rows.Add(MachineSection("hosts.saved", list));
        }
        return rows;
    }

    private Node MachineRow(string id, string? group)
    {
        var active = id.Length > 0 ? workspaces.GetValueOrDefault(id) : null;
        Node DesktopRow() => MachineButton("monitor", HostName(id), () => ShowHost(id), active?.MachineStatus);
        if (id.Length == 0) return Design.Compact ? CompactMachineRow(id, []) : DesktopRow();
        var entries = new List<MachineAction>();
        if (active?.NeedsPairing == true)
            entries.Add(new MachineAction(locale.Get("hosts.pair_again"), OpenPair));
        bool hidden = hiddenMembers.Contains(id);
        if (group != null && LookupHost(id) is { } machine)
        {
            var local = workspaces.GetValueOrDefault("");
            var manager = local?.CanManageHosting == true && (string?)local.MachineGroup?["id"] == group
                ? local : workspaces.GetValueOrDefault(id);
            if (manager?.CanManageHosting == true)
                entries.Add(new MachineAction(locale.Get("machines.label.set"), () =>
                    _ = manager.EditMachineLabel(id, (string?)machine["name"] ?? id, (string?)machine["label"], ReadMachines)));
        }
        if (group != null && (hidden || !Design.Compact || open.Contains(id)))
            entries.Add(new MachineAction(locale.Get(hidden ? "hosts.include_in_group" : "hosts.disconnect"), () =>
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
            if (!Design.Compact || members.IndexOf(id) > 0)
                entries.Add(new MachineAction(locale.Get("hosts.move_up"), () => Move(-1), Enabled: () => members.IndexOf(id) > 0));
            if (!Design.Compact || members.IndexOf(id) + 1 < members.Count)
                entries.Add(new MachineAction(locale.Get("hosts.move_down"), () => Move(1), Enabled: () => members.IndexOf(id) + 1 < members.Count));
        }
        if (group == null && open.Contains(id))
            entries.Add(new MachineAction(locale.Get("hosts.disconnect"), () => CloseHost(id)));
        entries.Add(new MachineAction(locale.Get("hosts.forget"), () => _ = ForgetHost(id)));
        return Design.Compact ? CompactMachineRow(id, entries.ToArray()) : DesktopRow().ContextMenu(entries.Select(action => MenuFlyoutItem(action.Label, action.Run, isEnabled: action.Enabled)).ToArray());
    }

    private void CloseHost(string id)
    {
        if (id.Length == 0) return;
        if (Arrangement != null && workspaces.TryGetValue(id, out var closed) && Views(Arrangement).Contains(closed))
            CloseClient(closed, false);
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
        var lifetime = Unmounted;
        bool confirmed = await Workspace.ConfirmAction(this, machineScope, lifetime, locale.Get("settings.cancel"), title,
            locale.Get("hosts.forget_description"), locale.Get("hosts.forget"), danger: true).ConfigureAwait(false);
        if (!confirmed || lifetime.IsCancellationRequested) return;
        try
        {
            await Connection.ForgetAsync(id).ConfigureAwait(false);
            if (lifetime.IsCancellationRequested) return;
            window.Post(() =>
            {
                if (lifetime.IsCancellationRequested) return;
                CloseHost(id);
                order.Remove(id);
                collapsed.Remove(id);
                hiddenMembers.Remove(id);
                SaveWorkspace();
                _ = ReadMachines();
            });
        }
        catch (Exception error)
        {
            if (!lifetime.IsCancellationRequested)
                window.Post(() => { if (!lifetime.IsCancellationRequested) Failure = error.Message; });
        }
    }

    [State] private partial bool PairBusy { get; set; }
    [State] private partial bool PairNeedsAddress { get; set; }

    private CancellationTokenSource? pairing;
    private int invitationVersion;

    private void StopPairing()
    {
        var pending = pairing;
        pairing = null;
        pending?.Cancel();
        pending?.Dispose();
    }

    private void CancelPairing()
    {
        invitationVersion++;
        StopPairing();
        PairBusy = false;
    }

    private void ClosePair()
    {
        CancelPairing();
        PairPage = PairNeedsAddress = false;
        Invitation = Address = Failure = "";
    }

    private void EditInvitation(string value)
    {
        if (Invitation == value) return;
        CancelPairing();
        Invitation = value;
        PairNeedsAddress = false;
        Address = Failure = "";
    }

    private void EditAddress(string value)
    {
        if (Address == value) return;
        CancelPairing();
        Address = value;
        Failure = "";
    }

    private async Task Pair()
    {
        if (PairBusy || Unmounted.IsCancellationRequested) return;
        pairing = new CancellationTokenSource();
        int version = ++invitationVersion;
        PairBusy = true;
        Failure = "";
        var cancel = pairing.Token;
        Action finish;
        try
        {
            MobileDiagnostics.Record("pairing");
            string id = await pendingPair.PairAsync(Invitation.Trim(), string.IsNullOrWhiteSpace(Address) ? null : Address.Trim(),
                cancel).ConfigureAwait(false);
            if (cancel.IsCancellationRequested) return;
            MobileDiagnostics.Record("paired");
            await ReadMachines().ConfigureAwait(false);
            finish = () =>
            {
                ClosePair();
                workspaces.GetValueOrDefault(id)?.PairedAgain();
                if (LookupHost(id) is { } host && host["space_id"] == null && (string?)host["group_id"] is { } group)
                    ShowGroup(group, id);
                else ShowHost(id);
            };
        }
        catch (OperationCanceledException) when (cancel.IsCancellationRequested) { return; }
        catch (Exception ex)
        {
            MobileDiagnostics.Record("pairing-failed", ex);
            finish = () => PairFailed(ex.Message);
        }
        await ApplyOnWindow(cancel, () =>
        {
            if (version != invitationVersion) return;
            pairing?.Dispose();
            pairing = null;
            PairBusy = false;
            finish();
        }).ConfigureAwait(false);
    }

    private void PairFailed(string message)
    {
        PairNeedsAddress = message.StartsWith("could not connect to the machine: ", StringComparison.Ordinal);
        const string lost = "lost the connection to the machine: ";
        Failure = message switch
        {
            "local_network_denied" => locale.Get("device.failure.local_network_denied"),
            "Could not read the saved machines in hosts.json." => locale.Get("hosts.read_failed"),
            "Invalid Tcode invitation" => locale.Get("hosts.pair.bad_invite"),
            "invalid or expired invitation" => locale.Get("hosts.pair.rejected"),
            "pairing_disabled" => locale.Get("hosts.pair.disabled"),
            "already_member" => locale.Get("member.already_member"),
            "space_unavailable" => locale.Get("member.space_unavailable"),
            "the machine could not record the pairing; try again" => locale.Get("hosts.pair.busy"),
            _ when PairNeedsAddress && Address.Trim().Length == 0 => "",
            _ when PairNeedsAddress => locale.Get("hosts.pair.address_unreachable").Replace("%{address}", Address.Trim()),
            _ when message.StartsWith(lost, StringComparison.Ordinal) => locale.Get("hosts.pair.lost").Replace("%{reason}", message[lost.Length..]),
            _ when message.StartsWith("invalid pairing response: ", StringComparison.Ordinal) => locale.Get("hosts.pair.unconfirmed"),
            _ => message
        };
        if (!workspaces.TryGetValue(Selected, out var active) || active.Page != "hosts") Choosing = true;
    }

#if IOS || ANDROID
    private async Task ScanInvitation()
    {
        var lifetime = Unmounted;
        int version = ++invitationVersion;
        try
        {
            var link = await PairingCamera.Scan(locale.Get("mobile.cancel"), locale.Get("device.scan_hint")).ConfigureAwait(false);
            if (link == null) return;
            await ApplyOnWindow(lifetime, () =>
            {
                if (version != invitationVersion) return;
                EditInvitation(link);
                _ = Pair();
            });
        }
        catch (Exception error)
        {
            await ApplyOnWindow(lifetime, () =>
            {
                if (version != invitationVersion) return;
                Failure = error.Message is "no_camera" or "camera_denied" or "cannot_open" or "busy"
                    ? locale.Get("device.failure." + error.Message) : error.Message;
            });
        }
    }
#endif

    [State] private partial bool PairPage { get; set; }

    private static Node MachineButton(string icon, string label, Action select, string? status = null)
    {
        var title = Column(Text(label).FontSize(16).FontWeight(500).MaxLines(1)).AlignItems(Align.Stretch).Gap(2).Grow();
        if (status != null) title.Add(Text(status).FontSize(12).Color(Design.Muted).Wrap());
        return Row(Design.Icon(icon), title, Design.Icon("chevron-right", 14))
            .AlignItems(Align.Center).Gap(12).MinHeight(44).Padding(12, 8, 12, 8).Foreground(Design.Ink)
            .CornerRadius(10).Hover(style => style.Background(Design.Hover)).Clickable(select).AccessibleName(label);
    }

    private void OpenPair()
    {
        CancelPairing();
        Failure = Address = Invitation = "";
        PairNeedsAddress = false;
        PairPage = true;
    }

    private Node MachineSection(string key, Node body) => Design.Compact
        ? Column(Workspace.SettingsCaption(locale.Get(key)), Workspace.SettingsCard(body)).AlignItems(Align.Stretch)
        : Column(Text(locale.Get(key)).FontSize(12).FontWeight(500).Color(Design.Muted).Padding(12, 0, 0, 8),
            Column(body).AlignItems(Align.Stretch).Background(Design.Popover).Border(1, Design.Border).CornerRadius(10))
            .AlignItems(Align.Stretch);

    private Node Picker() => Column(
        Show(() => Design.Compact, () => Workspace.CompactNavigationBar(
            () => locale.Get(PairPage ? "hosts.pair.page_title" : "hosts.title"),
            () => locale.Get(PairPage ? "hosts.title" : previousMachinePage == "chat" ? "mobile.thread" : "mobile.threads"),
            () => { if (PairPage) ClosePair(); else ClosePicker(); }, () => PairPage || open.Contains(Selected),
            () => Show(() => !PairPage && open.Contains(Selected), () => Design.IconButton("search", locale.Get("sidebar.search"),
                () => WorkspaceFor(Selected).OpenHostSearch(), 16, 44))), () =>
        Stack(Row(Row(Show(() => PairPage,
                    () => Design.IconButton("arrow-left", locale.Get("settings.back"), ClosePair)),
                Text(() => locale.Get(PairPage ? "hosts.pair.page_title" : "hosts.title"))
                    .FontSize(16).FontWeight(500).Grow().Color(Design.Ink)).MaxWidth(768).Grow().AlignItems(Align.Center))
                .Padding(Design.Compact ? 16 : 24, 0).AlignItems(Align.Center).Justify(Justify.Center),
            Row(Show(() => open.Contains(Selected), () => Design.IconButton("close", locale.Get("hosts.close"), ClosePicker)),
                Design.Caption()).AlignSelf(Align.End, Align.Center).Padding(0, 0, 8, 0)).Height(52).AlignItems(Align.Stretch)),
        Show(() => Design.Compact && PairPage, CompactPairingPage, () => ScrollView(Row(Column(Show(() => PairPage, PairingPage, MachinesPage),
                    Text(() => Failure).FontSize(14).Color(Design.Negative).Wrap().Visible(() => Failure.Length > 0))
                .AlignItems(Align.Stretch).MaxWidth(768).Gap(12).Grow())
            .Justify(Justify.Center).Padding(Design.Compact ? 16 : 24, 24)).Grow()).Grow())
        .AlignItems(Align.Stretch).Foreground(Design.Ink).Background(Design.Compact ? DesignWindow.CompactPageSurface : DesignWindow.PageSurface).Grow()
        .OnPointerPressed(Design.MovePreeditCaret).OnKeyDown(e =>
        {
            if (e.Key != Key.Escape) return;
            if (PairPage) ClosePair();
            else if (open.Contains(Selected)) ClosePicker();
            e.Handled = true;
        });

    private Node MachinesPage()
    {
        var content = Column().AlignItems(Align.Stretch).Gap(24);
        if (!Mobile)
        {
            var local = Column(Design.Compact ? CompactMachineEntry(locale.Get("hosts.this_computer"), () => ShowHost(""),
                    open.Contains("") && Group.Length == 0 ? Design.Icon("check", 16).Foreground(Design.Muted) : null) :
                MachineButton("monitor", locale.Get("hosts.this_computer"), () => ShowHost("")))
                .AlignItems(Align.Stretch);
            if (!OperatingSystem.IsBrowser() && workspaces.TryGetValue("", out var workspace))
                local.Add(Show(() => !Design.Compact || workspace.CanManageHosting,
                    () => workspace.HostInvitation(() => { ShowHost(""); workspace.OpenRemoteSettings(); })));
            content.Add(MachineSection("hosts.this_machine_section", local));
        }
        if (!OperatingSystem.IsBrowser())
        {
            content.Add(Dynamic(MachineRows));
            string paste = locale.Get("hosts.pair.paste");
            content.Add(MachineSection("hosts.pair.title", Design.Compact ?
                CompactMachineEntry(paste, OpenPair, Design.Icon("chevron-right", 16).Foreground(Design.Muted)) :
                MachineButton("plus", paste, OpenPair)));
        }
        return content;
    }

    private Node PairingPage()
    {
        var invitation = TextField(() => Invitation, EditInvitation).AccessibleName(locale.Get("hosts.pair.invitation"))
            .Placeholder(locale.Get("hosts.pair.invitation_placeholder"));
        var connect = AccentButton(locale.Get("hosts.pair.action"), Pair).Enabled(() => !PairBusy && Invitation.Trim().Length > 0);
        var fields = Column(Text(locale.Get("hosts.pair.invitation")).FontSize(16).FontWeight(500),
            Text(locale.Get("hosts.pair.description")).Wrap().Color(Design.Muted).FontSize(Design.Compact ? 14 : 12))
            .AlignItems(Align.Stretch).Gap(8).Padding(12);
        fields.Add(Design.Compact ? Column(invitation, connect).AlignItems(Align.Stretch).Gap(8)
            : Row(invitation.Grow(), connect).AlignItems(Align.Center).Gap(8));
#if IOS || ANDROID
        fields.Add(SubtleButton(locale.Get("hosts.pair.scan"), ScanInvitation));
#endif
        fields.Add(Show(() => PairBusy, () => Text(locale.Get("hosts.pair.connecting")).Wrap().Color(Design.Muted)));
        fields.Add(Show(() => PairNeedsAddress || Address.Length > 0, () =>
            Column(Text(locale.Get("hosts.pair.address")).FontSize(16),
                Text(locale.Get("hosts.pair.address_description")).Wrap().FontSize(12).Color(Design.Muted),
                TextField(() => Address, EditAddress).AccessibleName(locale.Get("hosts.pair.address"))
                    .Placeholder(locale.Get("hosts.pair.address_placeholder"))).AlignItems(Align.Stretch).Gap(4)));
        return Column(fields).AlignItems(Align.Stretch).CornerRadius(10).Border(1, Design.Border).Background(Design.Popover);
    }
}
