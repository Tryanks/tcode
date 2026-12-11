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
#if TCODE_BROWSER
            actions.Add(AlertButton(L("export.download"), () =>
            {
                if (!MayDeliver()) return;
                try
                {
                    DownloadThread(name, (string?)artifact["mime"] ?? "application/octet-stream", encoded);
                    close(true);
                    _ = owner.ShowWorkspaceNotice(L("export.downloaded").Replace("%{name}", name), success: true);
                }
                catch (Exception ex) { close(false); _ = owner.ShowWorkspaceNotice(ex.Message); }
            }));
#elif !IOS && !ANDROID
            async Task Save()
            {
                if (!MayDeliver()) return;
                string? directory = IsLocalHost ? (string?)ThreadMeta(id)?["cwd"] : Environment.CurrentDirectory;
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
            actions.Add(AlertButton(L("export.save"), () => _ = Save(), primary: true));
#endif
            return Column(Text(summary).FontSize(Design.Compact ? 16 : 14).LineHeight(Design.Compact ? 24 : 20)
                    .Color(Design.Muted).Wrap(), actions).AlignItems(Align.Stretch).Gap(16);
        }, compactSheet: true);
    }

#if TCODE_BROWSER
    [System.Runtime.InteropServices.JavaScript.JSImport("globalThis.tcodeBrowser.download")]
    private static partial void DownloadThread(string name, string mimeType, string base64);
#endif

    private static string ExportSize(int bytes)
    {
        if (bytes < 1024) return $"{bytes} B";
        if (bytes < 1024 * 1024) return FormattableString.Invariant($"{bytes / 1024d:0.0} KB");
        if (bytes < 1024 * 1024 * 1024) return FormattableString.Invariant($"{bytes / (1024d * 1024):0.0} MB");
        return FormattableString.Invariant($"{bytes / (1024d * 1024 * 1024):0.0} GB");
    }

    private string paletteOrigin = "chat";
    private string MainPage => Page == "palette" ? paletteOrigin : Page;

    internal Func<IReadOnlyList<Workspace>>? ProjectPickerHosts { get; init; }
    private string? paletteProject;

    private void OpenPalette() => OpenPalette(null);

    private void OpenPalette(string? project)
    {
        if (Page == "palette") return;
        paletteProject = project;
        paletteOrigin = Page;
        Page = "palette";
    }

    private void DismissPalette() => Page = paletteOrigin;

    private sealed record PaletteItem(string Title, string Icon, string Group, Action Select, string? Detail = null,
        JsonNode? ProjectIcon = null, string? HostName = null, long? UpdatedAt = null, bool Current = false);

    // Match the scoring in crates/core/src/fuzzy.rs, including the bonus for consecutive letters.
    private static int? PaletteScore(string query, string title)
    {
        if (query.Length == 0) return 0;
        var letters = query.ToLowerInvariant().EnumerateRunes().ToArray();
        int matched = 0, position = 0, last = -1, score = 0;
        foreach (var letter in title.ToLowerInvariant().EnumerateRunes())
        {
            if (letter == letters[matched])
            {
                score += last < 0 ? 5 - Math.Min(5, position) : last + 1 == position ? 10 : 1;
                last = position;
                if (++matched == letters.Length) return score;
            }
            position++;
        }
        return null;
    }

    private List<PaletteItem> DraftProjectMatches(string query)
    {
        var attached = ProjectPickerHosts?.Invoke();
        IReadOnlyList<Workspace> hosts = attached is { Count: > 0 } ? attached : [this];
        bool several = hosts.Count > 1;
        var items = new List<PaletteItem>();
        foreach (var host in hosts)
        {
            _ = host.IndexRevision;
            if (host.ViewOnly || several && !host.Online) continue;
            string? hostName = several ? host.HostLabel?.Invoke() ?? host.HostId : null;
            var lastActivity = host.Common.Sessions.Values.Where(InThreadRoster)
                .GroupBy(row => Field(row, "project_id")).ToDictionary(group => group.Key,
                    group => group.Max(row => (long?)row["updated_at"]));
            bool hasQuick = false;
            void Add(string id, string title, JsonNode? artwork, long? updatedAt)
            {
                if (PaletteScore(query, title) == null && !(hostName?.StartsWith(query, StringComparison.CurrentCultureIgnoreCase) ?? false)) return;
                items.Add(new(title, artwork == null ? "message-square" : "folder", "", () =>
                {
                    if (host != this) host.ActivateForNotification?.Invoke();
                    _ = host.StartProjectThread(id);
                }, ProjectIcon: artwork, HostName: hostName, UpdatedAt: updatedAt, Current: host == this && paletteProject == id));
            }
            foreach (var project in host.Projects)
            {
                string id = Field(project, "id");
                long? last = lastActivity.GetValueOrDefault(id);
                if (Flag(project, "quick_chat"))
                {
                    if (!hasQuick) Add("", L("sidebar.quick_chat"), null, last);
                    hasQuick = true;
                }
                else Add(id, Field(project, "name"), project, last);
            }
            if (!hasQuick) Add("", L("sidebar.quick_chat"), null, null);
        }
        return items.OrderByDescending(item => item.UpdatedAt).ThenBy(item => item.Title, StringComparer.CurrentCultureIgnoreCase).ToList();
    }

    private Node PaletteView()
    {
        bool picker = paletteProject != null;
        var search = new Signal<string>("");
        int initial = picker ? DraftProjectMatches("").FindIndex(item => item.Current) : 0;
        var selected = new Signal<int>(Math.Max(0, initial));
        var messageResults = new Signal<JsonNode?>(null);
        int request = 0;
        void SearchFor(string value)
        {
            search.Value = value;
            selected.Value = 0;
            messageResults.Value = null;
            int generation = ++request;
            if (!picker && value.Trim().Length > 0 && !value.TrimStart().StartsWith('>')) _ = SearchContent(value.Trim(), generation, threadAccessRevision);
        }
        async Task SearchContent(string query, int generation, int access)
        {
            try { await Task.Delay(160, Unmounted); }
            catch (OperationCanceledException) { return; }
            bool CurrentSearch() => request == generation && threadAccessRevision == access && Page == "palette";
            if (!CurrentSearch()) return;
            var response = await Query("search_session_content", new() { ["query"] = query, ["limit"] = 50 });
            if (CurrentSearch()) messageResults.Value = response?["content"];
        }
        var active = ActivePane.View ?? this;
        List<PaletteItem> Matches()
        {
            _ = IndexRevision;
            if (picker) return DraftProjectMatches(search.Value.Trim());
            var entries = new List<PaletteItem>();
            void Command(string key, string icon, Action action) =>
                entries.Add(new(L(key), icon, L("palette.actions"), action));
            if (!ViewOnly)
            {
                if ((string?)Scope?["type"] == "full")
                    Command("sidebar.quick_chat", "plus", () => _ = SelectResult(SendCommand("start_scratch_draft")));
                foreach (var project in Projects)
                {
                    var id = (string?)project["id"];
                    var label = (string?)project["name"] ?? "";
                    entries.Add(new(L("palette.new_thread").Replace("%{project}", label), "folder", L("palette.actions"),
                        () => { ProjectFilter = id ?? ""; _ = NewThread(); }, ProjectIcon: project));
                }
            }
            Command("palette.open_settings", "settings", () => Page = "settings");
            Command("palette.toggle_theme", "moon", () => DevicePreferences.Save(
                JsonValue.Create(WindowHost.Current?.Theme.IsDark == true ? "light" : "dark"), "appearance"));
            if (ActivePane.Thread.SessionId.Length > 0)
            {
                Command("palette.toggle_diff", "panel-right", () => active.OpenTool("diff"));
                if (active.ToolAllowed("terminals")) Command("palette.toggle_terminal", "square-terminal", () => active.OpenTool("terminal"));
                if (active.PreviewEnabled && active.ToolAllowed("preview")) Command("palette.open_preview", "globe", () => active.OpenTool("preview"));
            }
            if (!Design.Compact)
            {
                foreach (var (key, icon, action) in AvailablePaneActions())
                    Command(key, icon, action);
            }
            if (!ViewOnly && (string?)Scope?["type"] == "full")
                Command("palette.check_updates", "inbox", () => active.Command("check_provider_versions"));
            if (ActivePane.Thread.SessionId is { Length: > 0 } threadId)
            {
                var id = threadId;
                if (!ViewOnly && ThreadMeta(id)?["worktree"] != null)
                    Command("palette.merge_worktree", "inbox", () => active.Command("merge_worktree", SessionFields(id)));
                if (active.CanOpenEditor) Command("chat.open_zed", "external-link", () => _ = active.OpenEditor());
                Command("palette.export_jsonl", "file-text", () => _ = ExportThread(id, "jsonl"));
                Command("palette.export_markdown", "file-text", () => _ = ExportThread(id, "markdown"));
            }
            Command("hosts.title", "monitor", showMachines);
            string query = search.Value.Trim();
            bool actionsOnly = query.StartsWith('>');
            if (actionsOnly) query = query.TrimStart('>').TrimStart();
            List<PaletteItem> Ranked(IEnumerable<PaletteItem> items) => items
                .Select(item => (Item: item, Score: PaletteScore(query, item.Title)))
                .Where(match => match.Score.HasValue).OrderByDescending(match => match.Score)
                .Select(match => match.Item).ToList();
            var matching = Ranked(entries);
            if (actionsOnly) return matching;
            matching.AddRange(Ranked(replica.Sessions.Values.Select(row =>
            {
                var project = replica.Projects.GetValueOrDefault((string?)row["project_id"] ?? "");
                return new PaletteItem((string?)row["title"] ?? "", "square-terminal", L("palette.threads"),
                    () => SelectSession(row["id"]!.ToString()), (string?)project?["name"]);
            })));
            foreach (var hit in Replica.Items(messageResults.Value?["hits"]))
            {
                if ((string?)hit["session_id"] is not { } id) continue;
                matching.Add(new((string?)hit["session_title"] ?? id, "message-square", L("palette.messages"),
                    () => OpenAtEntry(id, (string?)hit["entry_id"]), (string?)hit["snippet"]));
            }
            return matching;
        }
        void Choose(PaletteItem item) { DismissPalette(); item.Select(); }
        string placeholder = L(picker ? "palette.projects_placeholder" : "palette.placeholder");
        var input = TextField(() => search.Value, SearchFor)
            .Placeholder(placeholder).AccessibleName(placeholder).TestId("palette-query").Height(38).Grow()
            .Foreground(Design.Ink).Font(Design.Sans).FontSize(14).Background(Color.Transparent).Border(0, Color.Transparent)
            .Hover(s => s.Background(Color.Transparent).BorderWidth(0))
            .Focused(s => s.Background(Color.Transparent).BorderWidth(0));
        var results = ScrollView(Dynamic(() =>
        {
            var items = Matches();
            var rows = Column().AlignItems(Align.Stretch).Padding(Design.Compact ? 16 : 8, 8);
            if (picker) rows.Role(SemanticRole.ListBox).AccessibleName(L("palette.projects_results"));
            if (items.Count == 0) rows.Add(Text(L("palette.no_matches")).Padding(8).Foreground(Design.Muted));
            string? group = null;
            for (int i = 0; i < items.Count; i++)
            {
                var item = items[i];
                if (!picker && group != item.Group)
                {
                    rows.Add(Text(item.Group).FontSize(12).LineHeight(16).FontWeight(500).Foreground(Design.Muted).Padding(8, 4));
                    group = item.Group;
                }
                int index = i;
                if (picker)
                {
                    Node art = item.ProjectIcon == null ? Design.Icon(item.Icon, 16).Foreground(Design.Muted) : ProjectArtwork(item.ProjectIcon, 16);
                    var name = Text(item.Title).MaxLines(1).FontSize(Design.Compact ? 16 : 14).FontWeight(item.Current ? 500 : 400);
                    var line = Row(art, name).Gap(8).AlignItems(Align.Center);
                    if (item.HostName != null) line.Add(Text(item.HostName).MaxLines(1).FontSize(12).Color(Design.Muted));
                    line.Add(Spacer().Grow());
                    if (item.UpdatedAt.HasValue) line.Add(Text(ThreadAge(item.UpdatedAt.Value)).FontSize(12).Color(Design.Muted));
                    line.Add(item.Current ? Design.Icon("check", 16).Foreground(Design.Blue) : Stack().Width(16));
                    rows.Add(Column(line.Height(Design.Compact ? 44 : 32).Padding(Design.Compact ? 12 : 10, 0).CornerRadius(8)
                        .Background(() => selected.Value == index ? window.Theme.Get(Design.Active) : Color.Transparent)
                        .Hover(st => st.Background(Design.Hover)).Role(SemanticRole.ListBoxOption)
                        .AccessibleName(item.HostName == null ? item.Title : item.Title + " · " + item.HostName)
                        .Semantics(st => st.Selected(selected.Value == index)).Clickable(() => Choose(item))).AlignItems(Align.Stretch).Padding(0, 0, 0, 4));
                    continue;
                }
                var text = Column(Text(item.Title).MaxLines(1)).MinWidth(0).Grow();
                if (item.Detail is { Length: > 0 })
                    text.Add(Text(item.Detail).MaxLines(1).FontSize(12).Foreground(Design.Muted));
                Node icon = item.ProjectIcon != null ? ProjectArtwork(item.ProjectIcon, 16) : Design.Icon(item.Icon, 16).Foreground(Design.Muted);
                rows.Add(Column(Row(icon, text)
                    .AlignItems(Align.Center).Height(Design.Compact ? 56 : 48).Padding(Design.Compact ? 12 : 10, 0).Gap(Design.Compact ? 8 : 6).CornerRadius(10)
                    .Background(() => selected.Value == index ? Design.Active : Design.Sidebar)
                    .Hover(s => s.Background(Design.Hover)).Role(SemanticRole.Button).AccessibleName(item.Title)
                    .Clickable(() => Choose(item))).AlignItems(Align.Stretch).Padding(0, 0, 0, 4));
            }
            return rows;
        })).Grow();
        var card = Column(Row(Design.Icon("search", 16).Foreground(Design.Muted), input)
                .Height(Design.Compact ? 44 : 40).Padding(8, 0).Gap(Design.Compact ? 4 : 3).AlignItems(Align.Center),
            results).AlignItems(Align.Stretch).Padding(Design.Compact ? 0 : 1).CornerRadius(14).Background(Design.Popover).Border(1, Design.Border)
            .Elevation(Design.OverlayShadow).Clip().FocusScope(contain: true).TestId("command-palette");
        if (!Design.Compact)
        {
            var footer = Row(Text(L("palette.navigate")), Text(L("palette.select")), Text(L("palette.close")))
                .FontSize(12).Foreground(Design.Muted).Gap(12).Padding(8, 0).Height(28).AlignItems(Align.Center);
            if (picker) { footer.Add(Spacer().Grow()); footer.Add(Text(L("palette.recent_first"))); }
            card.Add(footer);
        }
        card.Width(() => Design.Compact ? window.Size.Width : Math.Min(640, Math.Max(120, window.Size.Width - 32)))
            .Height(() => Math.Min(456, Math.Max(100, window.Size.Height - (Design.Compact ? 52 : 112))))
            .OnKeyDown(e =>
            {
                var matches = Matches();
                if (matches.Count == 0) return;
                if (e.Key == Key.ArrowDown) selected.Value = (selected.Value + 1) % matches.Count;
                else if (e.Key == Key.ArrowUp) selected.Value = (selected.Value - 1 + matches.Count) % matches.Count;
                else if (e.Key == Key.Enter) Choose(matches[Math.Min(selected.Value, matches.Count - 1)]);
                else return;
                e.Handled = true;
            });
        window.Post(() => { if (input.IsMounted) input.Focus(); });
        return Stack(Stack().Background(Design.Scrim).Clickable(DismissPalette),
            Column(card).AlignItems(Align.Center).Justify(Design.Compact ? Justify.End : Justify.Start)
                .Padding(top: Design.Compact ? 0 : 96)).AlignItems(Align.Stretch).Grow();
    }

    private Node WithShortcuts(Node node) => node.OnKeyDown(e =>
    {
        if (MigrationState.Length > 0) return;
        if (e.Matches(new KeyChord('k', KeyModifiers.Primary)))
        {
            if (Page == "palette") DismissPalette(); else OpenPalette();
        }
        else if (e.Matches(new KeyChord(',', KeyModifiers.Primary))) Page = "settings";
        else if (e.Key == Key.Escape && Page == "arrange") Page = arrangeOrigin;
        else if (e.Key == Key.Escape && Page == "settings") SettingsBack();
        else if (e.Key == Key.Escape && Page == "hosts") CloseMachinePicker?.Invoke();
        else if (e.Key == Key.Escape && Page == "palette") DismissPalette();
        else if (e.Key == Key.Escape && Page == "tools")
        {
            if (Design.Compact && selectedPrKey != null) ClearPullRequests();
            else OpenConversation();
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
