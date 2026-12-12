using Fuju;
using Fuju.Input;
using Fuju.Theming;
using static Fuju.UI;
using static Fuju.Fluent.FluentColors;

namespace Tcode;

internal sealed partial class Shell(TcodeApp app, Workspace workspace) : Component
{
    private enum Page { Chat, Files, Terminal, Reviews, Project, Settings, Activity, Preview, Collaboration }
    private readonly Signal<Page> page = new(Page.Chat);
    private readonly Signal<bool> narrow = new(false);
    private readonly Signal<bool> sidebar = new(true);
    private readonly Signal<Guid> selected = new(Guid.Empty);
    private readonly Signal<string> project = new("");
    private readonly Signal<string> query = new("");
    private readonly Signal<string> draft = new("");
    private readonly Signal<string> error = new("");
    private readonly Signal<bool> archived = new(false);
    private readonly Signal<bool> rename = new(false);
    private readonly Signal<bool> busy = new(false);
    private readonly Signal<Message[]> queued = new([]);
    private readonly Signal<Permission?> permission = new(null);
    private readonly Signal<Profile> profile = new(new(Harness.Codex));
    private readonly Signal<int> libraryVersion = new(0);
    private readonly Dictionary<(string, Guid), (string Text, AgentImage[] Images)> drafts = [];
    private readonly Dictionary<string, CollaborationPage> teams = [];
    private readonly Dictionary<string, WorkspaceTools> tools = [];
    private readonly Dictionary<string, WorkspaceTerminal> terminals = [];
    private readonly Dictionary<string, PullRequests> reviews = [];
    private AppWindow window = null!;
    private Transcript transcript = null!;
    private PreviewPage? preview;
    private View state = null!;
    private int refreshPosted;

    protected override Node Build()
    {
        window = AppWindow.Current;
        transcript = new(window);
        state = workspace.Snapshot();
        if (project.Peek().Length == 0) Initialize();
        else UpdateChat(state.Data.Find(selected.Peek()));
        workspace.Changed += ScheduleRefresh;
        Unmounted.Register(() =>
        {
            workspace.Changed -= ScheduleRefresh;
            transcript.Dispose();
            preview?.Dispose();
            preview = null;
            foreach (var terminal in terminals.Values) terminal.Dispose();
            terminals.Clear();
        });
        Effect.Start(() =>
        {
            bool small = window.Size.Width < 820;
            if (narrow.Peek() == small) return;
            narrow.Value = small;
            sidebar.Value = !small;
        });
        return Row(
            Show(() => sidebar.Value, Sidebar),
            Show(() => !narrow.Value || !sidebar.Value, () => Column(
                Header(),
                Show(() => error.Value.Length != 0, () =>
                    Dynamic(() => InfoBar(InfoBarSeverity.Error, "Tcode", error.Value, closed: () => error.Value = ""))),
                Dynamic(Content).Grow().MinHeight(0))
                .AlignItems(Align.Stretch).Background(LayerFillColorDefault).Grow().MinWidth(0)))
            .AlignItems(Align.Stretch).Background(SolidBackgroundFillColorBase).Grow();
    }

    private void Initialize()
    {
        project.Value = state.Data.Projects.FirstOrDefault() ?? "";
        narrow.Value = window.Size.Width < 820;
        sidebar.Value = !narrow.Value;
        if (project.Value.Length == 0) page.Value = Page.Project;
        else Select(project.Value, state.Data.Threads.Where(t => t.Directory == project.Value && !t.Archived).MaxBy(t => t.Updated)?.Id ?? Guid.Empty);
    }

    private void ScheduleRefresh()
    {
        if (Interlocked.Exchange(ref refreshPosted, 1) != 0) return;
        try
        {
            window.Post(() =>
            {
                Interlocked.Exchange(ref refreshPosted, 0);
                if (!Unmounted.IsCancellationRequested) Refresh();
            });
        }
        catch (InvalidOperationException) { Interlocked.Exchange(ref refreshPosted, 0); }
    }

    private void Refresh()
    {
        View before = state;
        state = workspace.Snapshot();
        if (state.StorageError is { } failure) error.Value = "Unable to save changes. " + failure;
        var id = selected.Peek();
        var thread = state.Data.Find(id);
        if (thread?.Archived == true && before.Data.Find(id)?.Archived != true)
        {
            Select(project.Peek(), Guid.Empty);
            return;
        }
        if (before.Data.Profiles != state.Data.Profiles && id == Guid.Empty)
            profile.Value = state.Data.Resolve(profile.Peek().Provider);
        if (before.Data.Projects != state.Data.Projects || before.Active.Count != state.Active.Count ||
            before.Data.Threads.Length != state.Data.Threads.Length ||
            !before.Data.Threads.Zip(state.Data.Threads).All(pair =>
                pair.First.Title == pair.Second.Title && pair.First.Archived == pair.Second.Archived &&
                pair.First.Pinned == pair.Second.Pinned && pair.First.Updated == pair.Second.Updated) ||
            state.Active.Any(p => !before.Active.TryGetValue(p.Key, out var old) || old != p.Value))
            libraryVersion.Value = libraryVersion.Peek() + 1;
        UpdateChat(thread);
    }

    private void UpdateChat(Conversation? thread)
    {
        bool running = state.Active.TryGetValue(selected.Peek(), out var request);
        busy.Value = running;
        permission.Value = request;
        queued.Value = thread?.Queue ?? [];
        transcript.Update(thread?.Messages ?? [], running);
    }

    private void Select(string path, Guid id)
    {
        var previous = (project.Peek(), selected.Peek());
        if (draft.Peek().Length != 0 || attachments.Peek().Length > 0) drafts[previous] = (draft.Peek(), attachments.Peek());
        else drafts.Remove(previous);
        state = workspace.Snapshot();
        var thread = state.Data.Find(id);
        selected.Value = id;
        project.Value = path;
        profile.Value = thread?.Agent ?? state.Data.Resolve(state.Data.DefaultAgent);
        drafts.TryGetValue((path, id), out var saved);
        draft.Value = saved.Text ?? "";
        attachments.Value = saved.Images ?? [];
        rename.Value = false;
        libraryVersion.Value = libraryVersion.Peek() + 1;
        UpdateChat(thread);
        Navigate(Page.Chat);
    }

    private void Navigate(Page next)
    {
        if (narrow.Peek()) sidebar.Value = false;
        page.Value = project.Peek() == "" && next is not (Page.Settings or Page.Activity or Page.Preview) ? Page.Project : next;
    }

    private static string FolderName(string path) =>
        Path.GetFileName(path) is { Length: > 0 } folder ? folder : path;

    private static TextNode Caption(string text) => Text(text).TextStyle(FluentTextStyles.Caption).Color(TextFillColorSecondary);
    private static Node Line() => Stack().Height(1).Background(DividerStrokeColorDefault);
    private static Node Glyph(VectorPath icon) => Icon(icon).Width(20).Height(20);

    private static Node Item(VectorPath icon, string title, Action click, bool active = false) =>
        Row(Glyph(icon), Text(title).MaxLines(1).Grow().MinWidth(0))
            .AlignItems(Align.Center).Gap(10).Padding(10, 8).CornerRadius(5)
            .Background(active ? SubtleFillColorSecondary : SubtleFillColorTransparent)
            .Hover(s => s.Background(SubtleFillColorTertiary)).AccessibleName(title)
            .Focusable().Clickable(click);

    private Node Sidebar()
    {
        var rail = Column(
            Row(Icon(FluentIcons.Code24Color).Width(24).Height(24),
                Text("Tcode").TextStyle(FluentTextStyles.Subtitle), Spacer(),
                SubtleButton("Open", () => Navigate(Page.Project)).TestId("open-project"))
                .AlignItems(Align.Center).Gap(8).Padding(6, 4),
            AccentButton("New thread", () => Select(project.Peek(), Guid.Empty)).TestId("new-thread"),
            TextField(() => query.Value, v => query.Value = v).Placeholder("Search threads").AccessibleName("Search threads"),
            Row(Text(() => archived.Value ? "Archived" : "Projects").TextStyle(FluentTextStyles.BodyStrong),
                Spacer(), Dynamic(() => SubtleButton(archived.Value ? "Active" : "Archived", () => archived.Value = !archived.Value)))
                .Padding(4, 0).AlignItems(Align.Center),
            ScrollView(Dynamic(ThreadList)).Grow().MinHeight(0),
            Line(),
            Dynamic(() => Column(
                Item(FluentIcons.PeopleTeam20Regular, "Collaboration", () => Navigate(Page.Collaboration), page.Value == Page.Collaboration),
                Item(FluentIcons.AppFolder20Regular, "Files & Git", () => Navigate(Page.Files), page.Value == Page.Files),
                Item(FluentIcons.WindowConsole20Regular, "Terminal", () => Navigate(Page.Terminal), page.Value == Page.Terminal),
                Item(FluentIcons.BranchRequest20Regular, "Pull requests", () => Navigate(Page.Reviews), page.Value == Page.Reviews),
                Item(FluentIcons.Globe20Regular, "Preview", () => Navigate(Page.Preview), page.Value == Page.Preview),
                Item(FluentIcons.DataUsage20Regular, "Activity", () => Navigate(Page.Activity), page.Value == Page.Activity),
                Item(FluentIcons.Settings20Regular, "Settings", () => Navigate(Page.Settings), page.Value == Page.Settings))
                .Gap(2).AlignItems(Align.Stretch)))
            .Padding(12, 12).Gap(9).AlignItems(Align.Stretch);
        if (narrow.Value) rail.Grow();
        else rail.Width(264);
        return rail;
    }

    private Node ThreadList()
    {
        _ = libraryVersion.Value;
        string filter = query.Value.Trim();
        var list = Column().AlignItems(Align.Stretch).Gap(4);
        foreach (var path in state.Data.Projects)
        {
            var items = state.Data.Threads.Where(t => t.Directory == path && t.Archived == archived.Value &&
                (filter.Length == 0 || t.Title.Contains(filter, StringComparison.OrdinalIgnoreCase) ||
                 t.Messages.Any(m => m.Text.Contains(filter, StringComparison.OrdinalIgnoreCase))))
                .OrderByDescending(t => t.Pinned).ThenByDescending(t => t.Updated).ToArray();
            if ((archived.Value || filter.Length > 0) && items.Length == 0) continue;
            list.Add(Item(FluentIcons.Folder20Regular, FolderName(path), () => Select(path, Guid.Empty),
                path == project.Value && selected.Value == Guid.Empty).ToolTip(path));
            foreach (var thread in items)
            {
                var id = thread.Id;
                bool active = state.Active.TryGetValue(id, out var request);
                string label = request != null ? "Approval · " + thread.Title :
                    active ? "Running · " + thread.Title : thread.Title;
                list.Add(Row(Item(thread.Pinned ? FluentIcons.Pin20Regular : FluentIcons.Chat20Regular, label,
                    () =>
                    {
                        if (thread.Archived) { workspace.Archive(id, false); archived.Value = false; }
                        Select(path, id);
                    }, id == selected.Value).Grow().MinWidth(0).ToolTip(thread.Archived ? "Restore and open" : thread.Title))
                    .Padding(12, 0, 0, 0));
            }
        }
        if (list.Children.IsEmpty) list.Add(Caption(filter.Length != 0 ? "No matches" : archived.Value ? "No archived threads" : "Open a project to begin.").Padding(8));
        return list;
    }

    private Node Header() => Column(
        Row(Stack(Glyph(FluentIcons.PanelLeft20Regular)).Style(ButtonStyles.Subtle)
                .AccessibleName("Toggle sidebar").Focusable().Clickable(() => sidebar.Value = !sidebar.Value).TestId("sidebar"),
            Dynamic(() =>
            {
                _ = libraryVersion.Value;
                var thread = state.Data.Find(selected.Value);
                var title = page.Value switch
                {
                    Page.Settings => "Settings",
                    Page.Activity => "Activity",
                    Page.Preview => "Preview",
                    Page.Project => "Open project",
                    Page.Chat => thread?.Title ?? "New thread",
                    _ => FolderName(project.Value)
                };
                return Text(title).TextStyle(FluentTextStyles.BodyStrong).MaxLines(1).Grow().MinWidth(0);
            }).Grow().MinWidth(0),
            Show(() => page.Value != Page.Chat && project.Value.Length != 0,
                () => Button("Chat", () => Navigate(Page.Chat))),
            Show(() => page.Value == Page.Chat && selected.Value != Guid.Empty, () =>
                Dynamic(() =>
                {
                    _ = libraryVersion.Value;
                    var thread = state.Data.Find(selected.Value);
                    if (thread == null) return null;
                    return SubtleButton("More").MenuFlyout(
                        MenuFlyoutItem("Rename", () => rename.Value = true, FluentIcons.Edit20Regular),
                        MenuFlyoutItem(thread.Pinned ? "Unpin" : "Pin", () => workspace.Pin(thread.Id), FluentIcons.Pin20Regular),
                        MenuFlyoutItem("Export Markdown", () => _ = ExportThread(thread.Id), FluentIcons.Document20Regular),
                        MenuFlyoutItem("Archive", () => workspace.Archive(thread.Id, true), FluentIcons.Archive20Regular, isEnabled: () => !busy.Value));
                })))
            .Padding(12, 10).Gap(10).AlignItems(Align.Center),
        Line()).AlignItems(Align.Stretch);

    private async Task ExportThread(Guid id)
    {
        if (workspace.Snapshot().Data.Find(id) is not { } thread) return;
        try
        {
            await FilePicker.Save(new SaveFileOptions { SuggestedName = $"Tcode-{id:N}.md" },
                thread.Markdown(), Unmounted);
        }
        catch (OperationCanceledException) { }
        catch (Exception ex) { error.Value = ex.Message; }
    }

    private Node Content()
    {
        string path = project.Value;
        Node content;
        switch (page.Value)
        {
            case Page.Project: return OpenProject();
            case Page.Settings: return Preferences();
            case Page.Activity: return new ActivityPage(workspace, Select).Build();
            case Page.Preview:
                preview ??= new(window == app.Desktop);
                content = preview.Build();
                break;
            case Page.Collaboration:
                if (!teams.TryGetValue(path, out var team)) teams[path] = team = new(workspace, path, Select);
                return team.Build();
            case Page.Files:
                if (!tools.TryGetValue(path, out var files)) tools[path] = files = new(path, ChooseProject);
                content = files.Build();
                break;
            case Page.Terminal:
                if (!terminals.TryGetValue(path, out var terminal)) terminals[path] = terminal = new(window, path);
                content = terminal.Build();
                break;
            case Page.Reviews:
                if (!reviews.TryGetValue(path, out var review)) reviews[path] = review = new(window, path);
                content = review.Build();
                break;
            default: return Chat();
        }
        return Stack(content).AlignItems(Align.Stretch).Grow().Padding(12);
    }
}
