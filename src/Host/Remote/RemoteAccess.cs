using System.Text.Json.Nodes;
using Tcode.Remote;

namespace Tcode.Host;

internal sealed class RemoteAccess(HostRuntime host, Func<RemoteRegistry?> registry)
{
    internal static ProtocolException Outside(string what) => new("out_of_scope", $"This {what} is outside the shared scope.");
    private static ProtocolException Policy(string what) => new("space_policy", $"This space does not allow {what}.");

    internal bool Current(HostPeer peer)
    {
        if (!peer.Id.StartsWith("iroh:", StringComparison.Ordinal)) return true;
        if (peer.MachineId is string machine) return registry()?.Machine(machine) != null;
        if (peer.DeviceId is not string device || registry()?.Admit(device, peer.Id) is not { } active) return false;
        return active.SpaceId == peer.SpaceId && active.ViewOnly == peer.ViewOnly && active.SpaceName == peer.SpaceName
            && (active.ProjectIds == null || peer.ProjectIds != null && active.ProjectIds.SetEquals(peer.ProjectIds))
            && JsonNode.DeepEquals(active.Policy, peer.Policy);
    }

    internal bool AllowsTurn(SessionState session, string? spaceId)
    {
        if (spaceId == null) return true;
        var peer = registry()?.SpacePeer(spaceId);
        return peer?.Policy != null && peer.AllowsProject(session.ProjectId) && SpacePolicy.Allows(host, peer.Policy, session);
    }

    internal void Authorize(HostCall call, string kind)
    {
        var peer = call.Peer;
        if (!Current(peer)) throw Outside("connection");
        bool machine = kind == "query" && call.Type == "machine";
        if (machine != (peer.MachineId != null)) throw Outside("machine request");
        if (peer.Full || machine) return;
        if (peer.ViewOnly)
        {
            if (!Viewer(kind, call.Type)) throw Outside("read-only operation");
            return;
        }
        if (peer.SpaceId == null || peer.Policy == null) throw Outside("connection");
        Space(call, kind, peer.Policy);
    }

    private static bool Viewer(string kind, string name) => kind switch
    {
        "subscribe" => name is "index" or "scope" or "settings" or "providers" or "runtime_events"
            or "storage_migration" or "project_moves" or "session_events" or "session_status" or "session_plan"
            or "git_status" or "command_output" or "preview_session" or "dev_servers",
        "query" => name is "ping" or "computer_use_permissions" or "archived_sessions" or "collaboration_templates"
            or "session_history_page" or "list_active_workspace" or "load_git_diff" or "read_icon_image" or "read_image_preview"
            or "read_project_icon" or "read_file_bytes" or "read_file_preview" or "render_thread_export" or "search_session_content"
            or "read_item_output" or "thread_anchor_turn" or "thread_turn_marks" or "read_item_image" or "read_item_image_preview"
            or "settled_sessions" or "find_settled_sessions" or "thread_family" or "control_activity" or "native_mcp_servers"
            or "moved_thread" or "pull_request",
        _ => false
    };

    private void Space(HostCall call, string kind, JsonObject policy)
    {
        var peer = call.Peer;
        var args = call.Args;
        void Require(string feature)
        {
            if ((bool?)policy[feature] != true) throw Policy(feature);
        }

        SessionState Session(string? id = null)
        {
            if (!host.Sessions.TryGetValue(id ?? call.SessionId, out var state) || !peer.AllowsProject(state.ProjectId))
                throw Outside("thread");
            if ((bool?)state.Status["draft"] == true && state.Extras["draft_device_id"] is { } owner &&
                (string?)owner != peer.DeviceId) throw Outside("draft");
            return state;
        }

        void Setup()
        {
            if (!SpacePolicy.Allows(host, policy, Session())) throw Policy("the thread's current model or permission mode");
        }

        void Terminal(bool requireSession)
        {
            Require("terminals");
            var owner = host.Tools?.TerminalOwner(args["terminal_id"]!.GetValue<long>()) ?? throw Outside("terminal");
            if (requireSession && owner != call.SessionId) throw Outside("terminal");
            Session(owner);
        }

        void Workspace()
        {
            var project = args.Required("project_id");
            if (!peer.AllowsProject(project) || !host.Projects.TryGetValue(project, out var info)) throw Outside("project");
            var cwd = args.Required("cwd");
            if (cwd != (string?)info["root"] && !host.Sessions.Values.Any(s => s.ProjectId == project &&
                s.Meta["worktree"] != null && s.Cwd == cwd)) throw Outside("workspace");
        }

        void Model(string provider, string? profile, string? model, string? acp)
        {
            if (!SpacePolicy.Model(host, policy, provider, profile, model, acp)) throw Policy("this account, model or ACP agent");
        }

        switch (kind, call.Type)
        {
            case ("subscribe", "scope"): return;
            case ("subscribe", "space_index") when (string?)args["space_id"] == peer.SpaceId: return;
            case ("subscribe", "terminal"): Terminal(false); return;
            case ("subscribe", "dev_servers"): Require("preview"); Session(); return;
            case ("subscribe", "session_events" or "session_status" or "session_plan" or "git_status" or "command_output"):
                Session(); return;

            case ("command", "interrupt" or "stop_background_task" or "move_to_background" or "force_terminate"
                or "rename_session" or "cancel_title_generation" or "archive_session" or "unarchive_session"
                or "settle_children" or "settle_session" or "set_follow_up" or "set_parked" or "dismiss_settle_suggestion"
                or "revoke_self_settle" or "stop_watching_threads" or "cancel_agent" or "unsettle_session" or "set_auto_settle"
                or "pin_session" or "unpin_session" or "reorder_pinned" or "rewind_turn" or "preview_rewind" or "undo_rewind"
                or "open_rewound_branch" or "add_review_comment" or "remove_review_comment" or "load_branches"
                or "checkout_branch" or "merge_worktree" or "set_draft_workspace" or "set_draft_text"
                or "write_relaunch_marker" or "move_queued" or "drop_queued" or "remove_terminal_context"):
                Session(); return;
            case ("command", "link_pull_request" or "unlink_pull_request" or "set_pull_request_files_viewed"
                or "refresh_pull_request" or "run_pull_request_action" or "stop_stack_rebase" or "edit_pull_request_review_draft"
                or "watch_pull_request" or "set_pull_request_watches_paused"):
            case ("query", "pull_request"):
                Require("git_remote"); Session(); return;
            case ("command", "set_terminal_height" or "toggle_terminal_panel" or "close_terminal_panel"
                or "restart_terminal" or "new_terminal" or "split_terminal"):
                Require("terminals"); Session(); return;
            case ("command", "terminal_input" or "resize_terminal" or "clear_terminal"): Terminal(false); return;
            case ("command", "activate_terminal" or "close_terminal" or "capture_terminal_selection"): Terminal(true); return;
            case ("command", "clear_relaunch_marker"): return;
            case ("command", "start_draft"): Workspace(); return;
            case ("command", "respond_approval"):
                var approvals = Session().Status["pending_approvals"] as JsonArray;
                var request = approvals?.OfType<JsonObject>().FirstOrDefault(r => (string?)r["id"] == args.Required("request_id"))
                    ?? throw Outside("approval request");
                if ((string?)policy["approval"] == "reviewed_only" && (string?)request["kind"]?["kind"] != "plan")
                    throw Policy("manual approval");
                return;
            case ("command", "respond_user_input"):
                if ((string?)Session().Status["pending_user_input"]?["request_id"] != args.Required("request_id"))
                    throw Outside("user input request");
                return;
            case ("command", "send_turn" or "schedule_turn" or "confirm_relay_and_send" or "steer"):
                Setup();
                foreach (var path in RemoteProtocol.Strings(args["attachment_paths"])) Attachment(peer, call.SessionId, path);
                return;
            case ("command", "steer_queued" or "retry_turn" or "compact_context" or "ask_side_question" or "set_goal" or "clear_goal"
                or "regenerate_session_title"):
            case ("query", "generate_commit_message"): Setup(); return;
            case ("command", "set_active_model"):
                Model(args.Required("provider"), (string?)args["profile_id"], (string?)args["model"],
                    (string?)Session().Meta["acp_agent_id"]);
                return;
            case ("command", "set_active_acp_agent"):
                Session();
                Model("acp", null, (string?)args["model"], args.Required("id"));
                return;
            case ("command", "set_active_collaboration"):
                Session();
                var lead = (host.Settings["collaborations"] as JsonArray)?.OfType<JsonObject>()
                    .FirstOrDefault(c => (string?)c["id"] == args.Required("collaboration_id"))?["lead"] as JsonObject
                    ?? throw Outside("collaboration");
                Model(lead.Required("provider"), (string?)lead["profile_id"], (string?)lead["model"], (string?)lead["acp_agent_id"]);
                return;
            case ("command", "set_active_option"):
                if (!SpacePolicy.Option(policy, Session().Meta.Required("provider"), args.Required("id"), args["value"]))
                    throw Policy("this approval mode");
                return;
            case ("command", "run_git_action"):
                Session();
                if ((string?)args["action"] is "commit_push" or "push" or "pull" or "publish_branch") Require("git_remote");
                return;
            case ("command", "fork_thread"): Session(args.Required("id")); return;
            case ("command", "move_session"):
                Session();
                if (!peer.AllowsProject(args.Required("project_id"))) throw Outside("project");
                if (args["cwd"] != null) Workspace();
                return;

            case ("query", "ping" or "archived_sessions" or "search_session_content" or "settled_sessions"
                or "find_settled_sessions" or "thread_family"): return;
            case ("query", "session_history_page" or "list_active_workspace" or "render_thread_export" or "read_item_output"
                or "thread_anchor_turn" or "thread_turn_marks" or "read_item_image" or "read_item_image_preview"
                or "begin_upload" or "write_upload" or "discard_upload"):
                Session(); return;
            case ("query", "read_project_icon"):
                if (!peer.AllowsProject(args.Required("project_id"))) throw Outside("project");
                return;
            case ("query", "load_git_diff"): new WorkspaceAccess(host, peer).Workspace(args.Required("cwd")); return;
            case ("query", "read_file_bytes" or "read_image_preview" or "read_file_preview" or "read_icon_image"):
                new WorkspaceAccess(host, peer).Read(args.Required("path")); return;
            case ("query", "browse_icon_images"): new WorkspaceAccess(host, peer).Read(args.Required("directory")); return;
            case ("query", "remove_user_file"): new WorkspaceAccess(host, peer).Attachment(args.Required("path"), true); return;
            case ("query", "save_attachment"): new WorkspaceAccess(host, peer).Attachment(args.Required("dir"), false); return;
            default: throw Outside(kind);
        }
    }

    private void Attachment(HostPeer peer, string sessionId, string path)
    {
        if (!File.Exists(path)) throw Outside("attachment");
        try { new WorkspaceAccess(host, peer).Attachment(path, true); }
        catch (ProtocolException) { HostFiles.RequireUpload(HostFiles.ScratchRoot, sessionId, path); }
    }
}
