using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Theming;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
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

    private Node DeviceChoice(string label, string path, string[] options, string[] labels)
    {
        string Selected()
        {
            _ = SettingsRevision;
            var current = DevicePreferences.Read(path)?.ToString();
            return current != null && options.Contains(current) ? current : options[0];
        }
        var selector = ComboBox(Selected, option => DevicePreferences.Save(option, path), () => options,
            value => value, option => L(labels[Array.IndexOf(options, option)]));
        return SettingRow(label, selector.Width(182).FontSize(Design.Compact ? 16 : 14)
            .AccessibleName(L(label)).TestId("device-" + path));
    }

    private static string DefaultDeviceName =>
#if TCODE_BROWSER
        Connection.BrowserDeviceName;
#else
        Environment.MachineName;
#endif

    private Node DeviceField(string key, string current, string placeholder, Action<string> apply, float width, bool fillCompactRow = false)
    {
        bool device = key == "settings.device_name.title";
        var field = TextField(current).Placeholder(placeholder).AccessibleName(L(key)).ClearButton(false).FontSize(14);
        string saved = current;
        string DeviceName() => DevicePreferences.Read("device_name")?.ToString() ?? DefaultDeviceName;
        void Commit()
        {
            if (field.IsComposing || field.Text == saved) return;
            var text = field.Text.Trim();
            apply(text);
            field.Text = saved = device ? DeviceName() : text;
        }
        if (device) Effect.Start(() =>
        {
            _ = SettingsRevision;
            if (!field.IsComposing && field.Text == saved) field.Text = saved = DeviceName();
        });
        field.OnFocusChanged(focused => { if (!focused) Commit(); });
        field.OnKeyDown(e =>
        {
            if (e.Key != Key.Enter || field.IsComposing) return;
            Commit();
            e.Handled = true;
        });
        if (fillCompactRow && Design.Compact) field.Height(44).AlignSelf(Align.Stretch);
        else field.Width(width);
        Node? reset = !device ? null : Show(() => { _ = SettingsRevision; return DevicePreferences.Read("device_name") != null; }, () =>
            Design.IconButton("undo", L("settings.reset_item"), () =>
            {
                DevicePreferences.Save(null, "device_name");
                field.Text = saved = DeviceName();
            }, 12, 20).TestId("device-name-reset"));
        return SettingRow(key, field, reset);
    }

    private Node AttachmentLimitField()
    {
        const string key = "settings.remote_attachment_limit.title";
        bool legacyZero = DevicePreferences.RemoteAttachmentLimit == 0;
        NumberBoxNode box = null!;
        box = FluentUI.NumberBox(() =>
        {
            _ = SettingsRevision;
            return DevicePreferences.RemoteAttachmentLimit;
        }, value =>
        {
            if (value >= 1 && double.IsInteger(value) && uint.TryParse(box.Field.Text.Trim(), out var typed) &&
                (typed > 0 || legacyZero))
                DevicePreferences.Save((uint)value, "remote_attachment_limit_mib");
        }, minimum: legacyZero ? 0 : 1, maximum: uint.MaxValue, numberFormat: "0");
        box.Field.AccessibleName(L(key)).TestId("device-attachment-limit");
        var reset = Show(() => { _ = SettingsRevision; return DevicePreferences.Read("remote_attachment_limit_mib") != null; }, () =>
            Design.IconButton("undo", L("settings.reset_item"),
                () => DevicePreferences.Save(null, "remote_attachment_limit_mib"), 12, 20).TestId("device-limit-reset"));
        return SettingRow(key, box.Width(200), reset);
    }

    private Node NotificationSetting()
    {
        bool Enabled()
        {
            _ = SettingsRevision;
            return DevicePreferences.Read("system_notifications") is JsonValue value &&
                value.TryGetValue<bool>(out var enabled) && enabled;
        }
        void Save(bool enabled) => DevicePreferences.Save(enabled, "system_notifications");
        return SettingToggle("settings.system_notifications.title", Enabled, Save, includeLabel: true,
            reset: Show(Enabled, () => Design.IconButton("undo", L("settings.reset_item"), () => Save(false), 12, 20)
                .TestId("device-notifications-reset")));
    }

    private Node DeviceSettings() => Column(
#if TCODE_BROWSER
        WebSession(),
#endif
        SettingGroup("settings.appearance_section",
            DeviceChoice("settings.language.title", "language", ["system", "en", "zh-CN", "ja"],
                ["settings.language.system", "settings.language.english", "settings.language.chinese", "settings.language.japanese"]),
            DeviceChoice("settings.theme.title", "appearance", ["system", "light", "dark"],
                ["settings.theme.system", "settings.theme.light", "settings.theme.dark"])),
        SettingGroup("settings.device_section",
            DeviceField("settings.device_name.title", (string?)DevicePreferences.Read("device_name") ?? DefaultDeviceName,
                L("settings.device_name.placeholder"), v => DevicePreferences.Save(OptionalValue(v), "device_name"), 240, fillCompactRow: true),
            AttachmentLimitField(),
            Show(() => !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS() && !OperatingSystem.IsBrowser(),
                NotificationSetting)))
        .AlignItems(Align.Stretch).Gap(24);
}
