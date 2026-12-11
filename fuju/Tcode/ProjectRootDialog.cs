using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private async Task ChangeProjectRoot(JsonNode project)
    {
        string id = Field(project, "id"), previous = Field(project, "root");
        string title = L("sidebar.change_project_root_title").Replace("%{project}", Field(project, "name"));
        string hostName = IsLocalHost ? "" : HostLabel?.Invoke() ?? HostId;
        var path = new Signal<string>(previous);
        var move = new Signal<bool>(false);
        var busy = new Signal<bool>(false);
        var error = new Signal<string>("");
        bool visible = true;
        Node Detail(string text) => Text(text).FontSize(12).LineHeight(16).Color(Design.Muted).Wrap();
        await SettingsDialog(title, close =>
        {
            async Task Apply()
            {
                if (busy.Value || !visible || ViewOnly) return;
                string destination = path.Value.Trim();
                if (destination.Length == 0) { error.Value = L("sidebar.path_required"); return; }
                error.Value = "";
                busy.Value = true;
                var reply = await SendCommand("set_project_root", new() { ["project_id"] = id, ["root"] = destination, ["move_files"] = move.Value }).ConfigureAwait(false);
                window.Post(() =>
                {
                    if (!visible) return;
                    busy.Value = false;
                    if (Field(reply, "type") == "unit") close(true);
                    else error.Value = L("sidebar.path_rejected").Replace("%{reason}", reply == null ? Error : reply.ToJsonString());
                });
            }
            var editor = CollaborationField(TextField(() => path.Value, value => path.Value = value), 1, 1)
                .Placeholder(hostName.Length == 0 ? L("sidebar.path_placeholder") : L("sidebar.host_path_placeholder").Replace("%{host}", hostName))
                .AccessibleName(L("sidebar.select_project")).TestId("change-project-path").ClearButton(false).Grow()
                .OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; _ = Apply(); } });
            var inputs = Row(editor).Gap(8).AlignItems(Align.Center);
            if (IsLocalHost && FilePicker.CanPickFolder)
                inputs.Add(SubtleButton(L("sidebar.browse"), async () =>
                {
                    var folder = await FilePicker.PickFolder(new() { Owner = window, Title = L("sidebar.select_project") }, Unmounted);
                    if (visible && folder?.LocalPath is { } selected) window.Post(() => path.Value = selected);
                }).TestId("change-project-browse"));
            var paths = Column(Detail(L("sidebar.change_project_root_current").Replace("%{path}", previous)), inputs)
                .AlignItems(Align.Stretch).Gap(4);
            if (hostName.Length > 0) paths.Add(Detail(L("sidebar.host_path_hint").Replace("%{host}", hostName)));
            return Column(Detail(L("sidebar.change_project_root_description")), paths,
                Column(CheckBox(L("sidebar.change_project_root_move"), () => move.Value, value => move.Value = value)
                        .Enabled(() => !busy.Value).TestId("change-project-move-files"), Detail(L("sidebar.change_project_root_move_help")))
                    .AlignItems(Align.Stretch).Gap(4),
                Show(() => busy.Value, () => Detail(L("sidebar.change_project_root_working"))),
                Show(() => error.Value.Length > 0, () => Text(() => error.Value).FontSize(12).LineHeight(16).Color(Design.Danger).Wrap()),
                Row(SubtleButton(L("sidebar.cancel"), () => close(false)), AccentButton(L("sidebar.change_project_root_action"), () => _ = Apply())
                    .TestId("change-project-apply")).Gap(8).Justify(Justify.End)).AlignItems(Align.Stretch).Gap(16);
        }, wide: true);
        visible = false;
    }
}
