using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private readonly Dictionary<string, Signal<JsonNode?>> projectImports = [];

    private void OnProjectImportEvent(JsonNode envelope)
    {
        var message = envelope["event"];
        if (Field(message, "type") != "external_import_status_replaced") return;
        var content = message?["content"];
        if (!projectImports.TryGetValue(Field(content, "project_id"), out var state)) return;
        if (content?["status"]?["state"] is { } update) state.Value = update;
        else if (state.Value != null) state.Value = new JsonObject { ["type"] = "lost" };
    }

    private sealed partial class ProjectChooser
    {
        private async Task Import(string id, JsonArray threads)
        {
            var state = new Signal<JsonNode?>(null);
            owner.projectImports[id] = state;
            var topic = new JsonObject { ["project_id"] = id };
            owner.Subscribe("external_import", topic);
            try
            {
                var result = await owner.SendCommand("start_external_import", new() { ["project_id"] = id, ["threads"] = threads.DeepClone() });
                if (!open) return;
                if (Field(result, "type") != "external_import_started" || (bool?)result?["content"] != true)
                {
                    failure.Value = L("import_failed").Replace("%{reason}", result == null ? owner.Error : L("import_refused"));
                    busy.Value = false;
                    return;
                }
                close?.Invoke(true);
                await owner.SettingsDialog(L("importing"), end => Dynamic(() =>
                {
                    var content = state.Value?["content"];
                    var body = Column().Gap(12).AlignItems(Align.Stretch).Padding(0, 8);
                    _ = owner.IndexRevision;
                    if (!owner.Online || owner.ViewOnly || Field(owner.Scope, "type") != "full" ||
                        !owner.Common.Projects.ContainsKey(id) || Field(state.Value, "type") == "lost")
                    {
                        body.Add(Detail(L("import_interrupted")));
                        body.Add(Row(AccentButton(L("import_ok"), () => end(false))).Justify(Justify.End));
                        return body;
                    }
                    if (Field(state.Value, "type") != "finished")
                    {
                        double total = (double?)content?["total"] ?? 0;
                        body.Add(total > 0 ? ProgressBar(() => 100 * ((double?)content?["done"] ?? 0) / total) : ProgressBar());
                        if (content != null) body.Add(Detail(L("import_progress").Replace("%{done}", Field(content, "done"))
                            .Replace("%{total}", Field(content, "total")).Replace("%{tool}", Field(content, "tool"))));
                        return body;
                    }
                    body.Add(ProgressBar(() => 100));
                    body.Add(Text(L("import_summary").Replace("%{imported}", Field(content, "imported"))
                        .Replace("%{skipped}", Field(content, "skipped"))).FontSize(16).FontWeight(500));
                    var failed = Elements(content?["failed"]).ToArray();
                    if (failed.Length > 0)
                    {
                        body.Add(Detail(L("import_failures").Replace("%{count}", failed.Length.ToString())));
                        body.Add(ScrollView(Column(failed.Select(item => Detail(Field(item, "file") + " · " + Field(item, "error"))).ToArray())).MaxHeight(160));
                    }
                    body.Add(Row(AccentButton(L("import_ok"), () => end(true))).Justify(Justify.End));
                    return body;
                }), closeButton: false, locked: () => true);
            }
            finally
            {
                owner.projectImports.Remove(id);
                owner.Unsubscribe("external_import", topic);
            }
        }
    }
}
