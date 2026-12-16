using System.Text.Json.Nodes;

namespace Tcode;

internal sealed class ProjectMovePreview(JsonNode info, string machine, Func<string, string> translate)
{
    private string Label(string key) => translate("machines.move." + key).Replace("%{machine}", machine);
    private string Count(string key, int count) => Label(count == 1 ? key + "_one" : key)
        .Replace("%{count}", count.ToString());

    internal string Destination => (string?)info["default_root"] ?? "";
    internal bool Relayed => (bool?)info["relayed"] == true;
    internal string[] Ignored { get; } = (info["ignored_files"] as JsonArray ?? []).OfType<JsonNode>()
        .Select(file => file.ToString()).ToArray();
    internal string Include => Count("ignored_include", Ignored.Length);
    internal string Note => Label((bool?)info["git"] == true ? "note" : "note_folder");
    internal string Size => Workspace.DiskSize(info["bytes"]);
    internal string Threads => Count("threads_count", (int?)info["threads"] ?? 0) +
        ((int?)info["archived_threads"] is > 0 and int archived
            ? Label("threads_archived").Replace("%{count}", archived.ToString()) : "");
    internal string Code
    {
        get
        {
            if ((bool?)info["git"] != true)
                return Issues.Any(issue => Type(issue) == "inside_repository") ? Label("code_inside_repository")
                    : Label("code_folder").Replace("%{size}", Size);
            var branches = (int?)info["branches"] ?? 0;
            var dirty = (int?)info["dirty_checkouts"] ?? 0;
            return Count("code_git", branches).Replace("%{branches}", branches.ToString()).Replace("%{size}", Size)
                + (dirty > 0 ? Count("code_dirty", dirty) : "");
        }
    }

    private IEnumerable<JsonNode> Issues => (info["blockers"] as JsonArray ?? []).OfType<JsonNode>();
    private static string Type(JsonNode issue) => (string?)issue["type"] ?? "";
    internal bool Blocked => Issues.Any();
    internal IEnumerable<string> Blockers => Issues.Select(Blocker);

    private string Blocker(JsonNode issue)
    {
        var detail = issue["content"];
        return Type(issue) switch
        {
            "quick_chat" => Label("blocker.quick_chat"),
            "inside_repository" => Label("blocker.inside_repository"),
            "threads_running" => Count("blocker.running", (int?)detail ?? 0),
            "pending_approvals" => Count("blocker.approvals", (int?)detail ?? 0),
            "queued_messages" => Count("blocker.queued", (int?)detail ?? 0),
            "terminals_open" => Count("blocker.terminals", (int?)detail ?? 0),
            "merge_in_progress" => Label("blocker.merge").Replace("%{path}", (string?)detail?["path"]),
            "missing_checkout" => Label("blocker.checkout_missing")
                .Replace("%{thread}", (string?)detail?["thread"]).Replace("%{path}", (string?)detail?["path"]),
            "target_refuses" => Label("blocker.refuses"),
            "target_unreachable" => Label("blocker.unreachable"),
            "target_version" => Label("blocker.version"),
            _ => Label("refused.other").Replace("%{reason}", Type(issue))
        };
    }

    internal string Rejection(string? code, string reason) => Label("refused." + (code switch
    {
        "invalid_move_root" => "invalid_root", "thread_exists" => "thread_exists", "move_blocked" => "blocked",
        "move_in_progress" => "in_progress", "machine_refuses" => "refuses", "machine_unreachable" => "unreachable",
        "protocol_mismatch" => "version", "not_member" => "not_member", "no_group" => "no_group", _ => "other"
    })).Replace("%{reason}", reason);
}
