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

    private static bool PersistNavigation => DesignWindow.MobileLayout && !OperatingSystem.IsBrowser();

    private void RestoreDeviceNavigation()
    {
        if (!PersistNavigation || triedNavigation || !HostIsVisible) return;
        triedNavigation = true;
        var saved = DevicePreferences.Read("navigation");
        var thread = saved?["thread"];
        var host = (string?)(thread?["host"] ?? saved?["host_id"]) ?? "local";
        if (host != (HostId.Length == 0 ? "local" : HostId)) return;
        string? id = (string?)(thread?["session_id"] ?? saved?["session_id"]);
        if (id == null) return;
        if (!Common.Sessions.TryGetValue(id, out var session) || session["archived_at"] != null)
        {
            SaveDeviceNavigation("", "threads");
            return;
        }
        var route = Entries(saved?["history"]).Select(entry => entry.ToString())
            .LastOrDefault(route => route is "threads" or "thread" or "panel" or "hosts");
        if (route is not ("thread" or "panel")) return;
        SelectSession(id);
        if (route == "panel") OpenCompactPanels();
    }

    private void SaveDeviceNavigation(string id, string screen)
    {
        if (!PersistNavigation || !HostIsVisible || id.Length == 0 && screen != "threads") return;
        string host = HostId.Length == 0 ? "local" : HostId;
        var snapshot = DevicePreferences.Read("navigation") as JsonObject ?? new JsonObject();
        snapshot.Remove("host_id");
        snapshot.Remove("session_id");
        snapshot["history"] = screen switch
        {
            "tools" => new JsonArray("threads", "thread", "panel"),
            "threads" => new JsonArray("threads"),
            _ => new JsonArray("threads", "thread")
        };
        snapshot["panel"] ??= "diff";
        if (id.Length == 0) snapshot.Remove("thread");
        else snapshot["thread"] = new JsonObject { ["host"] = host, ["session_id"] = id };
        DevicePreferences.Save(snapshot, "navigation");
    }

    private Node DeviceChoice(string label, string path, string[] options, string[] labels)
    {
        string Selected()
        {
            _ = SettingsRevision;
            int index = Array.IndexOf(options, DevicePreferences.Read(path)?.ToString() ?? options[0]);
            return L(labels[Math.Max(0, index)]);
        }
        var choices = options.Select((option, i) => MenuFlyoutItem(L(labels[i]), () => DevicePreferences.Save(option, path))).ToArray();
        var selector = Row(Text(Selected).FontSize(Design.Compact ? 16 : 14).Grow(),
                Design.Icon("chevron-down", Design.Compact ? 16 : 12).Foreground(Design.Muted))
            .Width(182).Height(32).AlignItems(Align.Center).Padding(10, 0).CornerRadius(8).Border(1, Design.Border)
            .Hover(v => v.Background(Design.Hover)).Clickable(() => {}).Focusable().MenuFlyout(choices).AccessibleName(L(label));
        return SettingRow(label, selector);
    }

    private static string DefaultDeviceName =>
#if TCODE_BROWSER
        Connection.BrowserDeviceName;
#else
        Environment.MachineName;
#endif

    private Node DeviceField(string key, string current, string placeholder, Action<string> apply, float width, bool fillCompactRow = false)
    {
        var field = TextField(current).Placeholder(placeholder).AccessibleName(L(key)).ClearButton(false)
            .Border(0, Color.Transparent).Background(Color.Transparent).Padding(10, 0).FontSize(14).Grow();
        string saved = current;
        void Commit()
        {
            if (field.Text == saved) return;
            saved = field.Text;
            apply(saved);
        }
        field.OnFocusChanged(focused => { if (!focused) Commit(); });
        field.OnKeyDown(e => { if (e.Key == Key.Enter) { Commit(); e.Handled = true; } });
        bool compact = fillCompactRow && Design.Compact;
        var control = Row(field).Height(compact ? 44 : 32).AlignItems(Align.Stretch)
            .Background(Design.Canvas).Border(1, Design.Input).CornerRadius(8).Clip();
        if (compact) control.AlignSelf(Align.Stretch).Background(() => window.Theme.Get(Design.Canvas).WithAlpha(1));
        else control.Width(width);
        Node? reset = key != "settings.device_name.title" ? null : Show(() => { _ = SettingsRevision; return DevicePreferences.Read("device_name") != null; }, () =>
            Design.IconButton("undo", L("settings.reset_item"), () =>
            {
                DevicePreferences.Save(null, "device_name");
                field.Text = saved = DefaultDeviceName;
            }, 12, 16));
        return SettingRow(key, control, reset);
    }

    private Node AttachmentLimitField()
    {
        const string key = "settings.remote_attachment_limit.title";
        var field = TextField(DevicePreferences.RemoteAttachmentLimit.ToString()).AccessibleName(L(key)).ClearButton(false)
            .Background(Color.Transparent).Border(0, Color.Transparent).Padding(10, 0).FontSize(14).Grow();
        string saved = field.Text;
        void Commit()
        {
            if (field.Text == saved) return;
            string input = field.Text.Trim();
            if (input.Length == 0) DevicePreferences.Save(null, "remote_attachment_limit_mib");
            else if (int.TryParse(input, out var n) && n >= 1) DevicePreferences.Save(n, "remote_attachment_limit_mib");
            field.Text = saved = DevicePreferences.RemoteAttachmentLimit.ToString();
        }
        void Step(int sign)
        {
            long current = int.TryParse(field.Text, out var n) ? n : DevicePreferences.RemoteAttachmentLimit;
            field.Text = Math.Clamp(current + sign, 1, int.MaxValue).ToString();
            Commit();
        }
        field.OnKeyDown(e =>
        {
            if (e.Key == Key.Enter) Commit();
            else if (e.Key.Named == NamedKey.ArrowUp) Step(1);
            else if (e.Key.Named == NamedKey.ArrowDown) Step(-1);
            else return;
            e.Handled = true;
        });
        field.OnFocusChanged(focused => { if (!focused) Commit(); });
        var buttons = Column(Design.IconButton("chevron-up", L(key) + " +", () => Step(1), 11, 14),
            Design.IconButton("chevron-down", L(key) + " −", () => Step(-1), 11, 14)).Justify(Justify.Center).Width(16);
        var control = Row(field, buttons).Width(96).Height(Design.Compact ? 44 : 32).AlignItems(Align.Stretch).Border(1, Design.Input)
            .Background(() => Design.Compact ? window.Theme.Get(Design.Canvas).WithAlpha(1) : window.Theme.Get(Design.Canvas)).CornerRadius(8).Clip();
        var reset = Show(() => { _ = SettingsRevision; return DevicePreferences.Read("remote_attachment_limit_mib") != null; }, () =>
            Design.IconButton("undo", L("settings.reset_item"), () => { DevicePreferences.Save(null, "remote_attachment_limit_mib");
                field.Text = saved = DevicePreferences.RemoteAttachmentLimit.ToString(); }, 12, 16));
        return SettingRow(key, control, reset);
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
            Show(() => !OperatingSystem.IsAndroid() && !OperatingSystem.IsIOS() && !OperatingSystem.IsBrowser(), () =>
                SettingToggle("settings.system_notifications.title", () =>
                {
                    _ = SettingsRevision;
                    return (bool?)DevicePreferences.Read("system_notifications") == true;
                }, v => DevicePreferences.Save(v, "system_notifications"), includeLabel: true))))
        .AlignItems(Align.Stretch).Gap(24);
}
