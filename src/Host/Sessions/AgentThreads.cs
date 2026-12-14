using System.Text.Json.Nodes;

namespace Tcode.Host;

public sealed partial class SessionModule
{
    private const string ReportFooter = "\n\n---\nThe tcode_control report_result tool is the only channel through which your work reaches the thread that started you as its subagent; it cannot see your transcript, and your own turns, waits, background tasks and wake-ups never reach it. When your work is complete, send your complete final report through it once, then end your turn. Make the report self-contained: for a discussion, give your reasoning, recommendations, disagreements, and open questions; for execution, include files changed and commands actually run with their outcomes. Include the evidence behind your conclusions. Only if the tool call fails, write that same complete report as your final message instead — it is sent back as the fallback.";

    private readonly Dictionary<(string? Machine, string Caller, string Request), Task<SessionState>> starting = [];

    private static JsonObject Expectation() => new() { ["state"] = "expected", ["opened_at"] = Seconds };

    private static ProtocolException Refused(string message) => new("refused", message);

    public async Task<SessionState> StartAgentThreadAsync(SessionState caller, HostPeer peer, JsonObject options,
        CancellationToken cancel)
    {
        string request = options.Required("request_id");
        var key = (peer.MachineId, caller.Id, request);
        if (starting.TryGetValue(key, out var pending))
        {
            var started = await pending.WaitAsync(cancel);
            RequireVisible(Thread(started.Id), peer);
            return started;
        }
        var existing = All().FirstOrDefault(r => (string?)r.Meta["started_by"]?["thread_id"] == caller.Id &&
            (string?)r.Meta["started_by"]?["machine"] == peer.MachineId && (string?)r.Meta["started_by"]?["request_id"] == request);
        if (existing != null)
        {
            RequireVisible(existing, peer);
            return existing.State;
        }
        var begin = CreateAgentThread(caller, peer, options, request, cancel);
        starting.Add(key, begin);
        try { return await begin; }
        finally { starting.Remove(key); }
    }

    public Task<JsonArray> ReadAgentAttachmentsAsync(HostPeer peer, JsonArray paths, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        var scope = new WorkspaceAccess(host, peer);
        foreach (var path in paths)
        {
            if (path is not JsonValue value || !value.TryGetValue<string>(out var location))
                throw Refused("Each attachment must name a file.");
            string file = scope.Attachment(location, true);
            string? owner = Path.GetFileName(Path.GetDirectoryName(file));
            if (owner == null || !host.Sessions.TryGetValue(owner, out var session) || !Visible(ResidentFor(session), peer))
                throw Refused("Select a file in a thread's attachments folder.");
        }
        return ReadAttachments(peer, paths, cancel);
    }

    private async Task<SessionState> CreateAgentThread(SessionState caller, HostPeer peer, JsonObject options,
        string request, CancellationToken cancel)
    {
        string? Optional(string field) => ((string?)options[field])?.Trim() is { Length: > 0 } text ? text : null;
        string project = Optional("project_id") ?? caller.ProjectId ?? throw Refused("Specify the project for this thread.");
        if (!peer.AllowsProject(project)) throw Refused("This project is outside the current space.");
        bool subagent = Flag(options["subagent"]);
        bool remote = peer.MachineId != null;
        if (MovingProject(project) || !remote && host.Remote?.MovingThread(caller.Id) == true) throw Moving();
        bool isolate = Optional("workspace") switch
        {
            "local" => false, "worktree" when subagent => true,
            null => subagent && Flag(host.Settings["subagents"]?["child_worktrees"]),
            _ => throw Refused("Use local, or select worktree for a subagent.")
        };
        if (remote && options["attachments"] != null) throw Refused("Attachments cannot move between machines.");
        string first = (string?)options["message"] ?? "";
        var paths = options["attachments"] as JsonArray ?? [];
        if (string.IsNullOrWhiteSpace(first) && paths.Count == 0) throw Refused("A first message or attachment is required.");
        var attachments = await ReadAgentAttachmentsAsync(peer, paths, cancel);
        var kind = options.Required("provider").Trim() switch
        {
            "claude" => "claude_code", "opencode" => "open_code", var key => key
        };
        _ = Caps(kind);
        string? acp = Optional("acp_agent");
        string? profile = Optional("profile");
        string? model = Optional("model");
        if (profile == ProviderCapabilities.Builtin(kind)) profile = null;
        if (kind == "acp")
        {
            if (!AvailableAgent(acp, true)) throw Refused("Choose an installed, enabled ACP agent without a native equivalent.");
            if (model != null || profile != null)
                throw Refused("Select the ACP model through acp:model and omit profile.");
        }
        else if (acp != null || !Enabled(kind, profile)) throw Refused("The selected provider profile is unavailable.");
        string root = Project(project).Required("root");
        string? relative = Optional("cwd");
        if (relative != null && Path.IsPathRooted(relative)) throw Refused("Choose a relative path within this project.");
        string cwd = relative == null && subagent && !remote && caller.ProjectId == project ? caller.Cwd :
            await ProjectDirectory(project, relative == null ? root : Path.GetFullPath(relative, root), cancel);
        if (!Directory.Exists(cwd)) throw Refused("The requested directory is unavailable on this host.");
        if (MovingProject(project) || !remote && host.Remote?.MovingThread(caller.Id) == true) throw Moving();
        if (!remote && (host.Sessions.GetValueOrDefault(caller.Id) != caller || caller.Meta["archived_at"] != null))
            throw Refused("This thread was closed before its subagent could start.");

        var incoming = options["options"] is JsonObject values ? Copy(values) : new JsonObject();
        var permission = ProviderCapabilities.Permission(kind);
        if (incoming.Any(item => item.Key == (string?)permission?["id"] || item.Key is
            "permissions" or "permissionMode" or "approvalMode" or "permission_mode" or "acp:mode"))
            throw Refused("An agent cannot select a thread's approval mode.");
        if (subagent && !remote) CheckCollaborator(caller, kind, profile, model, incoming);
        var state = NewSession(project, cwd, kind);
        var m = state.Meta;
        if (Optional("title") is { } title) m["title"] = title;
        Put(m, "profile_id", profile);
        Put(m, "acp_agent_id", acp);
        m["model"] = model;
        var selections = ArrayAt(m, "option_selections");
        foreach (var field in incoming) Select(selections, field.Key, field.Value);
        if (subagent)
        {
            if (remote) m["remote_parent"] = new JsonObject
            {
                ["machine"] = peer.MachineId, ["thread_id"] = caller.Id, ["title"] = caller.Meta["title"]?.DeepClone() ?? caller.Id
            };
            else m["parent_session_id"] = caller.Id;
            if (permission != null)
            {
                string pick = (string?)host.Settings["subagents"]?["child_approval"] switch
                {
                    "always_allow" => "permissive", "orchestrator" or "manual" => "default_value", _ => "recommended"
                };
                Select(selections, permission.Required("id"), permission[pick] ?? permission["default_value"]);
            }
        }
        else if (permission != null)
        {
            var defaults = Copy(m);
            SetDefaults(defaults, null);
            var id = permission.Required("id");
            Select(selections, id, Value(defaults["option_selections"], id));
        }
        var by = new JsonObject { ["thread_id"] = caller.Id, ["request_id"] = request };
        Put(by, "machine", peer.MachineId);
        m["started_by"] = by;
        if (peer.SpaceId != null) host.Remote?.FitDraft(state, peer);
        SeedCommands(state);
        var r = Install(state);
        try
        {
            if (!Allowed(r, peer.SpaceId)) throw Refused("This provider is outside the current space.");
            if (isolate)
            {
                var git = host.Git ?? throw Refused("Worktree support is unavailable.");
                r.Preparing = true;
                try { await git.CreateWorktreeAsync(state, null, cancel); }
                finally { r.Preparing = false; }
            }
            if (!remote && (host.Sessions.GetValueOrDefault(caller.Id) != caller || caller.Meta["archived_at"] != null))
                throw Refused("This thread was closed before its subagent could start.");
            StartAgent(r, first, peer.SpaceId, attachments);
            return state;
        }
        catch
        {
            if (Alive(r)) await Delete([r], true, host.Stopping);
            throw;
        }
    }

    public Task StartChildAsync(SessionState child, string text, string? spaceId, CancellationToken cancel)
    {
        cancel.ThrowIfCancellationRequested();
        if (child.ProjectId is { } project && MovingProject(project) || host.Remote?.MovingThread(child.Id) == true) throw Moving();
        var r = host.Sessions.GetValueOrDefault(child.Id) == child ? ResidentFor(child) : Install(child);
        StartAgent(r, text, spaceId, []);
        return Task.CompletedTask;
    }

    private void StartAgent(Resident r, string text, string? spaceId, JsonArray attachments)
    {
        if (r.Child)
        {
            r.Meta["expectation"] = Expectation();
            if (Flag(Caps(r.Provider)["mcp_servers"])) text += ReportFooter;
        }
        Enqueue(r, NewMessage(r, text, "agent", attachments, spaceId));
    }
}
