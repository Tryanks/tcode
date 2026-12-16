using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] private partial string SettingsSection { get; set; } = "settings.general";

    [State] private partial long SettingsRevision { get; set; }
    private JsonNode? diskUsage, storageMigration;
    private bool restorePluginProjects;

    internal void OnSettingsEvent(JsonNode envelope)
    {
        string? kind = (string?)envelope["event"]?["type"];
        switch (kind)
        {
            case "scope_snapshot":
                ArchivePage = null;
                ResetActivity();
                archiveRequest++;
                if (!Access.Includes(SettingsSection))
                {
                    SettingsSection = "settings.general";
                    SettingsDetail = false;
                }
                UpdateProjectMoves(null);
                if (!ViewOnly && Field(Scope, "type") == "full") Subscribe("project_moves");
                else Unsubscribe("project_moves");
                diskUsage = storageMigration = null;
                SelectedProfile = null;
                SettingsNested = null;
                roleRequest++;
                RoleTemplates = null;
                RoleUpdate = null;
                if (Page == "settings" && HasHostSettings && SettingsSection is "collaboration.title" or "collaborations.title")
                    _ = LoadRoleTemplates();
                restorePluginProjects = !ViewOnly && Page == "settings" && SettingsSection == "settings.plugins";
                PermissionScopeReady();
                break;
            case "storage_migration_replaced":
                storageMigration = envelope["event"]?["content"];
                break;
            case "disk_usage_replaced":
                diskUsage = envelope["event"]?["content"];
                break;
            case "project_moves_replaced":
                if ((string?)Scope?["type"] != "full" || ViewOnly) return;
                UpdateProjectMoves(envelope["event"]?["content"]);
                break;
            case "index_summary_replaced":
            case "index_unchanged":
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
                if (restorePluginProjects && Settings != null && Providers != null)
                {
                    restorePluginProjects = false;
                    if (Page == "settings" && SettingsSection == "settings.plugins") RefreshPluginViews();
                }
                break;
            case "provider_usage_changed":
            case "hosting_replaced":
            case "browser_access_replaced":
                break;
            default: return;
        }
        if (kind is "scope_snapshot" or "hosting_replaced" or "settings_snapshot" or "settings_replaced") UpdateMachineAccess();
        SettingsRevision++;
    }

    private void SetSettingsSection(string section)
    {
        if (!Access.Includes(section)) return;
        settingsScroll?.ScrollTo(0, 0, animate: false);
        if (MachineLinks.Any(link => link.Key == section && link.Advanced)) SettingsAdvanced = true;
        SettingsSection = section;
        SettingsNested = null;
        SelectedProfile = null;
        SettingsDetail = true;
        if (section is "collaboration.title" or "collaborations.title") _ = LoadRoleTemplates();
        if (section == "control.title") _ = LoadActivity();
        if (section == "settings.archived") { ArchiveOffset = 0; _ = LoadArchive(); }
        if (section == "settings.maintenance")
        {
            Subscribe("disk_usage");
            Subscribe("storage_migration");
        }
        else
        {
            Unsubscribe("disk_usage");
            Unsubscribe("storage_migration");
            storageMigration = null;
        }
        if (section == "settings.plugins")
        {
            PluginBrowsing = false;
            var projects = Projects.Where(p => (bool?)p["quick_chat"] != true).ToArray();
            var projectId = (string?)SessionStatus?["project_id"] ?? (string?)SessionMeta?["project_id"] ??
                (string?)Settings?["last_project_id"];
            if (!projects.Any(p => (string?)p["root"] == PluginProject))
            {
                var project = projects.FirstOrDefault(p => (string?)p["id"] == projectId) ??
                    (projects.Length == 1 ? projects[0] : null);
                PluginProject = (string?)project?["root"];
            }
            RefreshPluginViews();
        }
        if (section == "settings.usage") Command("refresh_provider_usage");
        if (section == "settings.source_control") Command("refresh_host_credentials");
        if (section == "settings.computer_use") _ = ReadComputerPermissions();
    }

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

    private Node SettingSwitch(string labelKey, string path, string patch, bool fallback = false, bool inverse = false)
    {
        bool Value() => ReadSetting(path)?.GetValue<bool>() ?? fallback;
        return SettingToggle(labelKey, () => Value() ^ inverse, value => PatchSetting(patch, value ^ inverse), includeLabel: true,
            reset: Dynamic(() => Value() == fallback ? null :
                Design.IconButton("undo", L("settings.reset_item"), () => PatchSetting(patch, fallback), 12, 20)));
    }

    private Node SettingChoice(string labelKey, string path, string patch, string fallback,
        params (string Value, string Label)[] choices)
    {
        var picker = ComboBox(() => ReadSetting(path)?.ToString() ?? fallback, v => PatchSetting(patch, OptionalValue(v)),
            () => choices.Select(pair => pair.Value), key => key, key => L(choices.First(pair => pair.Value == key).Label));
        return SettingRow(labelKey, picker.Width(Design.Compact ? 230 : 252).FontSize(Design.Compact ? 16 : 14).AccessibleName(L(labelKey)));
    }

    private async Task<bool> Form(string title, Node content, string action = "settings.auto_settle.save", bool confirmation = false)
    {
        return await SettingsDialog(title, done => Column(ScrollView(content).AlignSelf(Align.Stretch)
                .MaxHeight(Math.Max(80, window.Size.Height - 156)),
            Row(confirmation ? Button(L("settings.cancel"), () => done(false)) : SubtleButton(L("settings.cancel"), () => done(false)),
                AccentButton(L(action), () => done(true)))
                .Justify(Justify.End).Gap(8)).AlignItems(Align.Stretch).Gap(12), closeButton: !confirmation);
    }

    private async Task EditValue(string label, string current, Action<string> save, bool secret = false)
    {
        var field = (secret ? PasswordBox() : TextField(current)).AccessibleName(label);
        if (await Form(label, field))
            save(field.Text);
    }

    private async Task ConfirmSetting(string title, string message, string actionKey, Action action, bool danger = false)
    {
        if (await SettingsAlert(title, message, actionKey, danger))
            action();
    }

    private Node StringSetting(string labelKey, string path, string patch) =>
        SettingRow(labelKey, Row(Text(() => ReadSetting(path)?.ToString() ?? "").Wrap(),
            Button(L("settings.auto_settle.edit"), async ct =>
                await EditValue(L(labelKey), ReadSetting(path)?.ToString() ?? "",
                    value => PatchSetting(patch, OptionalValue(value))))).Gap(8));

    private bool HasHostSettings => Online && !ViewOnly && (string?)Scope?["type"] == "full";

    private Node TitleModelSetting()
    {
        var picker = ComboBox(() =>
        {
            var selected = ReadSetting("title_generation");
            return selected == null ? null : AvailableModels().FirstOrDefault(m =>
                m.Id == (string?)selected["model"] && m.Provider == (string?)selected["provider"] &&
                m.Profile == ((string?)selected["profile_id"] ?? BuiltinProfile(m.Provider)));
        }, model => PatchSetting("title_generation", model?.ModelRef()),
            () => new SettingsModel?[] { null }.Concat(AvailableModels().Where(m => m.Acp == null)),
            m => (m?.Profile ?? "", m?.Id ?? ""), m => m == null ? L("model_picker.automatic") : m.Name, L("model_picker.automatic"));
        return SettingRow("settings.title_generation.title", picker.Width(252).AccessibleName(L("settings.title_generation.title")));
    }

    private Node ThreadSettings() => Column(
        SettingGroup("settings.threads_section",
            TitleModelSetting(),
            SettingSwitch("settings.delete_confirmation.title", "skip_delete_confirmation", "skip_delete_confirmation", inverse: true),
            SettingSwitch("settings.scroll_to_latest_on_send.title", "scroll_to_latest_on_send", "scroll_to_latest_on_send", true),
            SettingSwitch("settings.shorten_long_commands.title", "shorten_long_commands", "shorten_long_commands", true),
            SettingSwitch("settings.background_commands_on_steer.title", "background_commands_on_steer", "background_commands_on_steer"),
            SettingSwitch("settings.resume_on_limit_reset.title", "resume_on_limit_reset", "resume_on_limit_reset", true)),
        SettingGroup("settings.settling_section",
            SettingChoice("control.settings.automation", "settlement_automation", "settlement_automation", "explicit_signals",
                ("off", "control.settings.automation_off"), ("suggest", "control.settings.automation_suggest"),
                ("explicit_signals", "control.settings.automation_explicit")),
            SettingToggle("settings.auto_settle.title", () => ReadSetting("auto_settle_after_days") != null,
                on => PatchSetting("auto_settle_after_days", on ? 3 : null), includeLabel: true,
                reset: Show(() => (double?)ReadSetting("auto_settle_after_days") != 3, () =>
                    Design.IconButton("undo", L("settings.reset_item"), () => PatchSetting("auto_settle_after_days", 3), 12, 16).TestId("reset-settle-days"))),
            Show(() => ReadSetting("auto_settle_after_days") != null, AutoSettleDaysRow),
            SettingSwitch("settings.auto_settle.on_merge", "auto_settle_on_merge", "auto_settle_on_merge"), ProjectThreadRules()),
        SettingGroup("settings.panels_section",
            SettingSwitch("settings.word_wrap.title", "word_wrap_diffs", "word_wrap_diffs"),
            SettingSwitch("settings.live_command_panel.title", "live_command_panel_disabled", "live_command_panel_disabled", inverse: true),
            DeviceChoice("settings.threads", "sidebar_layout", ["flat", "grouped"], ["sidebar.layout_flat", "sidebar.layout_grouped"])),
        SettingGroup("settings.projects_section",
            StringSetting("settings.new_project_dir.title", "new_project_dir", "new_project_dir"),
            SettingChoice("settings.project_start_dir.title", "project_start", "project_start", "home",
                ("home", "settings.project_start_dir.home"), ("new_project_dir", "settings.project_start_dir.new_project_dir"),
                ("custom", "settings.project_start_dir.custom")),
            StringSetting("settings.project_start_dir.custom_title", "project_start_custom", "project_start_custom"),
            ProjectSettings().Padding(12))
    ).AlignItems(Align.Stretch).Gap(24);

    private Node BrowserSettings() => SettingGroup("browser.section",
        SettingSwitch("browser.enable.title", "browser.enabled", "browser_enabled", true),
        StringSetting("browser.home_url.title", "browser.home_url", "browser_home_url"),
        SettingSwitch("browser.allow_evaluate.title", "browser.allow_evaluate", "browser_allow_evaluate", true)
    );

    private Node ComputerSettings() => Column(Column(SettingGroup("computer_use.section",
        SettingSwitch("computer_use.enable.title", "computer_use.enabled", "computer_use_enabled"),
        SettingChoice("computer_use.image_mode.title", "computer_use.image_mode", "computer_use_image_mode", "auto",
            ("auto", "computer_use.image_mode.auto"), ("always", "computer_use.image_mode.always"), ("never", "computer_use.image_mode.never")),
        SettingSwitch("computer_use.allow_input.title", "computer_use.allow_input", "computer_use_allow_input", true),
        SettingSwitch("computer_use.show_agent_cursor.title", "computer_use.show_agent_cursor", "computer_use_show_agent_cursor", true)),
        DataSettings(() => Entries(Providers?["harnesses"]).Where(h => (bool?)h["native_computer_use"] == true)
            .Select(h => SectionFootnote(L("providers.native_computer_use").Replace("%{name}", ProviderTitle((string)h["provider"]!)))))).AlignItems(Align.Stretch),
        SettingGroup("computer_use.permissions_section",
            Column(ComputerPermissionControls()).AlignItems(Align.Stretch).Padding(12, 10))
    ).AlignItems(Align.Stretch).Gap(24);

    private static IEnumerable<JsonNode> Entries(JsonNode? node) =>
        node is JsonArray array ? array.OfType<JsonNode>() : [];

    private Node DataSettings(Func<IEnumerable<Node>> makeRows, float gap = 0) =>
        Dynamic(() =>
        {
            _ = SettingsRevision;
            return Column(makeRows().ToArray()).AlignItems(Align.Stretch).Gap(gap);
        });

    internal static string DiskSize(JsonNode? raw)
    {
        double value = (double?)raw ?? 0;
        string[] units = ["B", "KiB", "MiB", "GiB", "TiB"];
        int unit = 0;
        while (value >= 1024 && unit < units.Length - 1) { value /= 1024; unit++; }
        return $"{value:0.##} {units[unit]}";
    }

    private Node MaintenanceSettings() => Column(DataSettings(MaintenanceUsageSections, 24),
        SettingGroup("settings.performance_section", SettingSwitch("settings.inactive_frame_throttle.title", "inactive_frame_throttle_disabled", "inactive_frame_throttle_disabled", inverse: true)),
        SettingGroup("settings.reset_section", SettingRow("settings.reset_all",
        AlertButton(L("settings.restore"), () => _ = ConfirmSetting(L("settings.restore_title"),
            L("settings.restore_description") + (IsLocalHost ? "" : "\n\n" + L("settings.restore_remote")), "settings.restore", () =>
            {
                DevicePreferences.RestoreDefaults();
                Command("reset_settings");
            }, danger: true), danger: true, outline: true)))
    ).AlignItems(Align.Stretch).Gap(24);
}
