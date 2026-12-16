using System.Text.Json.Nodes;

namespace Tcode;

internal sealed record GitChoice(string Action, string? Hint = null)
{
    public bool Enabled => Hint == null;
    public string Label => "git.action." + (Action switch
    {
        "InitializeGit" => "init", "PublishBranch" => "publish", "CommitPush" => "commit_push",
        _ => Action.ToLowerInvariant()
    });
}

internal sealed record GitControls(GitChoice Primary, IReadOnlyList<GitChoice> Menu)
{
    internal static GitControls For(JsonNode status, bool busy, bool remote)
    {
        bool Flag(string key) => status[key] is JsonValue value && value.TryGetValue<bool>(out bool flag) && flag;
        bool repo = Flag("is_repo"), commits = Flag("has_commits"), detached = Flag("detached");
        bool dirty = Flag("has_working_tree_changes"), upstream = Flag("has_upstream"), origin = Flag("has_origin_remote");
        bool branch = status["branch"] != null, ahead = (int?)status["ahead"] > 0, behind = (int?)status["behind"] > 0;
        var commit = new GitChoice("Commit", detached ? "detached" : !dirty || busy ? "no_changes" : null);
        GitChoice Quick()
        {
            if (busy) return new("Commit", "in_progress");
            if (!repo) return new("InitializeGit");
            if (detached) return commit;
            if (!commits) return dirty ? commit : new("Commit", "no_commits");
            if (dirty) return remote && upstream ? new("CommitPush") : commit;
            if (!upstream && (!origin || !branch)) return new("Commit", "no_remote");
            if (!upstream) return remote ? new("PublishBranch") : commit;
            if (behind) return remote ? new("Pull", ahead ? "diverged" : null) : commit;
            if (ahead) return remote ? new("Push") : commit;
            return new("Commit", "up_to_date");
        }

        if (!repo) return new(Quick(), [new("InitializeGit", busy ? "in_progress" : null)]);
        var options = new List<GitChoice> { commit };
        if (remote)
        {
            options.Add(new("Push", detached ? "detached" : !upstream ? "no_upstream" :
                behind && ahead ? "diverged" : behind ? "behind" : !ahead || busy ? "no_ahead" : null));
            if (upstream)
                options.Add(new("Pull", behind && ahead ? "diverged" : !behind || busy ? "up_to_date" : null));
            else if (origin) options.Add(new("PublishBranch", branch && !busy ? null : "detached"));
        }
        return new(Quick(), busy ? options.Select(item => item with { Hint = "in_progress" }).ToArray() : options);
    }
}
