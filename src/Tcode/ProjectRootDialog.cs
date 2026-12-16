using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    private TextEditorNode ProjectPathField(TextEditorNode editor) => CollaborationField(editor, 1, 1)
        .CornerRadius(10).Focused(s => s.Border(1, window.Theme.Get(Design.Ink).WithAlpha(.22f))
            .Background(window.Theme.Get(Design.Canvas).WithAlpha(1)));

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
                string problem = "";
                var reply = await Request("command", "set_project_root", new JsonObject { ["project_id"] = id,
                    ["root"] = destination, ["move_files"] = move.Value }, onError: message => problem = message).ConfigureAwait(false);
                window.Post(() =>
                {
                    if (!visible) return;
                    busy.Value = false;
                    if (Field(reply, "type") == "unit") close(true);
                    else error.Value = L("sidebar.path_rejected").Replace("%{reason}", reply == null ? problem : reply.ToJsonString());
                });
            }
            var editor = ProjectPathField(TextField(() => path.Value, value => path.Value = value))
                .Placeholder(hostName.Length == 0 ? L("sidebar.path_placeholder") : L("sidebar.host_path_placeholder").Replace("%{host}", hostName))
                .AccessibleName(L("sidebar.select_project")).TestId("change-project-path").ClearButton(false).Grow()
                .OnKeyDown(e => { if (e.Key == Key.Enter) { e.Handled = true; _ = Apply(); } });
            var inputs = Row(editor).Gap(8).AlignItems(Align.Center);
#if TCODE_DESKTOP
            if (IsLocalHost)
                inputs.Add(AlertButton(L("sidebar.browse"), async () =>
                {
                    var folder = await FilePicker.PickFolder(new() { Owner = window, Title = L("sidebar.select_project") }, Unmounted);
                    if (visible && folder?.LocalPath is { } selected) window.Post(() => path.Value = selected);
                }).TestId("change-project-browse"));
#endif
            var paths = Column(Detail(L("sidebar.change_project_root_current").Replace("%{path}", previous)), inputs)
                .AlignItems(Align.Stretch).Gap(4);
            if (hostName.Length > 0) paths.Add(Detail(L("sidebar.host_path_hint").Replace("%{host}", hostName)));
            var mark = Stack(Show(() => move.Value, () => Design.Icon("check", 12).Foreground(Color.White)))
                .Width(16).Height(16).CornerRadius(5).AlignItems(Align.Center)
                .Border(1, Design.Input).Background(() => window.Theme.Get(move.Value ? Design.Blue : Design.Canvas));
            string moveLabel = L("sidebar.change_project_root_move");
            var moveFiles = Row(mark, Text(moveLabel).FontSize(16).LineHeight(20)).Gap(8).AlignItems(Align.Center)
                .Checkable(() => move.Value, value => move.Value = value).AccessibleName(moveLabel)
                .Enabled(() => !busy.Value).TestId("change-project-move-files");
            return Column(Detail(L("sidebar.change_project_root_description")), paths,
                Column(moveFiles, Detail(L("sidebar.change_project_root_move_help")))
                    .AlignItems(Align.Stretch).Gap(4),
                Show(() => busy.Value, () => Detail(L("sidebar.change_project_root_working"))),
                Show(() => error.Value.Length > 0, () => Text(() => error.Value).FontSize(12).LineHeight(16).Color(Design.Danger).Wrap()),
                Row(AlertButton(L("sidebar.cancel"), () => close(false)), AlertButton(L("sidebar.change_project_root_action"), () => _ = Apply(), primary: true)
                    .TestId("change-project-apply")).Gap(8).Justify(Justify.End)).AlignItems(Align.Stretch).Gap(16);
        }, wide: true);
        visible = false;
    }
}
