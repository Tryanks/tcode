using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Input;
using static Fuju.UI;
using static Fuju.Fluent.FluentUI;

namespace Tcode;

public sealed partial class Workspace
{
    internal async Task<bool> ConfirmQuit()
    {
        if (!IsLocalHost || replica.Activity is not JsonObject activity) return true;
        var threads = activity.Select(pair => pair.Value).OfType<JsonObject>().ToArray();
        int working = threads.Count(s => (bool?)s["working"] == true);
        int background = threads.Count(s => s["background"] is JsonObject jobs &&
            ((int?)jobs["agents"] > 0 || (int?)jobs["tasks"] > 0));
        if (working + background == 0) return true;
        string message = L(working > 0 ? "quit.description" : "quit.description_background")
            .Replace("%{count}", (working > 0 ? working : background).ToString());
        return await Dialog.Show(L("quit.title"), message, L("quit.confirm"), close: L("settings.cancel")) == ContentDialogResult.Primary;
    }

    internal async Task ShutDownForQuit()
    {
        var current = ownedConnection;
        ownedConnection = null;
        if (current != null) await current.DisposeAsync().ConfigureAwait(false);
    }

    private async Task ExportThread(string id, string format)
    {
        var owner = paneOwner ?? this;
        var access = owner.threadAccessRevision;
        var result = await Query("render_thread_export", new() { ["session_id"] = id, ["format"] = format });
        if (access != owner.threadAccessRevision || (string?)result?["type"] != "thread_export" || result["content"] is not JsonObject artifact) return;
        var bytes = Convert.FromBase64String(artifact["bytes"]!.ToString());
        var name = (string?)artifact["suggested_name"] ?? id;
        var choice = await Dialog.Show(new ContentDialog
        {
            Title = L("export.title"), Content = () => Text(name).Wrap(),
            PrimaryButtonText = L("export.save"), SecondaryButtonText = L("export.copy"),
            CloseButtonText = L("settings.cancel")
        });
        if (access != owner.threadAccessRevision) return;
        if (choice == ContentDialogResult.Primary)
            await FilePicker.Save(new() { SuggestedName = name }, (stream, token) => stream.WriteAsync(bytes, token).AsTask());
        else if (choice == ContentDialogResult.Secondary && window.Clipboard != null)
            await window.Clipboard.SetTextAsync(Encoding.UTF8.GetString(bytes));
    }

    private Node PaletteView()
    {
        var search = new Signal<string>("");
        IEnumerable<(string Name, Action Go)> Matches()
        {
            _ = IndexRevision;
            var pane = ActivePane;
            var active = pane.View ?? this;
            var actions = new List<(string Name, Action Go)>
            {
                (L("palette.open_settings"), () => Page = "settings"),
                (L("hosts.title"), showMachines),
                (L("palette.toggle_terminal"), () => ShowPanePage("tools")),
            };
            if (!ViewOnly) actions.Add((L("chat.new_thread"), () => _ = NewThread()));
            if (active.CanOpenEditor) actions.Add((L("chat.open_zed"), () => _ = active.OpenEditor()));
            if (pane.Thread.SessionId.Length > 0)
            {
                string id = pane.Thread.SessionId;
                actions.Add((L("palette.export_jsonl"), () => _ = ExportThread(id, "jsonl")));
                actions.Add((L("palette.export_markdown"), () => _ = ExportThread(id, "markdown")));
            }
            actions.AddRange(replica.Projects.Values.Select(project =>
                ((string?)project["name"] ?? "", (Action)(() => { ProjectFilter = project["id"]!.ToString(); Page = "threads"; }))));
            actions.AddRange(replica.Sessions.Values.Select(session =>
                ((string?)session["title"] ?? "", (Action)(() => SelectSession(session["id"]!.ToString())))));
            return actions.Where(a => a.Name.Contains(search.Value, StringComparison.CurrentCultureIgnoreCase)).Take(50);
        }
        return Column(TextField(() => search.Value, v => search.Value = v).Placeholder(L("palette.placeholder")),
            ScrollView(Dynamic(() => Column(Matches().Select(entry =>
                (Node)SubtleButton(entry.Name, () => { OpenConversation(); entry.Go(); })).ToArray()))).Grow()
        ).Padding(16).Gap(6).AlignItems(Align.Stretch);
    }

    private Node WithShortcuts(Node node) => node.OnKeyDown(e =>
    {
        if (MigrationState.Length > 0) return;
        if (e.Matches(new KeyChord('k', KeyModifiers.Primary))) Page = Page == "palette" ? "chat" : "palette";
        else if (e.Matches(new KeyChord(',', KeyModifiers.Primary))) Page = "settings";
        else if (e.Key == Key.Escape && Page is "tools" or "settings" or "palette") OpenConversation();
        else
        {
            for (int i = 1; i <= 9; i++)
            {
                if (!e.Matches(new KeyChord((char)('0' + i), KeyModifiers.Primary))) continue;
                if (FilteredSessions().ElementAtOrDefault(i - 1) is { } row) SelectSession(row["id"]!.ToString());
                e.Handled = true;
                break;
            }
            return;
        }
        e.Handled = true;
    });
}
