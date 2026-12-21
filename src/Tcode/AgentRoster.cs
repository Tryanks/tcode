using System.Text.Json.Nodes;

namespace Tcode;

public sealed partial class Workspace
{
    private sealed record AgentMember(string Key, string Title, string Delivery, string Execution,
        JsonNode? Thread, JsonNode? Activity, JsonNode? Native = null, JsonNode? Remote = null)
    {
        internal bool Settled => Delivery == "settled";
        internal bool Awaiting => Delivery == "awaiting_settle";
        internal bool Running => Delivery == "running" || Native != null && Execution is "working" or "background";
        internal bool Archived => Thread?["archived_at"] != null;
        internal bool Approval => !Archived && Flag(Activity, "waiting_for_approval");
        internal bool Question => !Approval && !Archived && Flag(Activity, "waiting_for_input");
        internal string Model => Field(Native ?? Thread, "model");
        internal string ThreadId => Remote == null ? Field(Thread, "id") : Field(Remote, "thread_id");
        internal string Machine => Field(Remote, "machine");
        internal string Report => Remote == null ? Field(Activity?["agent"], "report") : Field(Remote, "state");
        internal string StateLabel => Approval ? "mobile.approval" : Question ? "mobile.answer" :
            Awaiting && Execution is not ("working" or "background") ? "agents.delivery_awaiting" :
            Field(Remote, "state") == "machine_left" ? "machines.dispatch.machine_left" :
            Execution.Length > 0 ? "agents.state_" + Execution : "agents.delivery_not_delivered";
        internal int Order => Settled ? 5 : Native != null ? Running ? 3 : 4 : Awaiting ? 0 : Running ? 1 : 2;
        internal bool Allows(string action)
        {
            if (Archived || Native != null || Field(Remote, "pending") is { Length: > 0 } pending &&
                (pending == "cancel" || pending == action)) return false;
            return action switch
            {
                "settle" => Awaiting && !Flag(Activity, "settle_blocked"),
                "interrupt" => Running,
                "cancel" => Running || Awaiting,
                _ => false
            };
        }
    }

    private (string Session, long Revision, int Index, long Browser) agentVersion;
    private IReadOnlyList<AgentMember> agents = [];

    private IReadOnlyList<AgentMember> AgentRoster()
    {
        if (SessionId.Length == 0) return [];
        var owner = paneOwner ?? this;
        var version = (SessionId, Revision, owner.IndexRevision, ThreadBrowserRevision);
        if (agentVersion == version) return agents;
        var rows = new List<AgentMember>();
        IEnumerable<JsonNode> family = familyId == SessionId ? threadBrowserRows : [];
        var children = Common.Sessions.Values.Concat(family.Where(row => owner.browsedThreads.ContainsKey(Field(row, "id"))))
            .Where(row => Field(row, "parent_session_id") == SessionId)
            .DistinctBy(row => Field(row, "id")).OrderByDescending(row => (long?)row["created_at"] ?? 0).ToArray();
        var mirrors = new Dictionary<string, JsonNode>(StringComparer.Ordinal);
        foreach (var child in children)
        {
            if (Field(child, "native_subagent") is { Length: > 0 } item)
            {
                mirrors.TryAdd(item, child);
                continue;
            }
            string id = Field(child, "id");
            var activity = BrowserActivity(child);
            string execution = Field(activity?["agent"], "execution");
            string delivery = Field(activity?["agent"], "delivery");
            if (delivery.Length == 0) delivery = IsRowSettled(child) ? "settled" :
                child["cancelled_at"] != null || child["archived_at"] != null ? "not_delivered" :
                Field(child["expectation"], "state") is "reported" or "unreported" or "failed" ? "awaiting_settle" : "running";
            rows.Add(new(id, Field(child, "title"), delivery, execution, child, activity));
        }
        foreach (var remote in Elements(SessionMeta?["remote_children"]).Reverse().Where(child => Flag(child, "subagent")))
        {
            string state = Field(remote, "state");
            string delivery = state switch
            {
                "running" => "running",
                "reported" or "failed" => Field(remote, "pending") == "settle" ? "settled" : "awaiting_settle",
                "settled" => "settled",
                _ => "not_delivered"
            };
            string execution = state switch
            {
                "running" => "working", "failed" => "failed", "cancelled" => "cancelled", _ => "finished"
            };
            string key = Field(remote, "thread_id") + "@" + Field(remote, "machine");
            rows.Add(new(key, Field(remote, "title"), delivery, execution, null, null, Remote: remote));
        }

        var seen = new HashSet<string>(StringComparer.Ordinal);
        void Native(string item, JsonNode data, bool background)
        {
            if (item.Length == 0 || !seen.Add(item)) return;
            var mirror = mirrors.GetValueOrDefault(item);
            string delivery = mirror != null && IsRowSettled(mirror) ? "settled" : "";
            string execution = Field(data, "status") switch
            {
                "in_progress" => background ? "background" : "working",
                "failed" or "declined" => "failed", "interrupted" => "interrupted", _ => "finished"
            };
            string title = AgentText(Field(data, "description"));
            if (title.Length == 0) title = Field(data, "agent_type");
            if (title.Length == 0) title = Field(mirror, "title");
            rows.Add(new(item, title, delivery, execution, mirror, mirror == null ? null : BrowserActivity(mirror), data));
        }
        var native = SessionStatus?["native_subagents"];
        foreach (var item in Elements(native).Reverse()) Native(Field(item, "item_id"), item, Flag(item, "background"));
        if (native == null || mirrors.Keys.Any(item => !seen.Contains(item)))
            foreach (var entry in Transcript().Reverse())
                if (entry.Kind == "subagent") Native(entry.ItemId, entry.Data, entry.Background);
        foreach (var pair in mirrors) Native(pair.Key, pair.Value, false);

        agents = rows.OrderBy(row => row.Order).ToArray();
        agentVersion = version;
        return agents;
    }

    private static string AgentText(string text) => string.Join(' ', text.Split((char[]?)null, StringSplitOptions.RemoveEmptyEntries));

    private string AgentTitle(AgentMember member) => member.Title.Length == 0 ? L("agents.untitled") : member.Title;

    private string AgentDetail(AgentMember member)
    {
        var activity = member.Activity?["latest_activity"];
        var content = activity?["content"];
        string Value(string name) => Field(content, name);
        string Detail(string key) => L("agents.activity_" + key);
        if (member.Running && activity != null)
            return Field(activity, "type") switch
            {
                "thinking" => Detail("thinking"),
                "writing" => Detail("writing"),
                "command" => Detail("command").Replace("%{command}", Value("text")),
                "edit" => Detail("edit").Replace("%{path}", Value("path")).TrimEnd(),
                "read" => Detail("read").Replace("%{path}", Value("path")),
                "web_search" => Detail("search").Replace("%{query}", Value("query")),
                "subagent" => Detail("subagent").Replace("%{description}", Value("description")),
                "tool" when Value("target").Length > 0 => Detail("tool_target").Replace("%{tool}", Value("name"))
                    .Replace("%{target}", Value("target")),
                "tool" => Detail("tool").Replace("%{tool}", Value("name")),
                "other" => Value("kind") + (Value("summary").Length == 0 ? "" : " · " + Value("summary")),
                _ => ""
            };
        return AgentText(Field(member.Native, "preview") is { Length: > 0 } preview ? preview : Field(member.Native, "summary"));
    }
}
