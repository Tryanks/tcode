using System.Globalization;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial string SettingsSection { get; set; } = "settings.general";

    [State] private partial long SettingsRevision { get; set; }
    private JsonNode? diskUsage;

    private void OnSettingsEvent(JsonNode envelope)
    {
        string? kind = (string?)envelope["event"]?["type"];
        switch (kind)
        {
            case "scope_snapshot":
                ArchivePage = ControlActivity = null;
                archiveRequest++;
                if (!HasHostSettings) SettingsSection = "settings.general";
                projectMoves = null;
                diskUsage = null;
                SelectedProfile = null;
                ExpandedSpace = null;
                PermissionScopeReady();
                break;
            case "disk_usage_replaced":
                diskUsage = envelope["event"]?["content"];
                break;
            case "project_moves_replaced":
                if ((string?)Scope?["type"] != "full" || ViewOnly) return;
                projectMoves = envelope["event"]?["content"];
                break;
            case "index_summary_replaced":
            case "index_snapshot":
                if (Page == "settings" && SettingsSection == "settings.archived" &&
                    ArchivePage?["revision"]?.ToString() != envelope["event"]?["content"]?["archived_revision"]?.ToString())
                    _ = LoadArchive();
                break;
            case "index_upsert_project":
            case "index_remove_project":
            case "settings_snapshot":
            case "settings_replaced":
            case "providers_replaced":
            case "provider_usage_changed":
            case "hosting_replaced":
                break;
            default: return;
        }
        SettingsRevision++;
    }

    private void SetSettingsSection(string section)
    {
        SettingsSection = section;
        if (section == "settings.archived") { ArchiveOffset = 0; _ = LoadArchive(); }
        if (section == "settings.projects_section" && !ViewOnly && (string?)Scope?["type"] == "full") Subscribe("project_moves");
        else Unsubscribe("project_moves");
        if (section == "settings.maintenance") Subscribe("disk_usage");
        else Unsubscribe("disk_usage");
        if (section == "settings.computer_use") _ = ReadComputerPermissions();
        if (section == "settings.providers" && Providers?["providers_checked_at"] == null)
            Command("refresh_provider_status");
    }

    private static readonly string[] SettingsSections =
    [
        "settings.general", "settings.projects_section", "settings.providers", "settings.usage",
        "settings.plugins", "control.title", "collaboration.title", "settings.source_control", "settings.browser", "settings.computer_use", "settings.remote",
        "settings.spaces", "settings.group", "settings.archived", "settings.maintenance"
    ];

    private Node SettingsView() => Column(
        Row(Text(L("settings.title")).FontSize(24).Grow(), Button(L("settings.back"), OpenConversation)),
        ComboBox(() => SettingsSection, SetSettingsSection,
            () => { _ = SettingsRevision; return HasHostSettings ? SettingsSections : ["settings.general"]; }, key => key, L).AccessibleName(L("settings.title")),
        ScrollView(Dynamic(() => SettingsSection switch
        {
            "control.title" => ControlSettings(),
            "settings.plugins" => PluginSettings(),
            "collaboration.title" => CollaborationSettings(),
            "settings.projects_section" => ProjectSettings(),
            "settings.providers" => ProviderSettings(),
            "settings.usage" => UsageSettings(),
            "settings.browser" => BrowserSettings(),
            "settings.computer_use" => ComputerSettings(),
            "settings.source_control" => SourceControlSettings(),
            "settings.remote" => RemoteSettings(),
            "settings.spaces" => SpaceSettings(),
            "settings.group" => GroupSettings(),
            "settings.archived" => ArchivedSettings(),
            "settings.maintenance" => MaintenanceSettings(),
            _ => GeneralSettings()
        })).Enabled(() =>
        {
            _ = SettingsRevision;
            return SettingsSection == "settings.general" || HasHostSettings;
        }).Grow()
    ).Gap(12).Padding(16).Grow();

    private JsonNode? ReadSetting(string path)
    {
        _ = SettingsRevision;
        JsonNode? node = Settings;
        foreach (string field in path.Split('.'))
            node = node?[field];
        return node;
    }

    private static JsonObject SettingsTag(string kind, JsonNode? value = null)
    {
        JsonObject tag = new() { ["type"] = kind };
        if (value != null)
            tag["content"] = value;
        return tag;
    }

    private void PatchSetting(string name, JsonNode? value) =>
        Command("patch_settings", new() { ["patch"] = new JsonObject { ["type"] = name, ["content"] = value } });

    private static string? OptionalValue(string value) => string.IsNullOrWhiteSpace(value) ? null : value.Trim();

    private Node SettingSwitch(string labelKey, string path, string patch, bool fallback = false, bool inverse = false) =>
        ToggleSwitch(L(labelKey), () => (ReadSetting(path)?.GetValue<bool>() ?? fallback) ^ inverse,
            value => PatchSetting(patch, value ^ inverse));

    private Node SettingChoice(string labelKey, string path, string patch, string fallback,
        params (string Value, string Label)[] choices)
    {
        return Column(Text(L(labelKey)),
            ComboBox(() => ReadSetting(path)?.ToString() ?? fallback, v => PatchSetting(patch, OptionalValue(v)),
                () => choices.Select(pair => pair.Value), key => key,
                key => L(choices.First(pair => pair.Value == key).Label)).AccessibleName(L(labelKey))).Gap(4);
    }

    private async Task<bool> Form(string title, Node content, string action = "settings.auto_settle.save")
    {
        return await Dialog.Show(this, new ContentDialog
        {
            Title = title,
            Content = () => content,
            PrimaryButtonText = L(action),
            CloseButtonText = L("settings.cancel")
        }) == ContentDialogResult.Primary;
    }

    private async Task EditValue(string label, string current, Action<string> save, bool secret = false)
    {
        var field = (secret ? PasswordBox() : TextField(current)).AccessibleName(label);
        if (await Form(label, field))
            save(field.Text);
    }

    private async Task ConfirmSetting(string title, string message, string actionKey, Action action)
    {
        if (await Dialog.Show(this, new ContentDialog
        {
            Title = title, Content = () => Text(message).Wrap(),
            PrimaryButtonText = L(actionKey), CloseButtonText = L("settings.cancel")
        }) == ContentDialogResult.Primary)
            action();
    }

    private Node StringSetting(string labelKey, string path, string patch) =>
        Row(Text(() => L(labelKey) + "  " + (ReadSetting(path)?.ToString() ?? "")).Wrap().Grow(),
            Button(L("settings.auto_settle.edit"), async ct =>
                await EditValue(L(labelKey), ReadSetting(path)?.ToString() ?? "",
                    value => PatchSetting(patch, OptionalValue(value))))).Gap(8);

    private bool HasHostSettings => Online && !ViewOnly && (string?)Scope?["type"] == "full";

    private Node GeneralSettings() => Column(DeviceSettings(), Show(() => { _ = SettingsRevision; return HasHostSettings; }, GeneralHostSettings)).Gap(12);

    private Node GeneralHostSettings() => Column(
        SettingSwitch("settings.word_wrap.title", "word_wrap_diffs", "word_wrap_diffs"),
        SettingSwitch("settings.delete_confirmation.title", "skip_delete_confirmation", "skip_delete_confirmation", inverse: true),
        SettingSwitch("settings.scroll_to_latest_on_send.title", "scroll_to_latest_on_send", "scroll_to_latest_on_send", true),
        SettingSwitch("settings.shorten_long_commands.title", "shorten_long_commands", "shorten_long_commands", true),
        SettingSwitch("settings.live_command_panel.title", "live_command_panel_disabled", "live_command_panel_disabled", inverse: true),
        SettingSwitch("settings.provider_updates.title", "provider_update_checks_disabled", "provider_update_checks_disabled", inverse: true),
        SettingSwitch("settings.inactive_frame_throttle.title", "inactive_frame_throttle_disabled", "inactive_frame_throttle_disabled", inverse: true),
        SettingSwitch("settings.background_commands_on_steer.title", "background_commands_on_steer", "background_commands_on_steer"),
        SettingSwitch("settings.resume_on_limit_reset.title", "resume_on_limit_reset", "resume_on_limit_reset", true),
        SettingSwitch("settings.auto_settle.on_merge", "auto_settle_on_merge", "auto_settle_on_merge"),
        Button(L("settings.auto_settle.days"), async ct =>
            await EditValue(L("settings.auto_settle.days"), ReadSetting("auto_settle_after_days")?.ToString() ?? "", value =>
            {
                if (string.IsNullOrWhiteSpace(value)) PatchSetting("auto_settle_after_days", null);
                else if (double.TryParse(value, NumberStyles.Float, CultureInfo.CurrentCulture, out double days) && days is >= 1 and <= 90)
                    PatchSetting("auto_settle_after_days", days);
                else Error = L("settings.auto_settle.days_description");
            })),
        StringSetting("settings.new_project_dir.title", "new_project_dir", "new_project_dir"),
        SettingChoice("settings.project_start_dir.title", "project_start", "project_start", "home",
            ("home", "settings.project_start_dir.home"), ("new_project_dir", "settings.project_start_dir.new_project_dir"),
            ("custom", "settings.project_start_dir.custom")),
        StringSetting("settings.project_start_dir.custom_title", "project_start_custom", "project_start_custom")
    ).Gap(12);

    private Node BrowserSettings() => Column(
        SettingSwitch("browser.enable.title", "browser.enabled", "browser_enabled", true),
        StringSetting("browser.home_url.title", "browser.home_url", "browser_home_url"),
        SettingSwitch("browser.allow_evaluate.title", "browser.allow_evaluate", "browser_allow_evaluate", true)
    ).Gap(12);

    private Node ComputerSettings() => Column(
        SettingSwitch("computer_use.enable.title", "computer_use.enabled", "computer_use_enabled"),
        SettingChoice("computer_use.image_mode.title", "computer_use.image_mode", "computer_use_image_mode", "auto",
            ("auto", "computer_use.image_mode.auto"), ("always", "computer_use.image_mode.always"), ("never", "computer_use.image_mode.never")),
        SettingSwitch("computer_use.allow_input.title", "computer_use.allow_input", "computer_use_allow_input", true),
        SettingSwitch("computer_use.show_agent_cursor.title", "computer_use.show_agent_cursor", "computer_use_show_agent_cursor", true),
        ComputerPermissionControls()
    ).Gap(12);

    private static IEnumerable<JsonNode> Entries(JsonNode? node) =>
        node is JsonArray array ? array.OfType<JsonNode>() : [];

    private Node DataSettings(Func<IEnumerable<Node>> makeRows) =>
        Dynamic(() =>
        {
            _ = SettingsRevision;
            return Column(makeRows().ToArray()).Gap(8);
        });

    private static string DiskSize(JsonNode? raw)
    {
        double value = (double?)raw ?? 0;
        string[] units = ["B", "KiB", "MiB", "GiB", "TiB"];
        int unit = 0;
        while (value >= 1024 && unit < units.Length - 1) { value /= 1024; unit++; }
        return $"{value:0.##} {units[unit]}";
    }

    private Node MaintenanceSettings() => Column(
        Button(L("settings.disk_usage.measure_again"), () => Command("measure_disk_usage")),
        DataSettings(() =>
        {
            var rows = new List<Node>();
            if ((bool?)diskUsage?["measuring"] == true) rows.Add(Text(L("settings.disk_usage.measuring")));
            if (diskUsage?["last"]?["tcode"] is { } tcode)
            {
                rows.Add(Text(tcode["dir"]?.ToString() ?? "").Wrap());
                foreach (var field in new[] { "conversations", "images", "worktrees", "other" })
                    rows.Add(Text(L("settings.disk_usage." + field) + "   " + DiskSize(tcode[field])));
            }
            foreach (var provider in Entries(diskUsage?["last"]?["providers"]))
                rows.Add(Text(ProviderTitle((string?)provider["provider"] ?? "") + "   " + DiskSize(provider["bytes"])));
            return rows;
        }),
        Button(L("settings.restore"), async ct => await ConfirmSetting(L("settings.restore_title"),
            L("settings.restore_description"), "settings.restore", () =>
            {
                foreach (var key in new[] { "appearance", "language", "device_name", "remote_attachment_limit_mib", "system_notifications" })
                    DevicePreferences.Save(null, key);
                Command("reset_settings");
            }))
    ).Gap(12);
}
