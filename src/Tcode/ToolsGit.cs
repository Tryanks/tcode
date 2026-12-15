using System.Text.Json.Nodes;
using Fuju;
using static Fuju.Fluent.FluentUI;
using System.Text.RegularExpressions;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] public partial string CommitSummary { get; set; } = "";
    [State] private partial bool CreateFeatureBranch { get; set; }
    [State] private partial bool GeneratingCommit { get; set; }
    [State] private partial string CommitError { get; set; } = "";
    [State] private partial int CommitSelectionRevision { get; set; }
    private string? generatedSummary;
    [State] private partial string WorkspaceNotice { get; set; } = "";
    private int noticeSequence;
    private int commitDialog;
    [State] public partial string DiffBase { get; set; } = "";
    private bool BranchDiff => scopePick.Source == DiffSource.Branch;
    [State] public partial bool IgnoreWhitespace { get; set; }
    [State] public partial string SelectedPath { get; set; } = "";
    [State] public partial long DiffVersion { get; set; }

    private JsonNode? gitDiff;
    private long diffRequest;
    private readonly HashSet<string> excludedChanges = new(StringComparer.Ordinal);

    private void ClearGit()
    {
        excludedChanges.Clear();
        generatedSummary = null;
        CommitError = "";
        CommitSummary = DiffBase = SelectedPath = "";
        CreateFeatureBranch = GeneratingCommit = false;
        commitDialog++;
        gitDiff = null;
        diffRequest++;
        DiffVersion++;
        ResetDiffSurface();
    }

    internal async Task OpenGitCommitDialog(string action = "Commit")
    {
        string thread = SessionId;
        if (thread.Length == 0 || ViewOnly || !Online || action == "CommitPush" && !ToolAllowed("git_remote")) return;
        int generation = ++commitDialog;
        excludedChanges.Clear();
        CreateFeatureBranch = GeneratingCommit = false;
        CommitError = CommitSummary = "";
        generatedSummary = null;
        _ = GenerateCommitSummary();
        string ConfirmLabel() => CreateFeatureBranch
            ? L("git.commit.confirm_feature").Replace("%{branch}", CommitBranchName(CommitSummary))
            : L(action == "CommitPush" ? "git.commit.confirm_push" : "git.commit.confirm");
        bool submit = await SettingsDialog(L("git.commit.title"), done => Column(
            ScrollView(CommitFields()).MaxHeight(Math.Max(160, window.Size.Height * .7f - 96)),
            Row(SubtleButton(L("git.commit.cancel"), () => done(false)),
                Dynamic(() => AccentButton(ConfirmLabel(), () =>
                {
                    if (generation != commitDialog || thread != SessionId) return;
                    if (CanCommit()) done(true);
                    else if (CommitSummary.Trim().Length == 0) _ = GenerateCommitSummary();
                }).Enabled(() => generation == commitDialog && thread == SessionId && CanPrepareCommit() &&
                    (!GeneratingCommit || CommitSummary.Trim().Length > 0)).TestId("git-confirm-commit"))).Gap(8).Justify(Justify.End)).Gap(12).AlignItems(Align.Stretch), wide: true);
        if (generation != commitDialog || thread != SessionId) return;
        commitDialog++;
        GeneratingCommit = false;
        if (submit && CanCommit()) await GitAction(action);
    }

    internal static string CommitBranchName(string message)
    {
        string subject = message.Trim().Split('\n', 2)[0].ToLowerInvariant()
            .Replace("'", "").Replace("\"", "").Replace("`", "");
        string value = BranchInvalidChars().Replace(subject, "-");
        value = DuplicateSlashes().Replace(DuplicateHyphens().Replace(value, "-"), "/").Trim('/', '_', '-');
        if (value.Length > 48) value = value[..48].TrimEnd('/', '_', '-');
        return "tcode/" + (value.Length == 0 ? "update" : value);
    }

    [GeneratedRegex("[^a-z0-9/_-]+")] private static partial Regex BranchInvalidChars();
    [GeneratedRegex("-{2,}")] private static partial Regex DuplicateHyphens();
    [GeneratedRegex("/{2,}")] private static partial Regex DuplicateSlashes();

    private Node CommitFields() => Column(
        Dynamic(() =>
        {
            _ = ToolRevision;
            var status = gitStatus?["status"];
            if (status == null) return Text(L("diff.loading"));
            var branch = ToolString(status, "branch");
            var body = Column(Row(Design.Icon("git-branch", 14), Text(L("git.commit.branch")).FontSize(12).Color(Design.Muted),
                Text(branch.Length == 0 ? L("git.commit.detached") : branch).Font(Design.Mono).FontSize(12))
                .AlignItems(Align.Center).Gap(6)).AlignItems(Align.Stretch).Gap(10);
            if (ToolBool(status, "is_default_branch"))
                body.Add(Column(Row(Design.Icon("triangle-alert", 14), Text(L("git.commit.default_warning_title")).FontWeight(500)).Gap(6),
                    Text(L("git.commit.default_warning_body")).FontSize(13).Wrap(),
                    CheckBox(L("git.commit.create_feature_branch"), () => CreateFeatureBranch, value => CreateFeatureBranch = value)
                        .TestId("git-create-feature-branch"))
                    .Gap(6).Padding(8).CornerRadius(8).Border(1, Design.Warning));
            if (gitStatus?["error"] is JsonNode error) body.Add(Text(error.ToString()).Color(Design.Negative).Wrap());
            var entries = ToolItems(status["changed_files"]).ToList();
            var files = Column().AlignItems(Align.Stretch).Padding(5, 5, 5, entries.Count == 0 ? 5 : 3);
            foreach (var file in entries)
            {
                string path = ToolString(file, "path");
                var fileRow = Row(CheckBox(null, () => IncludedForCommit(path), include =>
                {
                    if (include) excludedChanges.Remove(path); else excludedChanges.Add(path);
                    if (CommitSummary == generatedSummary) CommitSummary = "";
                    generatedSummary = null;
                    CommitError = "";
                    CommitSelectionRevision++;
                }).AccessibleName(path).TestId("git-include-" + path), Text(path).Font(Design.Mono).FontSize(13).Grow())
                    .AlignItems(Align.Center).Gap(8).Padding(4);
                if ((int?)file["insertions"] > 0)
                    fileRow.Add(Text("+" + file["insertions"]).FontSize(12).Color(Design.SuccessFill));
                if ((int?)file["deletions"] > 0)
                    fileRow.Add(Text("-" + file["deletions"]).FontSize(12).Color(Design.DangerFill));
                files.Add(fileRow);
            }
            if (entries.Count == 0) files.Add(Text(L("git.commit.no_changes")).Color(Design.Muted));
            body.Add(Column(Text(L("git.commit.files_count").Replace("%{count}", entries.Count.ToString())).FontSize(12).Color(Design.Muted),
                ScrollView(files).MaxHeight(180).Border(1, Design.Border).CornerRadius(8)).AlignItems(Align.Stretch).Gap(4));
            return body;
        }),
        Column(Row(Text(L("git.commit.message_label")).FontSize(12).Color(Design.Muted).Grow(),
                Row(Design.Icon("undo-2", 13), Text(() => L(GeneratingCommit ? "git.commit.generating" : "git.commit.regenerate")).FontSize(14))
                    .AlignItems(Align.Center).Gap(4).Focusable().Role(Fuju.Accessibility.SemanticRole.Button)
                    .AccessibleName(L("git.commit.regenerate")).Clickable(() => _ = GenerateCommitSummary())
                    .Enabled(() => !GeneratingCommit && CanPrepareCommit()).TestId("git-regenerate"))
                .AlignItems(Align.Center),
            Show(() => CommitError.Length > 0, () => Text(() => CommitError).Wrap().Selectable()
                .Color(Design.Negative).TestId("git-generation-error")),
            TextArea(() => CommitSummary, value =>
            {
                CommitSummary = value;
                generatedSummary = null;
                CommitError = "";
            }).Placeholder(L("git.commit.message_placeholder")).AccessibleName(L("git.commit.message_label"))
                .Height(78).Padding(10).Background(Design.Canvas).Border(1, Design.Input).CornerRadius(8).TestId("git-commit-message"))
            .AlignItems(Align.Stretch).Gap(4)
    ).AlignItems(Align.Stretch).Gap(10);

    [State] private partial bool? NoticeSuccess { get; set; }

    [State] private partial Action? NoticeAction { get; set; }

    private async Task ShowWorkspaceNotice(string message, bool? success = false, Action? open = null)
    {
        int sequence = ++noticeSequence;
        NoticeSuccess = success;
        NoticeAction = open;
        WorkspaceNotice = message;
        try { await Task.Delay(TimeSpan.FromSeconds(5), Unmounted).ConfigureAwait(false); }
        catch (OperationCanceledException) { return; }
        window.Post(() =>
        {
            if (sequence != noticeSequence || Unmounted.IsCancellationRequested) return;
            WorkspaceNotice = "";
            NoticeAction = null;
        });
    }

    private Node WorkspaceNotification()
    {
        var icon = Dynamic(() => NoticeSuccess switch
        {
            true => Design.Icon("circle-check", 16).Foreground(Design.Positive),
            false => Design.Icon("circle-x", 16).Foreground(Design.DangerFill),
            null => Design.Icon("info", 16).Foreground(Design.Blue)
        });
        var details = Row(icon, Text(() => WorkspaceNotice).Wrap().FontSize(14).LineHeight(20).Grow(),
                Show(() => NoticeAction != null, () => AlertButton(L("machines.move.open"), () =>
                {
                    WorkspaceNotice = "";
                    NoticeAction?.Invoke();
                }, outline: true)))
            .AlignItems(Align.Start).Gap(12).Padding(16, 16, 26, 16);
        return Stack(details.AlignSelf(Align.Stretch, Align.Start), Design.IconButton("close", L("controls.close"),
                () => WorkspaceNotice = "", 12, 22).AlignSelf(Align.End, Align.Start))
            .AlignItems(Align.Stretch).Width(Math.Min(352, Math.Max(160, window.Size.Width - 32)))
            .Background(Design.Popover).CornerRadius(12).Border(1, Design.Border)
            .Elevation(Design.OverlayShadow).Role(Fuju.Accessibility.SemanticRole.Alert);
    }

    private bool IncludedForCommit(string path)
    {
        _ = CommitSelectionRevision;
        return !excludedChanges.Contains(path);
    }

    private bool CanPrepareCommit()
    {
        _ = ToolRevision;
        return !ViewOnly && Online && !ToolBool(gitStatus, "busy") &&
            ToolBool(gitStatus?["status"], "has_working_tree_changes") && !ToolBool(gitStatus?["status"], "detached") &&
            ToolItems(gitStatus?["status"]?["changed_files"]).Any(file => IncludedForCommit(ToolString(file, "path")));
    }

    private bool CanCommit() => CanPrepareCommit() && CommitSummary.Trim().Length > 0;

    private JsonArray SelectedChanges() => new(ToolItems(gitStatus?["status"]?["changed_files"])
        .Select(file => ToolString(file, "path")).Where(IncludedForCommit)
        .Select(static path => (JsonNode?)JsonValue.Create(path)).ToArray());

    private async Task GenerateCommitSummary()
    {
        if (GeneratingCommit || !CanPrepareCommit() || connection is not { } current) return;
        string session = SessionId, typed = CommitSummary;
        var files = SelectedChanges();
        int generation = commitDialog, selection = CommitSelectionRevision;
        CommitError = "";
        GeneratingCommit = true;
        string? result = null, failure = null;
        try
        {
            var response = await current.RequestAsync("query", "generate_commit_message",
                new JsonObject { ["session_id"] = session, ["included"] = files }, Unmounted).ConfigureAwait(false);
            result = Field(response, "content").Trim();
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested || current.Closed) { }
        catch (Exception ex) { failure = ex.Message; }
        window.Post(() =>
        {
            if (!IsMounted || generation != commitDialog || session != SessionId) return;
            GeneratingCommit = false;
            if (!Current(current) || selection != CommitSelectionRevision || typed != CommitSummary ||
                !JsonNode.DeepEquals(files, SelectedChanges())) return;
            if (failure != null) CommitError = failure;
            else if (string.IsNullOrEmpty(result)) CommitError = L("git.commit.empty_message");
            else CommitSummary = generatedSummary = result;
        });
    }

    private async Task GitAction(string action)
    {
        string session = SessionId;
        bool commit = action is "Commit" or "CommitPush";
        var files = commit ? SelectedChanges() : null;
        if (ViewOnly || (commit && files?.Count == 0) ||
            action is "CommitPush" or "PublishBranch" or "Push" or "Pull" && !ToolAllowed("git_remote"))
            return;
        var response = await SendCommand("run_git_action", new()
        {
            ["session_id"] = session, ["action"] = action, ["included"] = files,
            ["message"] = commit ? CommitSummary.Trim() : null,
            ["feature_branch"] = commit && CreateFeatureBranch && ToolBool(gitStatus?["status"], "is_default_branch")
                ? CommitBranchName(CommitSummary) : null,
        });
        if (response is not null && commit && session == SessionId)
            CreateFeatureBranch = false;
    }

    private void DiscardDiff()
    {
        diffRequest++;
        SelectedPath = "";
        gitDiff = null;
        DiffVersion++;
    }

    private async Task LoadDiff()
    {
        var request = ++diffRequest;
        string cwd = (string?)SessionStatus?["cwd"] ?? (string?)SessionMeta?["cwd"] ?? "";
        if (cwd.Length == 0)
            return;
        var result = await Query("load_git_diff", new()
        {
            ["cwd"] = cwd, ["scope"] = BranchDiff ? "branch" : "working_tree",
            ["base"] = BranchDiff && DiffBase.Length > 0 ? DiffBase : null,
            ["ignore_whitespace"] = IgnoreWhitespace,
        });
        if (request != diffRequest)
            return;
        gitDiff = result?["content"];
        SelectedPath = ToolItems(gitDiff?["changes"]).Select(file => ToolString(file, "path")).FirstOrDefault() ?? "";
        DiffVersion++;
    }
}
