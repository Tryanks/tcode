using System.Text;
using System.Text.Json.Nodes;
using Fuju;
using Fuju.Fluent;
using Fuju.Input;
using Fuju.Theming;
using Fuju.Accessibility;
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
        if (!window.IsVisible || window.State == WindowState.Minimized) window.Activate();
        int count = working > 0 ? working : background;
        string key = working > 0 ? "quit.description" : "quit.description_background";
        string message = L(count == 1 ? key + "_one" : key).Replace("%{count}", count.ToString());
        return await SettingsAlert(L("quit.title"), message, "quit.confirm", danger: true);
    }

    internal Task ShutDownForQuit()
    {
        FlushDrafts();
        var current = ownedConnection;
        ownedConnection = null;
        return ownedDelivery.FinishAsync(current);
    }

    private async Task ExportThread(string id, string format)
    {
        var owner = paneOwner ?? this;
        var access = owner.threadAccessRevision;
        var current = connection;
        if (current == null || !Online)
        {
            await ShowWorkspaceNotice(L("errors.export_thread").Replace("%{error}", L("pull_requests.result.connection_lost")));
            return;
        }

        try
        {
            var result = await current.RequestAsync("query", "render_thread_export",
                new JsonObject { ["session_id"] = id, ["format"] = format }, Unmounted).ConfigureAwait(false);
            if ((string?)result?["type"] == "thread_export" && result["content"] is JsonObject artifact)
                window.Post(() =>
                {
                    if (Current(current) && owner.threadAccessRevision == access)
                        _ = DeliverThreadExport(id, artifact, access);
                });
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested || current.Closed) { }
        catch (Exception error)
        {
            window.Post(() =>
            {
                if (Current(current) && owner.threadAccessRevision == access)
                    _ = ShowWorkspaceNotice(L("errors.export_thread").Replace("%{error}", error.Message));
            });
        }
    }

    private async Task DeliverThreadExport(string id, JsonObject artifact, int access)
    {
        var owner = paneOwner ?? this;
        var encoded = (string)artifact["bytes"]!;
        var bytes = Convert.FromBase64String(encoded);
        var name = (string?)artifact["suggested_name"] ?? id;
        var summary = L("export.ready").Replace("%{name}", name).Replace("%{size}", ExportSize(bytes.Length));
        await SettingsDialog(L("export.title"), close =>
        {
            bool MayDeliver() => access == owner.threadAccessRevision && !Unmounted.IsCancellationRequested;

            async Task Copy()
            {
                if (!MayDeliver() || window.Clipboard is not { } clipboard) return;
                try
                {
                    await clipboard.SetTextAsync(Encoding.UTF8.GetString(bytes)).ConfigureAwait(false);
                    window.Post(() => { close(true); _ = owner.ShowWorkspaceNotice(L("export.copied"), success: true); });
                }
                catch (Exception ex) { window.Post(() => { close(false); _ = owner.ShowWorkspaceNotice(ex.Message); }); }
            }

            var actions = Row(AlertButton(L("export.cancel"), () => close(false)),
                    AlertButton(L("export.copy"), () => _ = Copy())).AlignItems(Align.Center).Justify(Justify.End).Gap(8);
#if TCODE_BROWSER
            actions.Add(AlertButton(L("export.download"), () =>
            {
                if (!MayDeliver()) return;
                BrowserDownloads.Offer(name, bytes);
                close(true);
                _ = owner.ShowWorkspaceNotice(L("export.downloaded").Replace("%{name}", name), success: true);
            }, primary: true));
#elif !IOS && !ANDROID
            async Task Save()
            {
                if (!MayDeliver()) return;
                string? directory = IsLocalHost ? (string?)ThreadMeta(id)?["cwd"] : Environment.CurrentDirectory;
                var options = new SaveFileOptions { SuggestedName = name, Owner = window,
                    StartIn = directory != null && Directory.Exists(directory) ? FolderItem.FromPath(directory) : null };
                close(true);
                try
                {
                    var file = await FilePicker.Save(options, (stream, token) => stream.WriteAsync(bytes, token).AsTask(),
                        Unmounted).ConfigureAwait(false);
                    if (file != null) window.Post(() => _ = owner.ShowWorkspaceNotice(L("export.saved").Replace("%{name}", file.Name), success: true));
                }
                catch (OperationCanceledException) { }
                catch (Exception ex) { window.Post(() => _ = owner.ShowWorkspaceNotice(ex.Message)); }
            }
            actions.Add(AlertButton(L("export.save"), () => RunInConversation(Save), primary: true));
#endif
            return Column(Text(summary).FontSize(Design.Compact ? 16 : 14).LineHeight(Design.Compact ? 24 : 20)
                    .Color(Design.Muted).Wrap(), actions).AlignItems(Align.Stretch).Gap(16);
        }, compactSheet: true);
    }

    private static string ExportSize(int bytes)
    {
        if (bytes < 1024) return $"{bytes} B";
        if (bytes < 1024 * 1024) return FormattableString.Invariant($"{bytes / 1024d:0.0} KB");
        if (bytes < 1024 * 1024 * 1024) return FormattableString.Invariant($"{bytes / (1024d * 1024):0.0} MB");
        return FormattableString.Invariant($"{bytes / (1024d * 1024 * 1024):0.0} GB");
    }

    internal Func<IEnumerable<(Workspace Host, string Id)>>? GroupNavigation { get; init; }

    internal IEnumerable<(Workspace Host, string Id)> VisibleThreads(bool sectioned)
    {
        if (sectioned && (!Online || (string?)Scope?["type"] != "full")) return [];
        return SidebarEntries(sectioned).Where(row => row.ThreadId != null).Select(row => (this, row.ThreadId!));
    }

    private void NavigateThread(int index, int step = 0)
    {
        var rows = (groupSidebar?.Invoke() == true && GroupNavigation != null ? GroupNavigation() : VisibleThreads(false)).ToList();
        if (rows.Count == 0) return;
        if (step != 0)
        {
            string active = ThreadLead(ActivePane.Thread.SessionId);
            int current = rows.FindIndex(row => row.Host == this && row.Id == active);
            index = current < 0 ? (step > 0 ? 0 : rows.Count - 1) : (current + step + rows.Count) % rows.Count;
        }
        if (index >= rows.Count) return;
        var (host, id) = rows[index];
        OnPaletteHost(host, () => host.SelectSession(id));
    }

    private void WindowShortcut(Action<Workspace> command)
    {
        var target = GroupWindow == null ? this : GroupWindow.SelectedWorkspace;
        if (target is { IsMounted: true, MigrationState.Length: 0 } && window.FocusedNode is not TerminalViewport)
            command(target);
    }

    private void TogglePalette()
    {
        if (Page == "palette") DismissPalette(); else OpenPalette();
    }

    private Node WithShortcuts(Node node)
    {
        void Navigate(int index, int step = 0) => WindowShortcut(w =>
        {
            if (w.Page is not ("palette" or "settings" or "family" or "settled")) w.NavigateThread(index, step);
        });
        for (int i = 0; i < 9; i++)
        {
            int index = i;
            node.Shortcut(new KeyChord((char)('1' + i), KeyModifiers.Primary), () => Navigate(index));
        }
        return node
            .Shortcut(new KeyChord(Key.Tab, KeyModifiers.Control), () => Navigate(0, 1))
            .Shortcut(new KeyChord(Key.Tab, KeyModifiers.Control | KeyModifiers.Shift), () => Navigate(0, -1))
            .Shortcut(new KeyChord('k', KeyModifiers.Primary), () => WindowShortcut(w => w.TogglePalette()))
            .Shortcut(new KeyChord(',', KeyModifiers.Primary), () => WindowShortcut(w => w.Page = "settings"))
            .OnKeyDown(WorkspaceKey);
    }

    private void WorkspaceKey(KeyEventArgs e)
    {
        if (e.Handled || MigrationState.Length > 0 || window.FocusedNode is TerminalViewport) return;
        if (e.Key == Key.Escape)
        {
            if (!BackPage(Design.CompactFor(window))) return;
        }
        else if (Page is "palette" or "settings" or "family" or "settled") return;
        else if (e.Matches(new KeyChord('z', KeyModifiers.Primary)))
        {
            if (window.FocusedNode is TextEditorNode || !UndoLastThreadAction()) return;
        }
        else return;
        e.Handled = true;
    }
}
