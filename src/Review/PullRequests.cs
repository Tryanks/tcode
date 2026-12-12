using Fuju;
using Fuju.Theming;
using static Fuju.UI;
using static Fuju.Markdown.MarkdownUI;
using static Tcode.GitHubReviews;

namespace Tcode;

internal sealed class PullRequests(AppWindow window, string directory)
{
    private readonly GitHubReviews github = new(directory);
    private readonly Signal<int> revision = new(0);
    private readonly Signal<int> selection = new(0);
    private readonly Signal<int> state = new(0);
    private readonly Signal<int> page = new(1);
    private readonly Signal<int> tab = new(0);
    private readonly Signal<int> activity = new(0);
    private readonly Signal<string> notice = new("");
    private readonly Dictionary<(string Repo, int Number), Signal<string>> drafts = [];
    private Proposal? proposal;
    private sealed class Proposal(Repository repo)
    {
        public string Repository { get; } = repo.FullName;
        public Signal<string> Head { get; } = new("");
        public Signal<string> Target { get; } = new(repo.DefaultBranch);
        public Signal<string> Title { get; } = new("");
        public Signal<string> Body { get; } = new("");
        public Signal<bool> Draft { get; } = new(true);
    }

    private static readonly FontFamily Code = new("Cascadia Mono", "Consolas", "Menlo", "DejaVu Sans Mono");

    public Node Build() => Column(
        Row(
            Show(() => selection.Value != 0, () => SubtleButton("Back", () => Navigate(0))),
            Text("Pull requests").TextStyle(FluentTextStyles.Subtitle).Grow().MinWidth(0).MaxLines(1),
            SubtleButton("Refresh", () => { notice.Value = ""; revision.Value++; })
                .Enabled(() => selection.Value >= 0))
            .AlignItems(Align.Center).Gap(6),
        Show(() => notice.Value != "", () => Text(() => notice.Value).Wrap().Color(FluentColors.SystemFillColorSuccess)),
        Await(() => revision.Value, (_, ct) => github.Resolve(ct), () => ProgressBar(), Error, repo =>
            Column(
                Caption(repo.FullName),
                Dynamic(() => selection.Value switch
                {
                    0 => List(repo),
                    -1 => Viewport(Create(repo)),
                    var number => Await(ct => github.Details(repo, number, ct),
                        () => ProgressBar(), Error, pull => Details(repo, pull))
                }))
            .Grow().MinHeight(0).Gap(10).AlignItems(Align.Stretch)))
        .Grow().MinWidth(0).MinHeight(0).Padding(12).Gap(10).AlignItems(Align.Stretch);

    private void Navigate(int number)
    {
        notice.Value = "";
        tab.Value = 0;
        activity.Value = 0;
        selection.Value = number;
    }

    private static Node Error(Exception ex) =>
        Text(ex.Message).Wrap().Color(FluentColors.SystemFillColorCritical).Selectable();

    private static Node Caption(string text) =>
        Text(text).TextStyle(FluentTextStyles.Caption).Color(FluentColors.TextFillColorSecondary).Wrap();

    private static Node Viewport(Node body) => ScrollView(body).Grow().MinHeight(0);

    private static ColumnLayout Card(params Node[] content) => Column(content)
        .AlignItems(Align.Stretch).Padding(12).Gap(6).CornerRadius(8)
        .Background(FluentColors.CardBackgroundFillColorDefault)
        .Border(1, FluentColors.CardStrokeColorDefault);

    private static Node Paged<T>(Signal<int> current, Func<int, CancellationToken, Task<T[]>> load,
        Func<T, Node> render, string empty) =>
        Await(() => current.Value, load, () => ProgressBar(), Error, items =>
        {
            int number = current.Peek();
            var rows = Column().Gap(8).AlignItems(Align.Stretch);
            if (items.Length == 0)
                rows.Add(Caption(number == 1 ? empty : "End of results."));
            foreach (var item in items)
                rows.Add(render(item));
            if (number > 1 || items.Length >= PageSize)
                rows.Add(Row(
                    Button("Previous", () => current.Value--).Enabled(number > 1),
                    Caption($"Page {number}"),
                    Button("Next", () => current.Value++).Enabled(items.Length >= PageSize))
                    .Gap(10).AlignItems(Align.Center));
            return Viewport(rows);
        });

    private static Node Tabs(Signal<int> selected, string[] labels, Action? reset = null) =>
        Segmented(() => Math.Min(labels.Length - 1, selected.Value),
            index => { reset?.Invoke(); selected.Value = index; },
            labels.Select(label => SegmentedItem(label)).ToArray());

    private Node List(Repository repo) => Column(
        Wrap(
            Tabs(state, ["Open", "Closed"], () => page.Value = 1),
            AccentButton("New pull request", () => Navigate(-1)))
            .Gap(8, 8),
        Dynamic(() =>
        {
            bool closed = state.Value == 1;
            return Paged(page, (number, ct) => github.List(repo, closed, number, ct), pull =>
                Card(
                    Text(pull.Title).TextStyle(FluentTextStyles.BodyStrong).Wrap(),
                    Caption($"{pull.Status} · {pull.User?.Login ?? "Deleted user"} · {pull.Head.Label} → {pull.Base.Label}"),
                    Button($"View #{pull.Number}", () => Navigate(pull.Number)).AlignSelf(Align.Start)),
                closed ? "No closed pull requests." : "No open pull requests.");
        })).Grow().MinHeight(0).Gap(12).AlignItems(Align.Stretch);

    private Node Details(Repository repo, Pull pull)
    {
        var tabs = new List<string> { "Summary", "Files", "Activity" };
        if (pull.State == "open") tabs.Add("Review");
        return Column(
            Row(
                Text($"#{pull.Number}  {pull.Title}").TextStyle(FluentTextStyles.BodyStrong).MaxLines(2).Wrap().Grow().MinWidth(0),
                HyperlinkButton("GitHub", () => _ = UriLauncher.Open($"https://github.com/{repo.FullName}/pull/{pull.Number}")))
                .AlignItems(Align.Center).Gap(8),
            Caption($"{pull.Status} · {pull.Head.Label} → {pull.Base.Label}"),
            ScrollView(Tabs(tab, [.. tabs]), ScrollAxes.Horizontal).Height(38),
            Dynamic(() => Math.Min(tab.Value, tabs.Count - 1) switch
            {
                0 => Viewport(Card(
                    Caption($"{pull.User?.Login ?? "Deleted user"} · {pull.ChangedFiles} files · +{pull.Additions}  −{pull.Deletions}"),
                    string.IsNullOrWhiteSpace(pull.Body) ? Caption("No description.") : Markdown(pull.Body))),
                1 => Paged(new(1), (number, ct) => github.Files(repo, pull, number, ct), Diff, "No files changed."),
                2 => Activity(repo, pull),
                _ => Viewport(Review(repo, pull))
            }))
            .Grow().MinHeight(0).Gap(8).AlignItems(Align.Stretch);
    }

    private static Node Diff(FileChange file) => Card(
        Caption($"{file.Status} · +{file.Additions}  −{file.Deletions}"),
        Text(file.Filename).TextStyle(FluentTextStyles.BodyStrong).Wrap().Selectable(),
        file.Patch is { Length: > 0 } patch
            ? Expander("Changes", () => Text(patch.Split('\n').Select((line, i) =>
            {
                var span = Span(i == 0 ? line : "\n" + line);
                return line switch
                {
                    ['+', ..] => span.Color(FluentColors.SystemFillColorSuccess),
                    ['-', ..] => span.Color(FluentColors.SystemFillColorCritical),
                    ['@', '@', ..] => span.Color(FluentColors.AccentTextFillColorPrimary),
                    _ => span
                };
            }).ToArray()).Font(Code).FontSize(13).Wrap().Selectable())
            : Caption("GitHub did not return a text patch for this file."));

    private Node Activity(Repository repo, Pull pull)
    {
        return Column(
            ScrollView(Tabs(activity, ["Comments", "Reviews", "Inline"]), ScrollAxes.Horizontal).Height(38),
            Dynamic(() =>
            {
                int selected = activity.Value;
                return Paged(new(1), (number, ct) => github.Discussion(repo, pull.Number, selected, number, ct),
                    comment =>
                    {
                        var card = Card(Text(comment.User?.Login ?? "Deleted user").TextStyle(FluentTextStyles.BodyStrong),
                            Caption($"{comment.State?.Replace('_', ' ')} {comment.Time?.ToLocalTime():yyyy-MM-dd HH:mm}".Trim()));
                        if (comment.Path != null) card.Add(Caption(comment.Path + (comment.Line is int line ? $":{line}" : "")));
                        if (!string.IsNullOrWhiteSpace(comment.Body)) card.Add(Markdown(comment.Body));
                        return card;
                    }, "No activity here.");
            }))
            .Grow().MinHeight(0).Gap(8).AlignItems(Align.Stretch);
    }

    private Node Review(Repository repo, Pull pull)
    {
        var key = (repo.FullName, pull.Number);
        if (!drafts.TryGetValue(key, out var body))
            drafts[key] = body = new("");
        var verdict = new Signal<int>(0);
        string[] labels = ["Comment", "Approve", "Request changes"];
        return Card(
            Text("Submit a review").TextStyle(FluentTextStyles.BodyStrong),
            Caption($"Reviewing {pull.Head.Sha[..7]} with the host’s GitHub CLI account."),
            TextArea(() => body.Value, text => body.Value = text)
                .AccessibleName("Review message").Placeholder("Leave feedback in Markdown").Height(144),
            ComboBox(() => labels[verdict.Value], label => verdict.Value = Array.IndexOf(labels, label), labels),
            Submit("Review…", () => verdict.Value == (int)Verdict.Approve || !string.IsNullOrWhiteSpace(body.Value),
                () => $"{labels[verdict.Value]} on {repo.FullName} #{pull.Number} at {pull.Head.Sha[..7]}?",
                async token =>
                {
                    await github.Publish(repo, pull, (Verdict)verdict.Value, body.Value, token);
                    drafts.Remove(key);
                    activity.Value = 1;
                    tab.Value = 2;
                    notice.Value = $"Review submitted to #{pull.Number}.";
                }));
    }

    private Node Create(Repository repo)
    {
        if (proposal?.Repository != repo.FullName) proposal = new(repo);
        var form = proposal;
        return Card(
            Text("New pull request").TextStyle(FluentTextStyles.BodyStrong),
            Caption("Use a branch already pushed to GitHub. For a fork, enter owner:branch."),
            Field(form.Head, "Source branch"), Field(form.Target, "Target branch"), Field(form.Title, "Title"),
            TextArea(() => form.Body.Value, text => form.Body.Value = text)
                .AccessibleName("Description").Placeholder("Describe the changes in Markdown").Height(154),
            CheckBox("Create as draft", () => form.Draft.Value, value => form.Draft.Value = value),
            Submit("Create…", () => !string.IsNullOrWhiteSpace(form.Head.Value) &&
                !string.IsNullOrWhiteSpace(form.Target.Value) && !string.IsNullOrWhiteSpace(form.Title.Value),
                () => $"Create {(form.Draft.Value ? "a draft" : "an open")} pull request in {repo.FullName} from {form.Head.Value} to {form.Target.Value} using the host’s GitHub CLI account?",
                async token =>
                {
                    var pull = await github.Create(repo, form.Head.Value.Trim(), form.Target.Value.Trim(), form.Title.Value.Trim(), form.Body.Value, form.Draft.Value, token);
                    proposal = null;
                    Navigate(pull.Number);
                    notice.Value = $"Created #{pull.Number}.";
                }));

        static Node Field(Signal<string> field, string label) =>
            TextField(() => field.Value, text => field.Value = text).Header(label).AccessibleName(label);
    }

    private Node Submit(string label, Func<bool> valid, Func<string> prompt, Func<CancellationToken, Task> publish)
    {
        var error = new Signal<string>("");
        return Column(
            Show(() => error.Value.Length > 0, () => Text(() => error.Value).Wrap().Selectable().Color(FluentColors.SystemFillColorCritical)),
            AccentButton(label, async token =>
            {
                if (await Dialog.Show("Confirm on GitHub", prompt(), primary: "Submit", close: "Cancel",
                        defaultButton: ContentDialogButton.Close) != ContentDialogResult.Primary || !window.IsOpen) return;
                error.Value = "";
                try { await publish(token); }
                catch (Exception ex) when (ex is not OperationCanceledException) { error.Value = ex.Message; }
            }).Enabled(valid).AlignSelf(Align.Start))
            .Gap(8).AlignItems(Align.Stretch);
    }
}
