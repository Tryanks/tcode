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
    [State] private partial string WorkspaceNotice { get; set; } = "";
    private int noticeSequence;
    private int commitDialog;
    [State] public partial string DiffBase { get; set; } = "";
    [State] public partial bool BranchDiff { get; set; }
    [State] public partial bool IgnoreWhitespace { get; set; }
    [State] public partial string SelectedPath { get; set; } = "";
    [State] public partial long DiffVersion { get; set; }

    private JsonNode? gitDiff;
    private long diffRequest;
    private readonly HashSet<string> excludedChanges = new(StringComparer.Ordinal);

    private void ClearGit()
    {
        excludedChanges.Clear();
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
        if (thread.Length == 0 || ViewOnly) return;
        int generation = ++commitDialog;
        excludedChanges.Clear();
        CreateFeatureBranch = false;
        CommitSummary = "";
        _ = GenerateCommitSummary();
        string ConfirmLabel() => CreateFeatureBranch
            ? L("git.commit.confirm_feature").Replace("%{branch}", CommitBranchName())
            : L(action == "CommitPush" ? "git.commit.confirm_push" : "git.commit.confirm");
        bool submit = await SettingsDialog(L("git.commit.title"), done => Column(
            ScrollView(CommitFields()).MaxHeight(Math.Max(160, window.Size.Height * .7f - 96)),
            Row(SubtleButton(L("git.commit.cancel"), () => done(false)),
                Dynamic(() => AccentButton(ConfirmLabel(), () =>
                {
                    if (CanCommit() && SelectedChanges().Count > 0) done(true);
                    else if (!GeneratingCommit && CommitSummary.Trim().Length == 0) _ = GenerateCommitSummary();
                }))).Gap(8).Justify(Justify.End)).Gap(12).AlignItems(Align.Stretch), wide: true);
        if (generation != commitDialog || thread != SessionId) return;
        commitDialog++;
        GeneratingCommit = false;
        if (submit && CanCommit()) await GitAction(action);
    }

    private string CommitBranchName()
    {
        string subject = CommitSummary.Trim().Split('\n', 2)[0].ToLowerInvariant()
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
                    CheckBox(L("git.commit.create_feature_branch"), () => CreateFeatureBranch, value => CreateFeatureBranch = value))
                    .Gap(6).Padding(8).CornerRadius(8).Border(1, Design.Warning));
            if (gitStatus?["error"] is JsonNode error) body.Add(Text(error.ToString()).Color(Design.Negative).Wrap());
            var entries = ToolItems(status["changed_files"]).ToList();
            var files = Column().AlignItems(Align.Stretch).Padding(5, 5, 5, entries.Count == 0 ? 5 : 3);
            foreach (var file in entries)
            {
                string path = ToolString(file, "path");
                var fileRow = Row(CheckBox(null, () => !excludedChanges.Contains(path), include =>
                {
                    if (include) excludedChanges.Remove(path); else excludedChanges.Add(path);
                }).AccessibleName(path), Text(path).Font(Design.Mono).FontSize(13).Grow())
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
                    .AlignItems(Align.Center).Gap(4).Clickable(() => _ = GenerateCommitSummary()).Enabled(() => !GeneratingCommit))
                .AlignItems(Align.Center),
            TextArea(() => CommitSummary, v => CommitSummary = v).Placeholder(L("git.commit.message_placeholder"))
                .Height(78).Padding(10).Background(Design.Canvas).Border(1, Design.Input).CornerRadius(8))
            .AlignItems(Align.Stretch).Gap(4)
    ).AlignItems(Align.Stretch).Gap(10);

    [State] private partial bool NoticeSuccess { get; set; }

    private async Task ShowWorkspaceNotice(string message, bool success = false)
    {
        int sequence = ++noticeSequence;
        NoticeSuccess = success;
        WorkspaceNotice = message;
        try { await Task.Delay(TimeSpan.FromSeconds(5), Unmounted); }
        catch (OperationCanceledException) { return; }
        window.Post(() => { if (sequence == noticeSequence) WorkspaceNotice = ""; });
    }

    private Node WorkspaceNotification()
    {
        var icon = Dynamic(() => Design.Icon(NoticeSuccess ? "circle-check" : "circle-x", 16)
            .Foreground(NoticeSuccess ? Design.Positive : Design.DangerFill));
        var details = Row(icon, Text(() => WorkspaceNotice).Wrap().FontSize(14).LineHeight(20).Grow())
            .AlignItems(Align.Start).Gap(12).Padding(16, 16, 26, 16);
        return Stack(details.AlignSelf(Align.Stretch), Design.IconButton("close", L("hosts.close"),
                () => WorkspaceNotice = "", 12, 22).AlignSelf(Align.End, Align.Start))
            .AlignItems(Align.Stretch).Width(Math.Min(352, Math.Max(160, window.Size.Width - 32)))
            .Background(Design.Popover).CornerRadius(12).Border(1, Design.Border)
            .Elevation(Design.OverlayShadow).Role(Fuju.Accessibility.SemanticRole.Alert);
    }

    private bool CanCommit()
    {
        _ = ToolRevision;
        return !ViewOnly && !ToolBool(gitStatus, "busy") && CommitSummary.Trim().Length > 0
            && ToolBool(gitStatus?["status"], "has_working_tree_changes")
            && !ToolBool(gitStatus?["status"], "detached");
    }

    private JsonArray SelectedChanges() => new(ToolItems(gitStatus?["status"]?["changed_files"])
        .Select(f => ToolString(f, "path")).Where(path => !excludedChanges.Contains(path))
        .Select(static path => (JsonNode?)JsonValue.Create(path)).ToArray());

    private async Task GenerateCommitSummary()
    {
        var session = SessionId;
        var typed = CommitSummary;
        int generation = commitDialog;
        GeneratingCommit = true;
        var current = connection;
        if (current == null || !Online) { GeneratingCommit = false; return; }
        string? result = null, failure = null;
        try
        {
            var response = await current.RequestAsync("query", "generate_commit_message",
                new JsonObject { ["session_id"] = session, ["included"] = SelectedChanges() }, Unmounted);
            result = (string?)response?["content"];
        }
        catch (OperationCanceledException) when (Unmounted.IsCancellationRequested || current.Closed) { return; }
        catch (Exception ex) { failure = ex.Message; }
        window.Post(() =>
        {
            if (generation != commitDialog || session != SessionId || !Current(current)) return;
            GeneratingCommit = false;
            if (failure != null) _ = (paneOwner ?? this).ShowWorkspaceNotice(failure);
            else if (typed == CommitSummary && result != null) CommitSummary = result;
        });
    }

    private async Task GitAction(string action)
    {
        string session = SessionId;
        bool commit = action is "Commit" or "CommitPush";
        var files = commit ? SelectedChanges() : null;
        if (ViewOnly || (commit && files?.Count == 0))
            return;
        var response = await SendCommand("run_git_action", new()
        {
            ["session_id"] = session, ["action"] = action, ["included"] = files,
            ["message"] = commit ? CommitSummary.Trim() : null,
            ["feature_branch"] = commit && CreateFeatureBranch ? CommitBranchName() : null,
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
