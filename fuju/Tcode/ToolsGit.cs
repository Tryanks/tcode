using System.Text.Json.Nodes;
using Fuju;
using static Fuju.UI;

namespace Tcode;

public sealed partial class Workspace
{
    [State] public partial string CommitSummary { get; set; } = "";
    [State] public partial string FeatureBranch { get; set; } = "";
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
        CommitSummary = FeatureBranch = DiffBase = SelectedPath = "";
        gitDiff = null;
        diffRequest++;
        DiffVersion++;
    }

    private Node GitView() => Column(
        Dynamic(() =>
        {
            _ = ToolRevision;
            var status = gitStatus?["status"];
            if (gitStatus?["error"] is JsonNode error)
                return Text(error.ToString()).Wrap();
            if (status is null)
                return Text(L("diff.loading"));
            if (!ToolBool(status, "is_repo"))
                return Button(L("git.action.init"), () => GitAction("InitializeGit")).Enabled(!ViewOnly);
            var actions = Wrap().Gap(4);
            int ahead = (int?)status["ahead"] ?? 0, behind = (int?)status["behind"] ?? 0;
            var branch = ToolString(status, "branch");
            actions.Add(Text($"{(branch.Length == 0 ? L("git.commit.detached") : branch)}   ↑{ahead}  ↓{behind}"));
            if (!ViewOnly && !ToolBool(gitStatus, "busy"))
            {
                if (ToolAllowed("git_remote") && ToolBool(status, "has_upstream"))
                {
                    actions.Add(Button(L("git.action.push"), () => GitAction("Push")).Enabled(ahead > 0 && behind == 0));
                    actions.Add(Button(L("git.action.pull"), () => GitAction("Pull")).Enabled(behind > 0 && ahead == 0));
                }
                else if (ToolAllowed("git_remote") && ToolBool(status, "has_origin_remote") && branch.Length > 0)
                    actions.Add(Button(L("git.action.publish"), () => GitAction("PublishBranch")));
            }
            var files = Column().Gap(2);
            if (ToolItems(status["changed_files"]).Any())
                foreach (var file in ToolItems(status["changed_files"]))
                {
                    var path = ToolString(file, "path");
                    files.Add(Row(CheckBox(path, () => !excludedChanges.Contains(path), include =>
                            { if (include) excludedChanges.Remove(path); else excludedChanges.Add(path); }),
                        Text($"+{file["insertions"]}  −{file["deletions"]}")).Gap(4));
                }
            else
                files.Add(Text(L("git.commit.no_changes")));
            return Column(actions, files).AlignItems(Align.Stretch).Gap(4);
        }),
        TextField(() => CommitSummary, value => CommitSummary = value).Header(L("git.commit.message_label")),
        TextField(() => FeatureBranch, value => FeatureBranch = value).Placeholder(L("git.commit.create_feature_branch")),
        Wrap(
            Button(L("git.commit.regenerate"), GenerateCommitSummary).Enabled(!ViewOnly),
            Button(L("git.action.commit"), () => GitAction("Commit")).Enabled(CanCommit),
            Button(L("git.action.commit_push"), () => GitAction("CommitPush")).Enabled(() => ToolAllowed("git_remote") && CanCommit())).Gap(4),
        Row(
            CheckBox(L("diff.branch_changes"), () => BranchDiff, value => { BranchDiff = value; DiscardDiff(); }),
            CheckBox(L("diff.toggle_whitespace"), () => IgnoreWhitespace, value => { IgnoreWhitespace = value; DiscardDiff(); })).Gap(4),
        Show(() => BranchDiff, () => TextField(() => DiffBase, value => DiffBase = value).Header(L("diff.base_branches"))),
        Button(L("chat.view_diff"), LoadDiff),
        Dynamic(() =>
        {
            _ = DiffVersion;
            if (gitDiff is null)
                return null;
            var rows = Column().AlignItems(Align.Stretch).Gap(4);
            var branches = ToolItems(gitDiff["branches"]).Select(b => b.ToString()).ToArray();
            if (BranchDiff && branches.Length > 0)
                rows.Add(ComboBox(() => DiffBase.Length > 0 ? DiffBase : ToolString(gitDiff, "base"),
                    value => { DiffBase = value; _ = LoadDiff(); }, () => branches, v => v, v => v).AccessibleName(L("diff.base_branches")));
            if (ToolString(gitDiff, "error") is string error && error.Length > 0)
                rows.Add(Text(error).Wrap());
            if (ToolBool(gitDiff, "truncated"))
                rows.Add(Text(L("diff.truncated")).Wrap());
            foreach (var file in ToolItems(gitDiff["changes"]))
            {
                var path = ToolString(file, "path");
                rows.Add(Button(path, () => SelectedPath = SelectedPath == path ? "" : path));
                rows.Add(Show(() => SelectedPath == path, () =>
                    ToolString(file, "diff") is { Length: > 0 } patch ? RenderDiff(file, patch, true) : Text(L("diff.no_text"))));
            }
            if (!ToolItems(gitDiff["changes"]).Any())
                rows.Add(Text(L("diff.empty")));
            return rows;
        })).AlignItems(Align.Stretch).Gap(8);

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
        var response = await Query("generate_commit_message", new() { ["session_id"] = session, ["included"] = SelectedChanges() });
        if (session == SessionId && typed == CommitSummary && response?["content"] is JsonValue message)
            CommitSummary = message.ToString();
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
            ["feature_branch"] = commit && !string.IsNullOrWhiteSpace(FeatureBranch) ? FeatureBranch.Trim() : null,
        });
        if (response is not null && commit && session == SessionId)
            FeatureBranch = "";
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
        string cwd = ToolString(SessionStatus, "cwd");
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
