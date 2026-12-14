using System.Text;
using System.Text.Json.Nodes;
using static Tcode.Host.ToolValues;

namespace Tcode.Host;

internal sealed partial class ControlTools
{
    private async Task<JsonObject> GetGit(Origin origin, JsonObject args, CancellationToken cancel)
    {
        string? thread = Text(args["thread_id"]), project = Text(args["project_id"]);
        if ((thread is null) == (project is null)) throw Invalid("Pass exactly one of thread_id and project_id.");
        string Cwd()
        {
            var peer = Peer(origin);
            if (thread != null) return Target(origin, thread).Cwd;
            if (!peer.AllowsProject(project) || !host.Projects.TryGetValue(project!, out var item))
                throw Refused("Unknown project.");
            return item.Required("root");
        }
        var cwd = Cwd();
        var what = args.Required("what");
        var answer = new JsonObject { ["cwd"] = cwd };
        Optional(answer, "thread_id", thread);
        Optional(answer, "project_id", project);
        var hosts = new ForgeHosts(host.Settings);
        var access = new WorkspaceAccess(host, Peer(origin));
        await Task.Run(async () =>
        {
            var git = new GitProcess(access.Workspace(cwd), cancel);
            try
            {
                switch (what)
                {
                    case "branches":
                        answer["branches"] = TextList(await git.BranchesAsync());
                        Optional(answer, "current_branch", await git.CurrentBranchAsync());
                        break;
                    case "status":
                        var status = await GitStatus.ReadAsync(git, hosts);
                        if (status.Root is null) answer["error"] = "not a git repository";
                        else answer["status"] = status.ToJson();
                        break;
                    case "diff":
                        var response = await GitDiff.LoadAsync(git.Directory, "working_tree", null, false, cancel);
                        ReadDiff(response["content"]!.AsObject(), answer);
                        break;
                    default:
                        throw Invalid("Specify status, branches or diff.");
                }
            }
            catch (Exception error) when (error is IOException or UnauthorizedAccessException or ProtocolException)
            {
                answer["error"] = error.Message;
            }
        }, cancel);
        if (Cwd() != cwd) throw Refused("The working directory changed.");
        int redacted = ControlText.Scrub(answer);
        if (redacted != 0) answer["redacted"] = redacted;
        return answer;
    }

    private static void ReadDiff(JsonObject response, JsonObject answer)
    {
        var omitted = new JsonArray();
        Optional(answer, "error", response["error"]);
        if (Flag(response["truncated"])) omitted.Add("git's diff was cut at the host's diff limit");
        var patches = new StringBuilder();
        var files = new JsonArray();
        int remaining = Budget, skipped = 0;
        foreach (var change in Objects(response["changes"]))
        {
            files.Add(new JsonObject { ["path"] = Text(change["path"]), ["kind"] = Text(change["kind"]) });
            if (Text(change["diff"]) is not string patch) continue;
            var size = Encoding.UTF8.GetByteCount(patch) + (patch.EndsWith('\n') ? 0 : 1);
            if (size > remaining) { skipped++; continue; }
            remaining -= size;
            patches.Append(patch);
            if (!patch.EndsWith('\n')) patches.Append('\n');
        }
        if (skipped > 0) omitted.Add($"the diffs of {skipped} files did not fit the response budget");
        answer["files"] = files;
        answer["diff"] = patches.ToString();
        if (omitted.Count > 0) answer["omitted"] = omitted;
    }

    private static JsonObject Linked(SessionState target, string name)
    {
        name = name.Trim();
        bool Match(string? text) => string.Equals(text, name, StringComparison.OrdinalIgnoreCase);
        return ThreadPullRequests.Visible(target).FirstOrDefault(link =>
            Match(Text(link["url"])) || Match(ThreadPullRequests.Key(link["key"])) ||
            Match($"{link["key"]?["repository"]}#{link["key"]?["number"]}"))
            ?? throw Invalid("No matching pull request is linked to this thread.");
    }

    private JsonObject GetPull(Origin origin, JsonObject args)
    {
        var target = Target(origin, args.Required("thread_id"));
        var link = Linked(target, args.Required("key"));
        var result = new JsonObject
        {
            ["key"] = ThreadPullRequests.Key(link["key"]), ["pull_request"] = link.DeepClone(),
            ["omitted"] = new JsonArray("The latest stored snapshot only, as of snapshot.synced_at. Nothing was fetched.")
        };
        ControlText.Scrub(result);
        return result;
    }

    private async Task<JsonObject> SourceAction(Origin origin, JsonObject args, bool pull, CancellationToken cancel)
    {
        string id = args.Required("thread_id");
        var result = new JsonObject { ["thread_id"] = id };
        bool submitted = false;
        try
        {
            var target = Writable(origin, id);
            var (op, values) = Variant(args["op"]);
            string command, action;
            string? detail = null;
            var input = new JsonObject { ["session_id"] = id };
            if (pull)
            {
                string name = Text(args["reference"]) ?? args.Required("key");
                action = "pr_" + op;
                if (op == "link")
                {
                    input["reference"] = detail = name;
                    input["source"] = "agent";
                    command = "link_pull_request";
                }
                else
                {
                    var key = Linked(target, name)["key"]!.AsObject();
                    input["key"] = key.DeepClone();
                    detail = $"{key["repository"]}#{key["number"]}";
                    switch (op)
                    {
                        case "watch" or "unwatch":
                            input["watching"] = op == "watch";
                            command = "watch_pull_request";
                            break;
                        case "unlink" or "refresh":
                            command = op + "_pull_request";
                            break;
                        case "comment" or "reply" or "resolve":
                            var body = new JsonObject();
                            if (op != "resolve") body["body"] = values.Required("body");
                            if (op != "comment") body["thread_id"] = values.Required("review_thread_id");
                            if (op == "resolve") body["resolved"] = true;
                            input["action"] = Wire.Tag(op switch
                            {
                                "reply" => "reply_to_thread", "resolve" => "resolve_thread", _ => "comment"
                            }, body);
                            command = "run_pull_request_action";
                            break;
                        default:
                            throw Invalid("Unknown pull request operation.");
                    }
                }
            }
            else
            {
                action = op == "checkout_branch" ? "git_checkout" : "git_" + op;
                if (op is "checkout_branch" or "merge_worktree")
                {
                    command = op;
                    if (op == "checkout_branch") input["branch"] = detail = values.Required("branch");
                }
                else
                {
                    command = "run_git_action";
                    input["action"] = op switch
                    {
                        "commit" => "Commit", "commit_push" => "CommitPush", "push" => "Push",
                        "pull" => "Pull", "publish_branch" => "PublishBranch", _ => throw Invalid("Unknown Git operation.")
                    };
                    if (op is "commit" or "commit_push")
                    {
                        input["message"] = values.Required("message");
                        Optional(input, "included", values["included"]);
                    }
                }
            }
            submitted = true;
            if (pull)
            {
                var response = await InvokeCommand(origin, command, input, cancel);
                if (Text(response["content"]?["type"]) == "rejected")
                    throw Refused($"rejected: {response["content"]?["content"]}");
                if (Text(response["type"]) != "unit") result["output"] = response;
            }
            else
            {
                var git = host.Git ?? throw Refused("Source control is unavailable.");
                Optional(result, "output", await git.RunControlGitAsync(new(Peer(origin), command, input, cancel)));
            }
            Audit(origin, target, action, detail);
            result["outcome"] = "applied";
            if (op == "refresh") result["reason"] = "refresh requested";
        }
        catch (Exception error) when (error is ProtocolException or IOException or UnauthorizedAccessException)
        {
            result["outcome"] = submitted ? "failed" : "skipped";
            result["reason"] = error.Message;
        }
        ControlText.Scrub(result);
        return result;
    }
}
