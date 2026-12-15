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
        var current = connection;
        if (current == null || !Online)
        {
            await ShowWorkspaceNotice(L("errors.export_thread").Replace("%{error}", L("pull_requests.result.connection_lost")));
            return;
        }

        try
        {
            // The originating thread menu closes immediately. Bring the result back
            // to the workspace even if its transient row has already unmounted.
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
#if !IOS && !ANDROID
            async Task Save()
            {
                if (!MayDeliver()) return;
                string? directory = OperatingSystem.IsBrowser() ? null : IsLocalHost ? (string?)ThreadMeta(id)?["cwd"] : Environment.CurrentDirectory;
                var options = new SaveFileOptions { SuggestedName = name, Owner = window,
                    StartIn = directory != null && Directory.Exists(directory) ? FolderItem.FromPath(directory) : null };
                // Let the modal restore focus before the OS takes ownership of its save dialog.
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
            actions.Add(AlertButton(L(OperatingSystem.IsBrowser() ? "export.download" : "export.save"), () => _ = Save(), primary: true));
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

    private Node WithShortcuts(Node node) => node.OnKeyDown(e =>
    {
        if (MigrationState.Length > 0) return;
        if (e.Matches(new KeyChord('k', KeyModifiers.Primary)))
        {
            if (Page == "palette") DismissPalette(); else OpenPalette();
        }
        else if (e.Matches(new KeyChord(',', KeyModifiers.Primary))) Page = "settings";
        else if (e.Key == Key.Escape)
        {
            if (!BackPage(Design.CompactFor(window))) return;
        }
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
