using Fuju;
using Fuju.Theming;
using static Fuju.UI;
using static Tcode.WorkspaceFiles;
using static Tcode.WorkspaceGit;

namespace Tcode;

internal sealed class WorkspaceTools(string directory, Action<string>? openProject = null)
{
    private static readonly FontFamily Code = new("Cascadia Mono", "Consolas", "Menlo", "DejaVu Sans Mono", "monospace");
    private readonly WorkspaceFiles files = new(directory);
    private readonly WorkspaceGit git = new(directory);
    private readonly Signal<int> page = new(0);
    private readonly Signal<bool> worktrees = new(false);
    private readonly Signal<int> revision = new(0);
    private readonly Signal<string> folder = new("");
    private readonly Signal<string?> selected = new(null);
    private readonly Signal<string> filter = new("");
    private readonly Signal<string> draft = new("");
    private readonly Signal<Document?> document = new(null);
    private readonly Signal<Change?> change = new(null);
    private readonly Signal<Revision?> commit = new(null);
    private readonly Signal<string> feedback = new("");
    private readonly Signal<string> failure = new("");
    private readonly Signal<string> commitMessage = new("");

    public Node Build() => Column(
        Row(
            Segmented(() => page.Value, index =>
            {
                page.Value = index;
                Refresh();
            }, SegmentedItem("Files"), SegmentedItem("Git"), SegmentedItem("History")),
            Spacer(),
            SubtleButton("Refresh", Refresh).Enabled(() => page.Value != 0 || selected.Value == null))
            .AlignItems(Align.Center).Gap(4),
        Show(() => failure.Value.Length > 0, () =>
            Text(() => failure.Value).Wrap().MaxLines(4).Color(FluentColors.SystemFillColorCritical).Selectable()),
        Show(() => feedback.Value.Length > 0, () =>
            Text(() => feedback.Value).MaxLines(2).Color(FluentColors.SystemFillColorSuccess).Selectable()),
        Dynamic(() => page.Value switch
        {
            0 => FilePage(),
            1 => worktrees.Value ? WorktreePage() : Load(git.Status, state => Dynamic(() => Changes(state))),
            _ => HistoryPage()
        })).Gap(12).AlignItems(Align.Stretch).Grow().MinHeight(0).MinWidth(0);

    private void Refresh()
    {
        revision.Value++;
        failure.Value = feedback.Value = "";
    }

    private Node Load<T>(Func<CancellationToken, Task<T>> load, Func<T, Node> view) =>
        Await(() => revision.Value, (_, token) => load(token),
            () => ProgressBar(), Error, view);

    private static Node Error(Exception ex) =>
        Text(ex.Message).Wrap().Color(FluentColors.SystemFillColorCritical).Selectable();

    private static Node Caption(string text) =>
        Text(text).TextStyle(FluentTextStyles.Caption).Color(FluentColors.TextFillColorSecondary).MaxLines(1);

    private static Node ReadOnly(string label, string text) =>
        TextArea(text.TrimEnd('\n', '\r')).ReadOnly(true).Font(Code).FontSize(13)
            .AccessibleName(label).Grow().MinHeight(0);

    private async Task Run(Func<Task> work, string success, bool refresh = true)
    {
        failure.Value = feedback.Value = "";
        try
        {
            await work();
            if (refresh) Refresh();
            feedback.Value = success;
        }
        catch (Exception ex) when (ex is not OperationCanceledException)
        {
            failure.Value = ex.Message;
        }
    }

    private Node FilePage()
    {
        if (selected.Value is not { } file)
        {
            string path = folder.Value;
            return Column(
                Row(
                    SubtleButton("Up", () => Navigate(Path.GetDirectoryName(path) ?? "")).Enabled(path.Length > 0),
                    Text(path.Length == 0 ? Path.GetFileName(Path.TrimEndingDirectorySeparator(directory)) : path)
                        .TextStyle(FluentTextStyles.BodyStrong).MaxLines(1).Grow().MinWidth(0),
                    Button("New…", () => Create(path))).Gap(6).AlignItems(Align.Center),
                TextField(() => filter.Value, value => filter.Value = value)
                    .Placeholder("Filter this folder").AccessibleName("Filter this folder"),
                Load(token => files.List(path, token), DirectoryView))
                .Gap(10).AlignItems(Align.Stretch).Grow().MinHeight(0);
        }
        return Column(
            Row(
                SubtleButton("Back", CloseDocument),
                Text(file).TextStyle(FluentTextStyles.BodyStrong).Grow().MinWidth(0).MaxLines(1))
                .Gap(6).AlignItems(Align.Center),
            Load(token => document.Peek() is { } existing ? Task.FromResult(existing) : files.Read(file, token), Editor))
            .Gap(8).AlignItems(Align.Stretch).Grow().MinHeight(0);
    }

    private Node DirectoryView(Entry[] entries)
    {
        if (entries.Length == 0) return Caption("This folder is empty.");
        return ListView(() =>
            {
                var query = filter.Value;
                return query.Length == 0 ? entries :
                    entries.Where(item => item.Name.Contains(query, StringComparison.OrdinalIgnoreCase)).ToArray();
            }, item => item.Path, item =>
                Row(
                    Icon(item.Folder ? FluentIcons.Folder20Regular : FluentIcons.Document20Regular)
                        .Width(20).Height(20)
                        .Color(item.Folder ? FluentColors.AccentTextFillColorPrimary : FluentColors.TextFillColorSecondary),
                    Text(item.Name).MaxLines(1).MinWidth(0).Grow(),
                    Caption(item.Folder ? "Folder" : item.Size < 1024 ? $"{item.Size} B" : $"{item.Size / 1024d:N1} KiB"))
                    .AlignItems(Align.Center).Gap(10))
            .TypeAheadText(item => item.Name)
            .OnItemInvoked(item =>
            {
                if (item.Folder) Navigate(item.Path);
                else
                {
                    selected.Value = item.Path;
                    failure.Value = feedback.Value = "";
                }
            }).Grow().MinHeight(0).AccessibleName("Project files");
    }

    private void Navigate(string path)
    {
        folder.Value = path;
        filter.Value = "";
        failure.Value = feedback.Value = "";
    }

    private async Task Create(string path)
    {
        var name = new Signal<string>("");
        var kind = new Signal<int>(0);
        var result = await Dialog.Show(new ContentDialog
        {
            Title = "Create in " + (path == "" ? "project root" : path),
            Content = () => Column(
                Segmented(() => kind.Value, i => kind.Value = i, SegmentedItem("File"), SegmentedItem("Folder")),
                TextField(() => name.Value, value => name.Value = value).Header("Name"))
                .Gap(12).AlignItems(Align.Stretch),
            PrimaryButtonText = "Create",
            IsPrimaryButtonEnabled = () => !string.IsNullOrWhiteSpace(name.Value),
            CloseButtonText = "Cancel"
        });
        if (result != ContentDialogResult.Primary) return;
        await Run(() =>
        {
            files.Create(path, name.Value, kind.Value == 1);
            filter.Value = "";
            if (kind.Value == 0) selected.Value = Path.Combine(path, name.Value);
            return Task.CompletedTask;
        }, "Created " + name.Value);
    }

    private bool Dirty => document.Value is { } source && source.Text != draft.Value;

    private Node Editor(Document source)
    {
        if (document.Peek() is null)
        {
            draft.Value = source.Text;
            document.Value = source;
        }
        return Column(
            TextArea(() => draft.Value, value => draft.Value = value)
                .Font(Code).FontSize(13).AccessibleName(source.Path).Grow().MinHeight(0),
            Row(
                Text(() => Dirty ? "Unsaved changes" : source.Bom ? "UTF-8 with BOM" : "UTF-8")
                    .TextStyle(FluentTextStyles.Caption).Color(FluentColors.TextFillColorSecondary).Grow().MinWidth(0),
                AccentButton("Save", token => Run(async () =>
                {
                    document.Value = await files.Save(document.Value!, draft.Value, token);
                }, "Saved", false)).Enabled(() => Dirty)).Gap(8).AlignItems(Align.Center))
            .Gap(8).AlignItems(Align.Stretch).Grow().MinHeight(0);
    }

    private async Task CloseDocument()
    {
        if (Dirty && await Dialog.Show("Discard changes?", "Your unsaved edits will be lost.",
                primary: "Discard", close: "Keep editing", defaultButton: ContentDialogButton.Close)
            != ContentDialogResult.Primary) return;
        document.Value = null;
        selected.Value = null;
        failure.Value = feedback.Value = "";
    }

    private Node HistoryPage()
    {
        if (commit.Value is { } entry)
            return Column(
                Row(SubtleButton("Back", () => commit.Value = null),
                    Text(entry.Caption).TextStyle(FluentTextStyles.BodyStrong).MaxLines(1).Grow().MinWidth(0))
                    .Gap(6).AlignItems(Align.Center),
                Load(token => git.Show(entry, token), patch => ReadOnly("Commit details", patch)))
                .Gap(8).AlignItems(Align.Stretch).Grow().MinHeight(0);
        return Load(git.History, log =>
            ListView(() => log, item => item.Id, item =>
                Row(Text(item.Id[..7]).Font(Code).Color(FluentColors.AccentTextFillColorPrimary),
                    Text(item.Caption).MaxLines(1).Grow().MinWidth(0)).Gap(8).AlignItems(Align.Center))
                .TypeAheadText(item => item.Caption).OnItemInvoked(item => commit.Value = item)
                .AccessibleName("Recent commits").Grow().MinHeight(0));
    }

    private Node Changes(Snapshot state)
    {
        if (change.Value is { } chosen && state.Changes.FirstOrDefault(item => item.Path == chosen.Path) is { } current)
            return Diff(state, current);
        var staged = state.Changes.Count(c => c.Staged && !c.Conflict);
        return Column(
            Row(Icon(FluentIcons.Branch20Regular).Width(20).Height(20),
                Text(state.Heading).Grow().MinWidth(0).TextStyle(FluentTextStyles.BodyStrong).MaxLines(1),
                Button("Branches", token => Branches(state, token)))
                .Gap(8).AlignItems(Align.Center),
            Wrap(
                Button("Worktrees", () => { worktrees.Value = true; Refresh(); }),
                Button("Pull", token => Run(() => git.Pull(token), "Updated with fast-forward only.")),
                Button("Push", async token =>
                {
                    if (await Dialog.Show("Push commits?", "Git will push using this repository’s default remote.",
                            primary: "Push", close: "Cancel") == ContentDialogResult.Primary)
                        await Run(() => git.Push(token), "Push complete.");
                })).Gap(6, 6),
            Caption($"{state.Changes.Length} {(state.Changes.Length == 1 ? "change" : "changes")}   ·   {staged} staged"),
            state.Changes.Length == 0
                ? Text("Working tree clean").Color(FluentColors.TextFillColorSecondary).Grow()
                : ListView(() => state.Changes, c => c.Path, c =>
                    Row(Text($"{c.Index}{c.WorkTree}").Font(Code)
                            .Color(c.Conflict ? FluentColors.SystemFillColorCritical : FluentColors.AccentTextFillColorPrimary),
                        Text(c.Path).MaxLines(1).Grow().MinWidth(0),
                        Caption(c.Conflict ? "Conflict" : c.Staged ? c.Working ? "Partial" : "Staged" : c.Index == '?' ? "New" : "Changed"))
                        .Gap(8).AlignItems(Align.Center))
                    .TypeAheadText(c => c.Path).OnItemInvoked(c => change.Value = c)
                    .AccessibleName("Changes").Grow().MinHeight(0),
            TextField(() => commitMessage.Value, value => commitMessage.Value = value)
                .Placeholder("Commit message").AccessibleName("Commit message"),
            AccentButton("Commit staged changes", token => Run(async () =>
            {
                await git.Commit(commitMessage.Value, token);
                commitMessage.Value = "";
            }, "Committed staged changes.")).Enabled(() => staged > 0 && !state.Changes.Any(c => c.Conflict)
                && !string.IsNullOrWhiteSpace(commitMessage.Value)))
            .Gap(10).AlignItems(Align.Stretch).Grow().MinHeight(0);
    }

    private Node WorktreePage() => Column(
        Row(SubtleButton("Back", () => { worktrees.Value = false; Refresh(); }),
            Spacer(), AccentButton("New worktree", NewWorktree)).AlignItems(Align.Center).Gap(8),
        Text("Worktrees").TextStyle(FluentTextStyles.Subtitle),
        Load(git.Worktrees, items =>
        {
            var list = Column().Gap(8).AlignItems(Align.Stretch);
            foreach (var item in items)
            {
                var title = item.Branch ?? (item.Head.Length >= 7 ? "Detached at " + item.Head[..7] : "Bare repository");
                if (item.Main) title += " · Main";
                if (item.Current) title += " · Current";
                if (item.Locked) title += " · Locked";
                if (!item.Available) title += " · Unavailable";
                var actions = Row().Gap(6);
                if (item.Available && !item.Current && openProject != null)
                    actions.Add(Button("Open", () => openProject(item.Path)));
                if (item.Removable)
                    actions.Add(Button("Remove…", token => RemoveWorktree(item, token)));
                list.Add(SettingsCard(title, item.Path, FluentIcons.Branch20Regular,
                    actions.Children.IsEmpty ? null : actions));
            }
            return ScrollView(list).Grow().MinHeight(0);
        })).Gap(10).AlignItems(Align.Stretch).Grow().MinHeight(0);

    private async Task NewWorktree(CancellationToken token)
    {
        var branch = new Signal<string>("");
        var location = new Signal<string>("");
        string Destination() => string.IsNullOrWhiteSpace(location.Value)
            ? git.DefaultWorktreePath(branch.Value.Trim()) : location.Value.Trim();
        var result = await Dialog.Show(new ContentDialog
        {
            Title = "New worktree",
            Content = () => Column(
                TextField(() => branch.Value, value => branch.Value = value).Header("New branch from HEAD").TestId("worktree-branch"),
                TextField(() => location.Value, value => location.Value = value)
                    .Header("New folder").Placeholder("Use a sibling folder").TestId("worktree-path"),
                Text(() => Destination()).Wrap().Color(FluentColors.TextFillColorSecondary))
                .AlignItems(Align.Stretch).Gap(10),
            PrimaryButtonText = "Create",
            IsPrimaryButtonEnabled = () => !string.IsNullOrWhiteSpace(branch.Value),
            CloseButtonText = "Cancel"
        });
        if (result == ContentDialogResult.Primary)
            await Run(() => git.AddWorktree(branch.Value.Trim(), Destination(), token), "Worktree created.");
    }

    private async Task RemoveWorktree(Worktree item, CancellationToken token)
    {
        if (await Dialog.Show("Remove worktree?", $"This removes the working directory at {item.Path}. The branch will be kept.",
                primary: "Remove", close: "Cancel", defaultButton: ContentDialogButton.Close) == ContentDialogResult.Primary)
            await Run(() => git.RemoveWorktree(item, token), "Worktree removed.");
    }

    private Node Diff(Snapshot state, Change item)
    {
        var mode = new Signal<int>(item.Working ? 0 : 1);
        return Column(
            Row(SubtleButton("Back", () => change.Value = null),
                    Text(item.Path).MaxLines(1).Grow().MinWidth(0).TextStyle(FluentTextStyles.BodyStrong))
                .Gap(6).AlignItems(Align.Center),
            Segmented(() => mode.Value, value => mode.Value = value, SegmentedItem("Working", isEnabled: () => item.Working),
                SegmentedItem("Staged", isEnabled: () => item.Staged && !item.Conflict)),
            Await(() => mode.Value, (index, token) => git.Diff(item, index == 1, token),
                () => ProgressBar(), Error, diff => ReadOnly("File changes", diff.Length == 0 ? "No text changes" : diff)),
            Dynamic(() => mode.Value == 0
                ? AccentButton(item.Conflict ? "Mark resolved" : "Stage file", token =>
                    Run(async () => { await git.Stage(item, token); change.Value = null; }, "Staged " + item.Path))
                : Button("Unstage file", token =>
                    Run(async () => { await git.Unstage(item, state.Unborn, token); change.Value = null; }, "Unstaged " + item.Path))))
            .Gap(10).AlignItems(Align.Stretch).Grow().MinHeight(0);
    }

    private async Task Branches(Snapshot state, CancellationToken token)
    {
        var selectedBranch = new Signal<string?>(null);
        var newBranch = new Signal<string>("");
        string? Target() => string.IsNullOrWhiteSpace(newBranch.Value) ? selectedBranch.Value : newBranch.Value.Trim();
        var result = await Dialog.Show(new ContentDialog
        {
            Title = "Switch branches",
            Content = () => Column(
                    ComboBox(() => selectedBranch.Value, value => selectedBranch.Value = value, state.Branches, "Choose a branch")
                        .AccessibleName("Local branch").Enabled(() => string.IsNullOrWhiteSpace(newBranch.Value)),
                    TextField(() => newBranch.Value, value => newBranch.Value = value)
                        .Header("Or create a branch from HEAD"))
                .Gap(12).AlignItems(Align.Stretch),
            PrimaryButtonText = "Switch",
            IsPrimaryButtonEnabled = () => Target() != null,
            CloseButtonText = "Cancel"
        });
        if (result == ContentDialogResult.Primary && Target() is { } branch)
            await Run(() => git.Checkout(branch, !string.IsNullOrWhiteSpace(newBranch.Value), token), "Switched to " + branch);
    }
}
