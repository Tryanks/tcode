using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

internal sealed partial class ConversationLog
{
    internal (string? Provider, bool Latest) ModelChange(string key)
    {
        int index = entries.FindIndex(e => e.Key == key && e.Kind == "served_model");
        if (index < 0) return (null, false);
        var before = entries.FindLastIndex(index, e => e.Kind == "provider_relay");
        var after = entries.FindIndex(index + 1, e => e.Kind == "provider_relay");
        string? provider = before >= 0 ? Get(entries[before].Data, "to_provider") :
            after >= 0 ? Get(entries[after].Data, "from_provider") : null;
        return (provider, after < 0 && entries.FindIndex(index + 1, e => e.Kind == "served_model") < 0);
    }
}

public sealed partial class Workspace
{
    private static bool SameActor(ConversationEntry first, ConversationEntry other) =>
        other.Turn == first.Turn && other.Kind == "control_action" &&
        Field(first.Data, "actor_thread_id") == Field(other.Data, "actor_thread_id") &&
        Field(first.Data, "actor_machine") == Field(other.Data, "actor_machine");

    private string ControlLabel(JsonNode? value)
    {
        string raw = Field(value, "action");
        string key = "control.action." + raw;
        string text = L(key);
        return text == key ? raw : text;
    }

    private Node ControlNotice(ConversationEntry entry)
    {
        var actions = entry.Activities ?? [entry];
        var actor = actions[^1].Data;
        string id = Field(actor, "actor_thread_id");
        string name = OptionalValue(Field(actor, "actor_title")) ?? id;
        string? machine = OptionalValue(Field(actor, "actor_machine"));
        if (machine != null) name += " · " + GroupMachineTitle(machine);
        var details = new List<string>();
        var labels = actions.Select(action =>
        {
            string label = ControlLabel(action.Data);
            if (OptionalValue(Field(action.Data, "detail")) is { } detail) details.Add(label + " · " + detail);
            return label;
        }).GroupBy(label => label).Select(group => group.Count() == 1 ? group.Key :
            L("chat.control_action_times").Replace("%{action}", group.Key).Replace("%{count}", group.Count().ToString()));
        string summary = string.Join(language is "zh-CN" or "ja" ? "、" : ", ", labels);
        var row = Wrap().Gap(6);
        if (id.Length > 0)
            row.Add(SubtleButton(name, () => _ = OpenThreadAnchor(new(id, machine, null))).TestId("control-origin-" + id));
        if (details.Count == 0) row.Add(Text(summary).FontSize(14).Color(Design.Muted).Wrap().Selectable());
        else row.Add(ChatDisclosure(summary, () => Text(string.Join("\n", details)).Wrap().Selectable()));
        return row;
    }

    private Node UnreadableNotice(ConversationEntry entry)
    {
        var records = entry.Activities ?? [entry];
        string label = records.Count == 1 ? L("chat.unreadable_record_one") :
            L("chat.unreadable_records").Replace("%{count}", records.Count.ToString());
        string lines = string.Join("\n", records.Select(record => Field(record.Data, "line")));
        return ChatPanel(Column(Row(Design.Icon("triangle-alert", 16), ChatDisclosure(label,
            () => Text(lines).Font(CodeFont).Wrap().Selectable()).Grow(), CopyMessage(lines, entry.Key))
            .AlignItems(Align.Start).Gap(8).Foreground(Design.Warning)));
    }

    private static Node ProviderTag(string provider, string name) =>
        Row(Design.Icon(HarnessMark(provider), 14), Text(name).FontSize(13).MaxLines(1))
            .AlignItems(Align.Center).Gap(5).Padding(8, 4).Background(Design.Secondary).CornerRadius(8);

    private Node RelayNotice(JsonNode value)
    {
        string from = Field(value, "from_provider"), to = Field(value, "to_provider");
        string title = ProviderTitle(to);
        var body = Column(Wrap(ProviderTag(from, ProviderTitle(from)), Design.Icon("arrow-right", 14),
            ProviderTag(to, title)).AlignItems(Align.Center).Gap(6)).AlignItems(Align.Stretch).Gap(6);
        if (OptionalValue(Field(value, "moved_from")) is { } cwd)
            body.Add(Text(L("chat.moved").Replace("%{from}", cwd).Replace("%{to}", title)).Wrap().Selectable());
        else if (from == to) body.Add(Text(L("chat.handed_over").Replace("%{to}", title)).Wrap().Selectable());
        string prompt = Field(value, "prompt");
        if (!string.IsNullOrEmpty(prompt))
            body.Add(ChatDisclosure(L("chat.relay_content"), () =>
                Row(Text(prompt).Wrap().Selectable().Grow(), CopyMessage(prompt)).AlignItems(Align.Start)));
        return body;
    }

    private Node ServedModelNotice(ConversationEntry entry)
    {
        string host = HostId, id = SessionId;
        string from = Field(entry.Data, "from"), to = Field(entry.Data, "model"), reason = Field(entry.Data, "reason");
        return Dynamic(() =>
        {
            _ = ConversationControlsRevision;
            conversationLog.Read(HostId, SessionId, Records, replica.SnapshotTurns, replica.SnapshotLength, HistoryFrom);
            var (changedBy, latest) = conversationLog.ModelChange(entry.Key);
            string provider = changedBy ?? Field(SessionStatus, "provider");
            string harness = changedBy == null ? HarnessName(SessionStatus) : ProviderTitle(provider);
            var profile = (string?)SessionStatus?["requested_profile_id"];
            var acp = (string?)SessionStatus?["acp_agent_id"];
            var catalog = acp != null ? Providers?["acp_models"]?[acp] : Providers?["model_catalogs"]?[provider];
            string Name(string model) => OptionalValue(Field(Elements(catalog)
                .FirstOrDefault(m => Field(m, "id") == model), "display_name")) ?? model;
            var row = Wrap().Gap(6).AlignItems(Align.Center);
            if (from.Length > 0)
            {
                row.Add(ProviderTag(provider, Name(from)));
                row.Add(Design.Icon("arrow-right", 14));
            }
            row.Add(ProviderTag(provider, Name(to)).ToolTip(L("chat.served_model_tooltip")));
            if (reason.Length == 0) return row;
            var body = Column(row, Text(L("chat.model_rerouted").Replace("%{harness}", harness)
                .Replace("%{reason}", reason)).Wrap().Selectable().FontSize(14).Color(Design.Muted)).Gap(6);
            bool Permitted() => from.Length > 0 && ComposerEditable && provider == Field(SessionStatus, "provider") &&
                profile == (string?)SessionStatus?["requested_profile_id"] && acp == (string?)SessionStatus?["acp_agent_id"] &&
                from != (OptionalValue(Field(SessionStatus, "requested_model")) ?? Field(SessionMeta, "model")) &&
                (Field(Scope, "type") == "full" || ConversationModels().Any(m => m.Model == from && m.Matches(SessionStatus!, from)));
            if (latest && Permitted())
                row.Add(SubtleButton(L("chat.model_switch_back").Replace("%{model}", Name(from)), () =>
                {
                    if (LiveTurn(host, id)?.ModelChange(entry.Key).Latest != true || !Permitted()) return;
                    var model = new ConversationModel(provider, profile, acp, null, from, Name(from), harness, false);
                    var command = model.Selection(id);
                    Command(command.Type, command.Args);
                }));
            return body;
        });
    }
}
