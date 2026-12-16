using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

internal readonly record struct SettingsAccess(bool ConnectedScope, bool Operate, bool DesktopHosting,
    bool Remote, bool Browser, bool LocalPermissions)
{
    internal bool AdvancedExpanded => !Remote || LocalPermissions;

    internal bool Includes(string section) => section switch
    {
        "settings.general" => true,
        "settings.archived" => ConnectedScope,
        _ when !Operate => false,
        "settings.remote" or "settings.spaces" or "settings.group" => DesktopHosting || Browser,
        "settings.traverse" => DesktopHosting,
        "settings.machine_spaces" => Remote && !Browser,
        "settings.browser" => !Browser,
        "settings.threads" or "settings.projects_section" or "settings.providers" or "control.title" or
            "settings.plugins" or "collaboration.title" or "collaborations.title" or "settings.usage" or
            "settings.computer_use" or "settings.source_control" or "settings.maintenance" => true,
        _ => false
    };
}

public sealed partial class Workspace
{
    internal Func<Workspace?>? DeviceHost { get; init; }

    private Workspace? DeviceWorkspace => IsLocalHost || OperatingSystem.IsBrowser() ? this : DeviceHost?.Invoke();

    private SettingsAccess Access
    {
        get
        {
            _ = SettingsRevision;
            var local = DeviceWorkspace;
            if (local != null && local != this) _ = local.SettingsRevision;
            return new(Scope != null, !ViewOnly && Field(Scope, "type") == "full",
                !DesignWindow.MobileLayout && local is { IsMounted: true, ViewOnly: false },
                !IsLocalHost || DesignWindow.MobileLayout, OperatingSystem.IsBrowser(), OperatingSystem.IsMacOS());
        }
    }

    private string SectionTitle(string key) => L(key == "settings.machine_spaces" ? "settings.spaces" : key);

    private IReadOnlyList<Workspace> SettingsHosts()
    {
        var choices = new List<Workspace>();
        foreach (var host in ProjectPickerHosts?.Invoke() ?? [this])
        {
            _ = host.SettingsRevision;
            if (host.IsMounted && (host == this || host.Online) && Field(host.Scope, "type") == "full") choices.Add(host);
        }
        return choices;
    }

    private string SettingsHostName() => HostLabel?.Invoke() ??
        (string?)Settings?["remote_host_name"] ?? (string?)Hosting?["host_name"] ??
        (IsLocalHost ? L("hosts.this_computer") : HostId);

    private void SwitchSettingsHost(Workspace target)
    {
        if (Page != "settings" || !HostIsVisible || target == this || !SettingsHosts().Contains(target)) return;
        string section = target.Access.Includes(SettingsSection) ? SettingsSection : "settings.general";
        bool detail = SettingsDetail;
        target.ActivateForNotification?.Invoke();
        if (!target.HostIsVisible) return;
        target.Page = "settings";
        target.SetSettingsSection(section);
        target.SettingsDetail = detail;
    }

    private Node MachineSettingsCaption(bool compact)
    {
        string Label()
        {
            _ = SettingsRevision;
            return L("settings.machine_settings").Replace("%{name}", SettingsHostName());
        }
        MenuEntry[] Choices() => SettingsHosts().Select(host =>
            RadioMenuFlyoutItem(host.SettingsHostName(), () => host == this,
                WindowMenuAnchor.Action(window, () => SwitchSettingsHost(host)))).ToArray();

        return Show(() => SettingsHosts().Count > 1, () =>
            Row(Text(Label).FontSize(12).MaxLines(1).Color(Design.Muted).MinWidth(0),
                Design.Icon("chevron-down", 14).Foreground(Design.Muted)).AlignItems(Align.Center).Gap(5)
                .Padding(12, 0).Height(compact ? 44 : 28).CornerRadius(7).Hover(s => s.Background(Design.Hover))
                .Role(SemanticRole.Button).Focusable().AccessibleName(L("settings.choose_host"))
                .MenuFlyout(Choices).TestId("settings-host-selector"),
            () => Dynamic(() =>
            {
                _ = SettingsRevision;
                string? name = (string?)Settings?["remote_host_name"] ?? (string?)Hosting?["host_name"] ?? HostLabel?.Invoke();
                string title = Field(Scope, "type") == "space" && !string.IsNullOrEmpty(name)
                    ? name : !string.IsNullOrEmpty(name) ? L("settings.machine_settings").Replace("%{name}", name) :
                        L("settings.machine_settings_fallback");
                return SettingsCaption(title).TestId("settings-machine-caption");
            }));
    }
}
