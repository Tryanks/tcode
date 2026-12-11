using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private bool triedNavigation;
    private readonly HashSet<string> waitingThreads = new();
    private readonly Dictionary<string, SystemNotification> approvalNotices = new();
    internal Action? ActivateForNotification { get; set; }

    private void ObserveDevicePreferences()
    {
        DevicePreferences.Changed += OnChanged;
        Unmounted.Register(() =>
        {
            DevicePreferences.Changed -= OnChanged;
            foreach (var notice in approvalNotices.Values) notice.Withdraw();
        });
        ApplyDevicePreferences();

        void OnChanged() => window.Post(() =>
        {
            if (Unmounted.IsCancellationRequested) return;
            ApplyDevicePreferences();
            SettingsRevision++;
        });
    }

    private void ApplyDevicePreferences()
    {
        string? saved = DevicePreferences.Read("language")?.ToString();
        if (language != saved)
        {
            language = saved;
            locale = new Locale(saved);
            LanguageRevision++;
        }
        var theme = DevicePreferences.Read("appearance")?.ToString() switch
        {
            "dark" => ThemeMode.Dark, "light" => ThemeMode.Light, _ => ThemeMode.System
        };
        if (AppTheme.Mode != theme) AppTheme.Mode = theme;
        if (DevicePreferences.Error is { } issue) Error = issue;
    }

    private void AdoptDevicePreferences()
    {
        if (Settings == null || (!IsLocalHost && !OperatingSystem.IsBrowser() && !OperatingSystem.IsIOS() && !OperatingSystem.IsAndroid())) return;
        foreach (var (key, host, fallback) in new[]
        {
            ("appearance", "theme_mode", "system"), ("language", "language", "system"), ("sidebar_layout", "sidebar_layout", "flat")
        })
            if (DevicePreferences.Read(key) == null) DevicePreferences.Save((string?)Settings[host] ?? fallback, key);
        if (DevicePreferences.Read("sidebar_collapsed") == null)
            DevicePreferences.Save((bool?)Settings["sidebar_collapsed"] ?? false, "sidebar_collapsed");
        ApplyDevicePreferences();
    }

    private void ObserveApprovalNotifications(string? kind)
    {
        if (kind is not ("index_snapshot" or "index_activities_changed" or "index_summary_replaced" or "index_remove_session" or "scope_snapshot")) return;
        var next = Common.Activity is JsonObject activities
            ? activities.Where(kv => (bool?)kv.Value?["waiting_for_approval"] == true && Common.Sessions.ContainsKey(kv.Key))
                .Select(kv => kv.Key).ToHashSet()
            : new HashSet<string>();
        var enabled = DevicePreferences.Read("system_notifications") is JsonValue v && v.TryGetValue<bool>(out var on) && on;
        foreach (var existing in approvalNotices.Keys.Where(id => !enabled || !next.Contains(id)).ToArray())
        {
            approvalNotices[existing].Withdraw();
            approvalNotices.Remove(existing);
        }
        if (enabled && !window.IsFocused && SystemNotification.IsSupported)
        {
            foreach (var id in next.Except(waitingThreads))
            {
                var meta = ThreadMeta(id)!;
                approvalNotices[id] = SystemNotification.Show((string?)meta["title"] ?? id,
                    L("attention.waiting").Replace("%{harness}", ProviderTitle((string?)meta["provider"] ?? "")), () =>
                    {
                        if (Unmounted.IsCancellationRequested || ThreadMeta(id) == null) return;
                        window.Show();
                        if (window.State == WindowState.Minimized) window.Restore();
                        window.Activate();
                        ActivateForNotification?.Invoke();
                        SelectSession(id);
                    });
            }
        }
        waitingThreads.Clear();
        waitingThreads.UnionWith(next);
    }

    private static bool PersistNavigation => OperatingSystem.IsIOS() || OperatingSystem.IsAndroid();

    private void RestoreDeviceNavigation()
    {
        if (!PersistNavigation || triedNavigation || !HostIsVisible) return;
        triedNavigation = true;
        var saved = DevicePreferences.Read("navigation");
        var thread = saved?["thread"];
        var host = (string?)(thread?["host"] ?? saved?["host_id"]) ?? "local";
        if (host != (HostId.Length == 0 ? "local" : HostId)) return;
        string? id = (string?)(thread?["session_id"] ?? saved?["session_id"]);
        if (id == null || Common.Sessions.GetValueOrDefault(id) == null) return;
        var route = Entries(saved?["history"]).LastOrDefault()?.ToString();
        if (route is not ("thread" or "panel" or "pull_request")) return;
        SelectSession(id);
        if (route == "panel") ShowPanePage("tools");
    }

    private void SaveDeviceNavigation(string id, string screen)
    {
        if (!PersistNavigation || id.Length == 0 || !HostIsVisible) return;
        string host = HostId.Length == 0 ? "local" : HostId;
        DevicePreferences.Save(new JsonObject { ["host"] = host, ["session_id"] = id }, "navigation", "thread");
        DevicePreferences.Save(screen == "tools" ? new JsonArray("threads", "thread", "panel")
            : new JsonArray("threads", "thread"), "navigation", "history");
    }

    private Node DeviceChoice(string label, string path, string[] options, string[] labels) => SettingRow(label,
        ComboBox(() => { _ = SettingsRevision; return DevicePreferences.Read(path)?.ToString() ?? options[0]; },
            value => DevicePreferences.Save(value, path), () => options, key => key,
            key => Array.IndexOf(options, key) is int i && i >= 0 ? L(labels[i]) : key).AccessibleName(L(label)).Width(182).Height(32));

    private Node DeviceField(string key, string current, string placeholder, Action<string> apply, float width)
    {
        var field = TextField(current).Placeholder(placeholder).AccessibleName(L(key)).Height(32).Width(width);
        string saved = current;
        void Commit()
        {
            if (field.Text == saved) return;
            saved = field.Text;
            apply(saved);
        }
        field.OnFocusChanged(focused => { if (!focused) Commit(); });
        field.OnKeyDown(e => { if (e.Key == Key.Enter) { Commit(); e.Handled = true; } });
        return SettingRow(key, field);
    }

    private Node DeviceSettings() => Column(
        SettingGroup("settings.appearance_section",
            DeviceChoice("settings.language.title", "language", ["system", "en", "zh-CN", "ja"],
                ["settings.language.system", "settings.language.english", "settings.language.chinese", "settings.language.japanese"]),
            DeviceChoice("settings.theme.title", "appearance", ["system", "light", "dark"],
                ["settings.theme.system", "settings.theme.light", "settings.theme.dark"])),
        SettingGroup("settings.device_section",
            DeviceField("settings.device_name.title", (string?)DevicePreferences.Read("device_name") ?? (OperatingSystem.IsBrowser() ? L("settings.device_name.placeholder") : Environment.MachineName),
                L("settings.device_name.placeholder"), v => DevicePreferences.Save(OptionalValue(v), "device_name"), 240),
            SettingRow("settings.remote_attachment_limit.title", NumberBox(() =>
            {
                _ = SettingsRevision;
                return DevicePreferences.RemoteAttachmentLimit;
            }, n =>
            {
                if (double.IsNaN(n)) DevicePreferences.Save(null, "remote_attachment_limit_mib");
                else DevicePreferences.Save((int)n, "remote_attachment_limit_mib");
            }, minimum: 1, maximum: int.MaxValue, numberFormat: "0").Width(96).Height(32)
                .AccessibleName(L("settings.remote_attachment_limit.title"))),
            Show(() => !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS() && !OperatingSystem.IsBrowser(), () => SettingRow("settings.system_notifications.title",
                SettingToggle("settings.system_notifications.title", () =>
                {
                    _ = SettingsRevision;
                    return (bool?)DevicePreferences.Read("system_notifications") == true;
                }, v => DevicePreferences.Save(v, "system_notifications"))))))
        .AlignItems(Align.Stretch).Gap(24);
}
