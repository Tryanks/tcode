using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    private void MoveProjectToMachine(string id, string name) => RunInConversation(() => OpenProjectMove(id, name));

    private async Task OpenProjectMove(string id, string name)
    {
        if (MovingProject(id) is { } active)
        {
            await ShowProjectMove(id, name, Field(active, "move_id"));
            return;
        }
        var machines = Entries(Hosting?["group"]?["machines"]).Where(m => (bool?)m["this_machine"] != true).ToArray();
        if (machines.Length == 0 || ViewOnly) return;
        var dialog = new ProjectMoveDialog(this, id, name, machines);
        if (await dialog.Open()) await ShowProjectMove(id, name);
    }

    private sealed class ProjectMoveDialog(Workspace owner, string id, string name, JsonNode[] machines)
    {
        private readonly Signal<JsonNode> target = new(machines[0]);
        private readonly Signal<ProjectMovePreview?> preview = new(null);
        private readonly Signal<string> root = new(""), error = new("");
        private readonly Signal<bool> include = new(false), working = new(false), loading = new(true);
        private CancellationTokenSource? inspection;
        private bool visible;
        private Action<bool>? close;
        private string Machine => Field(target.Value, "id");
        private string L(string key) => owner.L("machines.move." + key);
        private string ToTarget(string key) => L(key).Replace("%{machine}", owner.GroupMachineTitle(Machine));

        internal async Task<bool> Open()
        {
            visible = true;
            try
            {
                return await owner.SettingsDialog(L("title").Replace("%{project}", name), done =>
                {
                    close = done;
                    owner.window.Post(() => { if (visible) Refresh(); });
                    return Form();
                }, wide: true, locked: () => working.Value);
            }
            finally
            {
                visible = false;
                inspection?.Cancel();
            }
        }

        private void Refresh(string message = "")
        {
            inspection?.Cancel();
            inspection = CancellationTokenSource.CreateLinkedTokenSource(owner.Unmounted);
            loading.Value = true;
            preview.Value = null;
            error.Value = message;
            _ = Read(inspection, Machine);
        }

        private async Task Read(CancellationTokenSource current, string machine)
        {
            var client = owner.connection;
            JsonNode? reply = null;
            string problem = ToTarget("blocker.unreachable");
            try
            {
                if (client != null && owner.Online)
                    reply = await client.RequestAsync("query", "project_move_preview",
                        new JsonObject { ["project_id"] = id, ["machine"] = machine }, current.Token).ConfigureAwait(false);
            }
            catch (Exception e) { problem = e.Message; }
            owner.window.Post(() =>
            {
                bool active = visible && inspection == current && !current.IsCancellationRequested;
                if (inspection == current) inspection = null;
                current.Dispose();
                if (!active) return;
                loading.Value = false;
                if (client == null || !owner.Current(client) || reply?["content"] is not { } info)
                {
                    error.Value = L("preview_failed").Replace("%{reason}", problem);
                    return;
                }
                var next = new ProjectMovePreview(info, owner.GroupMachineTitle(machine), owner.L);
                if (root.Value.Length == 0) root.Value = next.Destination;
                if (next.Ignored.Length == 0) include.Value = false;
                preview.Value = next;
            });
        }

        private void Start()
        {
            if (!visible || owner.ViewOnly || working.Value || preview.Value is not { Blocked: false } info) return;
            if (root.Value.Trim().Length == 0) { error.Value = L("root_required"); return; }
            working.Value = true;
            error.Value = "";
            _ = Send(info, new JsonObject { ["project_id"] = id, ["machine"] = Machine, ["root"] = root.Value.Trim(),
                ["include_ignored"] = include.Value });
        }

        private async Task Send(ProjectMovePreview info, JsonObject args)
        {
            var client = owner.connection;
            if (info.Relayed && !await owner.SettingsAlert(L("relay_title"),
                L("relay_description").Replace("%{size}", info.Size), "machines.move.action", false))
            {
                if (visible) working.Value = false;
                return;
            }
            if (!visible) return;
            if (client == null || !owner.Current(client) || !owner.Online || owner.ViewOnly)
            {
                working.Value = false;
                Refresh();
                return;
            }
            string? code = null, problem = null;
            try
            {
                var result = await owner.DispatchCommand(client, "move_project", args).ConfigureAwait(false);
                if (Field(result, "type") != "unit") problem = result?.ToJsonString() ?? "";
            }
            catch (Exception e)
            {
                code = (e as Connection.Rejected)?.Code;
                problem = e.Message;
            }
            owner.window.Post(() =>
            {
                if (!visible) return;
                working.Value = false;
                if (problem == null) close!(true);
                else if (code is "move_blocked" or "protocol_mismatch" or "machine_refuses" or "machine_unreachable")
                    Refresh(info.Rejection(code, problem));
                else error.Value = info.Rejection(code, problem);
            });
        }

        private Node Form()
        {
            var picker = ComboBox(() => target.Value, value =>
            {
                if (working.Value || Machine == Field(value, "id")) return;
                target.Value = value;
                root.Value = "";
                include.Value = false;
                Refresh();
            }, () => machines, m => Field(m, "id"), m => owner.GroupMachineTitle(Field(m, "id")))
                .AccessibleName(L("machines")).Enabled(() => !working.Value);
            var body = Column(Text(L("machines")).FontWeight(600), picker,
                Show(() => loading.Value, () => Column(SettingsDetailText(L("asking")), ProgressBar()).Gap(6)),
                Dynamic(() => preview.Value is { } info ? Details(info) : Spacer()),
                Show(() => error.Value.Length > 0, () => Text(() => error.Value).Color(Design.Danger).Wrap()))
                .AlignItems(Align.Stretch).Gap(8);
            var actions = Row(owner.AlertButton(owner.L("settings.cancel"), () => close!(false))
                    .Enabled(() => !working.Value),
                Show(() => !loading.Value && preview.Value is not { Blocked: false },
                    () => owner.AlertButton(L("try_again"), () => Refresh(), primary: true).TestId("move-refresh"),
                    () => owner.AlertButton(L("action"), Start, primary: true).TestId("move-apply")
                        .Enabled(() => !working.Value && !loading.Value && owner.Online && !owner.ViewOnly)))
                .Gap(8).Justify(Justify.End);
            return Column(ScrollView(body).MaxHeight(Math.Max(100, owner.window.Size.Height * .76f - 154)),
                Show(() => working.Value, () => SettingsDetailText(L("working"))), actions).AlignItems(Align.Stretch).Gap(10);
        }

        private Node Details(ProjectMovePreview info)
        {
            var list = Column().AlignItems(Align.Stretch).Gap(8);
            if (info.Blocked)
            {
                list.Add(Text(L("blocked")).Color(Design.Danger).FontWeight(600));
                foreach (var message in info.Blockers) list.Add(Text(message).Wrap());
            }
            if (!info.Blocked || info.Destination.Length > 0)
            {
                list.Add(Text(L("location")).FontWeight(600));
                list.Add(owner.ProjectPathField(TextField(() => root.Value, value => root.Value = value))
                    .AccessibleName(L("location")).Placeholder(L("root_placeholder")).ClearButton(false)
                    .TestId("move-destination").Enabled(() => !working.Value));
                list.Add(SettingsDetailText(ToTarget(info.Destination.Length > 0 ? "root_hint" : "root_needed")));
            }
            list.Add(Column(Text(L("code")).FontWeight(600), Text(info.Code).Wrap(),
                    Text(L("threads")).FontWeight(600), Text(info.Threads).Wrap())
                .Padding(12).Gap(6).Background(Design.Canvas).CornerRadius(8).Border(1, Design.Border));
            if (info.Ignored.Length > 0)
            {
                list.Add(CheckBox(info.Include, () => include.Value, value => include.Value = value)
                    .Enabled(() => !working.Value).TestId("move-ignored"));
                list.Add(SettingsDetailText(L("ignored_note")));
                list.Add(Text(string.Join("\n", info.Ignored.Take(6))).Wrap().Selectable());
                if (info.Ignored.Length > 6)
                    list.Add(SettingsDetailText(L("ignored_more").Replace("%{count}", (info.Ignored.Length - 6).ToString())));
            }
            if (info.Relayed) list.Add(Text(L("relayed")).Color(Design.Warning).Wrap());
            if (!info.Blocked) list.Add(SettingsDetailText(info.Note));
            return list;
        }
    }
}
