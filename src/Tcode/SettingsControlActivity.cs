using System.Text.Json.Nodes;
using Fuju;
using Fuju.Accessibility;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private const int ActivityIncrement = 50;
    private sealed record ActivityView(string Thread = "", string Action = "", int Limit = ActivityIncrement,
        JsonNode? Page = null, bool Busy = false, string? Error = null);

    private readonly Signal<ActivityView> controlActivity = new(new());
    private int activityRequest;

    private void ResetActivity()
    {
        activityRequest++;
        controlActivity.Value = new();
        if (SettingsSection == "control.title" && Page == "settings" && HasHostSettings)
            _ = LoadActivity();
    }

    private async Task LoadActivity(string? thread = null, string? action = null, bool more = false)
    {
        if (!HasHostSettings) return;
        int request = ++activityRequest;
        var before = controlActivity.Peek();
        var state = before with
        {
            Thread = thread ?? before.Thread,
            Action = action ?? before.Action,
            Limit = thread != null || action != null ? ActivityIncrement : before.Limit + (more ? ActivityIncrement : 0),
            Page = thread != null || action != null ? null : before.Page,
            Busy = true, Error = null
        };
        controlActivity.Value = state;
        var filter = new JsonObject();
        if (state.Thread.Length > 0) filter["thread_id"] = state.Thread;
        if (state.Action.Length > 0) filter["action"] = state.Action;
        string? problem = null;
        var response = await Request("query", "control_activity", new JsonObject
        {
            ["limit"] = state.Limit, ["filter"] = filter
        }, onError: message => problem = message).ConfigureAwait(false);
        if (Unmounted.IsCancellationRequested) return;
        window.Post(() =>
        {
            if (request != activityRequest || Unmounted.IsCancellationRequested) return;
            controlActivity.Value = response?["content"] is JsonObject page
                ? state with { Page = page, Busy = false }
                : state with { Busy = false, Error = problem ?? L("remote.state.reconnecting") };
        });
    }

    private Node ActivityList() => Dynamic(() =>
    {
        var state = controlActivity.Value;
        var page = state.Page;
        var content = Column().AlignItems(Align.Stretch).Gap(12);
        var refresh = Button(L("control.settings.activity_refresh"), () => _ = LoadActivity())
            .TestId("activity-refresh").Enabled(() => !state.Busy);
        var heading = Row(SettingsCaption(L("control.settings.activity")).Grow(), refresh).AlignItems(Align.Center).Gap(8);
        content.Add(heading);
        if (page != null)
        {
            var threads = new Dictionary<string, string> { [""] = L("control.settings.activity_all_threads") };
            foreach (var entry in Entries(page["threads"]))
            {
                var id = Field(entry, "id");
                if (id.Length > 0) threads.TryAdd(id, ActivityTitle(entry, "title"));
            }
            var actions = new Dictionary<string, string> { [""] = L("control.settings.activity_all_kinds") };
            foreach (var code in Entries(page["actions"]))
                actions.TryAdd(code.ToString(), ControlActionLabel(code.ToString()));
            var choices = Column().AlignItems(Align.Stretch);
            choices.Add(ActivityFilter("thread", threads, state.Thread, value => _ = LoadActivity(thread: value)));
            choices.Add(SettingsDivider());
            choices.Add(ActivityFilter("kind", actions, state.Action, value => _ = LoadActivity(action: value)));
            content.Add(SettingsCard(choices));
        }
        if (state.Error is { } error)
            content.Add(SettingPanel(Column(SettingsDetailText(L("control.settings.activity_failed").Replace("%{error}", error)),
                Button(L("control.settings.activity_retry"), () => _ = LoadActivity())).Gap(8)));
        else if (page == null)
            content.Add(SettingFootnote(L("control.settings.activity_loading")));
        else
        {
            var entries = Entries(page["entries"]).ToArray();
            if (entries.Length == 0)
                content.Add(SettingPanel(SettingsDetailText(L(state.Thread.Length == 0 && state.Action.Length == 0
                    ? "control.settings.activity_empty" : "control.settings.activity_no_match"))));
            else foreach (var section in ActivityGroups(entries)) content.Add(section);
            if (state.Busy) content.Add(SettingFootnote(L("control.settings.activity_loading")));
            else if (entries.Length != 0 && entries.Length < (int?)page["total"])
                content.Add(Button(L("control.settings.activity_more"), () => _ = LoadActivity(more: true))
                    .TestId("activity-more").AlignSelf(Align.Center));
        }
        content.Add(SettingFootnote(L("control.settings.activity_footnote")));
        return content;
    });

    private Node ActivityFilter(string name, Dictionary<string, string> choices, string selected, Action<string> change)
    {
        var key = "control.settings.activity_" + name;
        var picker = ComboBox(() => selected, change, () => choices.Keys, value => value,
            value => choices.GetValueOrDefault(value) ?? value)
            .AccessibleName(L(key)).TestId("activity-" + name);
        return SettingRow(key, Design.Compact ? picker.AlignSelf(Align.Stretch) : picker.Width(252));
    }

    private string ActivityTitle(JsonNode value, string key) =>
        OptionalValue(Field(value, key)) ?? L("control.settings.deleted_thread");

    private IEnumerable<Node> ActivityGroups(JsonNode[] entries)
    {
        var today = DateTimeOffset.Now.Date;
        string Day(JsonNode entry)
        {
            long seconds = HereSeconds(((long?)entry["at"] ?? 0) / 1000);
            if (seconds is < 0 or > 253402300799) return "earlier";
            var date = DateTimeOffset.FromUnixTimeSeconds(seconds).LocalDateTime.Date;
            return date >= today ? "today" : date == today.AddDays(-1) ? "yesterday" : "earlier";
        }
        int index = 0;
        foreach (var group in entries.GroupBy(Day))
        {
            var rows = Column().AlignItems(Align.Stretch);
            foreach (var record in group)
            {
                if (!rows.Children.IsEmpty) rows.Add(SettingsDivider());
                rows.Add(ActivityRow(record).TestId("activity-row-" + index++));
            }
            yield return SettingGroup("control.settings.activity_" + group.Key, rows);
        }
    }

    private Node ActivityRow(JsonNode record)
    {
        var action = record["action"]!;
        string id = Field(record, "target_thread_id"), actor = ActivityTitle(action, "actor_title");
        if (OptionalValue(Field(action, "actor_machine")) is { } machine) actor += " · " + GroupMachineTitle(machine);
        bool self = id == Field(action, "actor_thread_id");
        string by = L(self ? "control.settings.activity_self" : "control.settings.activity_by").Replace("%{actor}", actor);
        if (ReadableActivityDetail(Field(action, "action")) && OptionalValue(Field(action, "detail")) is { } detail)
            by += " · " + detail;
        string title = ControlLabel(action);
        if (!self) title += " · " + ActivityTitle(record, "target_title");
        var age = TimeLabel(((long?)record["at"] ?? 0) / 1000);
        var first = Row(SettingsBodyText(title).Grow(), SettingsDetailText(age)).AlignItems(Align.Start).Gap(8);
        var row = Column(first, SettingsDetailText(by)).AlignItems(Align.Stretch).Gap(3).Padding(12, 10);
        if (ThreadMeta(id) != null)
            row.Role(SemanticRole.Button).AccessibleName(title + " · " + by).Focusable()
                .Hover(style => style.Background(Design.Hover)).Clickable(() => SelectSession(id));
        return row;
    }

    private static bool ReadableActivityDetail(string key) => key is not
        ("notify_when" or "cancel_notify" or "respond_input" or "respond_approval" or "terminal_input" or
         "terminal_close" or "rewind" or "retry" or "set_option" or "steer_queued" or "drop_queued");
}
